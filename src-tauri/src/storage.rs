//! Verified relocation of large managed game data and package caches.

use atomicwrites::{AllowOverwrite, AtomicFile};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const STORAGE_MARKER: &str = ".perfectsync-storage.json";
const STORAGE_CLEANUP_MARKER: &str = ".perfectsync-storage-cleanup";
const STORAGE_SCHEMA: u32 = 1;
const MANAGED_DIRECTORY: &str = "managed-games";
const SOURCE_RECORD_DIRECTORY: &str = "sources";
const WORKSPACE_DIRECTORY: &str = "workspace";
const OBSOLETE_BASE_DIRECTORY: &str = "bases";
const CACHE_DIRECTORY: &str = "cache";
const MAX_STORAGE_FILES: usize = 250_000;
const MAX_STORAGE_BYTES: u64 = 64 * 1024 * 1024 * 1024;
const COPY_BUFFER_BYTES: usize = 1024 * 1024;
const MAX_STORAGE_MARKER_BYTES: u64 = 64 * 1024;

static MOVE_SERIAL: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StorageMarker {
    schema: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    retired: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    moving: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending_cleanup: Option<PendingStorageCleanup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PendingStorageCleanup {
    token: String,
    trees: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TreeFile {
    relative: PathBuf,
    size: u64,
    sha256: [u8; 32],
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TreeManifest {
    directories: Vec<PathBuf>,
    files: Vec<TreeFile>,
    bytes: u64,
}

#[derive(Debug)]
pub struct StorageTarget {
    pub root: PathBuf,
    pub configured_path: Option<String>,
    cache_path: PathBuf,
    previous_marker: Option<StorageMarker>,
    protected_sources: Vec<PathBuf>,
}

#[derive(Debug)]
struct RelocatedTree {
    source: PathBuf,
    stage: PathBuf,
    destination: PathBuf,
    manifest: TreeManifest,
}

#[derive(Debug)]
pub struct PublishedStorage {
    pub root: PathBuf,
    previous_marker: Option<StorageMarker>,
    protected_sources: Vec<PathBuf>,
    trees: Vec<RelocatedTree>,
    original_marker: Option<StorageMarker>,
    original_root: PathBuf,
    original_cache: PathBuf,
    destination_cache: PathBuf,
    custom_destination: bool,
    token: String,
    prepared: bool,
}

fn invalid(message: impl Into<String>) -> String {
    message.into()
}

#[cfg(windows)]
fn is_reparse(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
fn is_reparse(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}
#[cfg(windows)]
fn has_single_link(file: &File, _metadata: &fs::Metadata) -> bool {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;

    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[repr(C)]
    struct ByHandleFileInformation {
        file_attributes: u32,
        creation_time: FileTime,
        last_access_time: FileTime,
        last_write_time: FileTime,
        volume_serial_number: u32,
        file_size_high: u32,
        file_size_low: u32,
        number_of_links: u32,
        file_index_high: u32,
        file_index_low: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(
            file: *mut c_void,
            information: *mut ByHandleFileInformation,
        ) -> i32;
    }

    let mut information: ByHandleFileInformation = unsafe { std::mem::zeroed() };
    unsafe {
        GetFileInformationByHandle(file.as_raw_handle(), &mut information) != 0
            && information.number_of_links == 1
    }
}

#[cfg(unix)]
fn has_single_link(_file: &File, metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    metadata.nlink() == 1
}

#[cfg(not(any(windows, unix)))]
fn has_single_link(_file: &File, _metadata: &fs::Metadata) -> bool {
    true
}

#[cfg(unix)]
fn path_has_single_link(_path: &Path, metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    metadata.nlink() == 1
}

#[cfg(not(unix))]
fn path_has_single_link(path: &Path, metadata: &fs::Metadata) -> bool {
    File::open(path).is_ok_and(|file| has_single_link(&file, metadata))
}

pub(crate) fn is_regular_file(path: &Path, metadata: &fs::Metadata) -> bool {
    metadata.is_file() && !is_reparse(metadata) && path_has_single_link(path, metadata)
}

pub(crate) fn validate_directory_chain(path: &Path) -> Result<(), String> {
    if !path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
        return Err("Storage requires an absolute directory without parent traversal".into());
    }
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) if metadata.is_dir() && !is_reparse(&metadata) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            _ => return Err("Storage must use regular non-linked directories".into()),
        }
    }
    Ok(())
}

fn normalized(path: &Path) -> String {
    let value = path
        .to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase();
    if let Some(unc) = value.strip_prefix("//?/unc/") {
        format!("//{unc}")
    } else {
        value.strip_prefix("//?/").unwrap_or(&value).to_string()
    }
}

fn canonical_or_original(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn path_contains(parent: &Path, child: &Path) -> bool {
    let parent = normalized(parent);
    let child = normalized(child);
    child == parent
        || child
            .strip_prefix(&parent)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

fn paths_overlap(left: &Path, right: &Path) -> bool {
    path_contains(left, right) || path_contains(right, left)
}

fn overlaps_recorded_path(root: &Path, source: &Path) -> bool {
    paths_overlap(root, source)
        || fs::canonicalize(source).is_ok_and(|canonical| paths_overlap(root, &canonical))
}

pub(crate) fn source_overlaps(root: &Path, source: &Path) -> bool {
    let canonical = canonical_or_original(root);
    overlaps_recorded_path(&canonical, source) || (canonical != root && paths_overlap(root, source))
}

fn overlaps_source(path: &Path, sources: &[PathBuf]) -> bool {
    sources
        .iter()
        .any(|source| overlaps_recorded_path(path, source))
}

fn validate_regular_directory(path: &Path, label: &str) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("could not inspect {label} {}: {error}", path.display()))?;
    if is_reparse(&metadata) || !metadata.is_dir() {
        return Err(format!("{label} must be a regular non-linked directory"));
    }
    Ok(())
}

fn read_marker(root: &Path) -> Result<Option<StorageMarker>, String> {
    let path = root.join(STORAGE_MARKER);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("could not inspect the storage marker: {error}")),
    };
    if !is_regular_file(&path, &metadata) || metadata.len() > MAX_STORAGE_MARKER_BYTES {
        return Err("the selected folder has an invalid Perfect Sync storage marker".into());
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    File::open(&path)
        .map_err(|error| format!("could not read the storage marker: {error}"))?
        .take(MAX_STORAGE_MARKER_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("could not read the storage marker: {error}"))?;
    if bytes.len() as u64 != metadata.len() {
        return Err("the selected folder has a storage marker that changed while reading".into());
    }
    let marker: StorageMarker = serde_json::from_slice(&bytes).map_err(|_| {
        "the selected folder has an invalid Perfect Sync storage marker".to_string()
    })?;
    if marker.schema != STORAGE_SCHEMA {
        return Err("the selected folder uses an unsupported Perfect Sync storage format".into());
    }
    validate_pending_cleanup(marker.pending_cleanup.as_ref())?;
    Ok(Some(marker))
}

fn validate_pending_cleanup(pending: Option<&PendingStorageCleanup>) -> Result<(), String> {
    let Some(pending) = pending else {
        return Ok(());
    };
    if pending.token.len() != 64
        || !pending
            .token
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        || pending.trees.is_empty()
        || pending.trees.len() > 16
        || pending
            .trees
            .iter()
            .any(|path| !Path::new(path).is_absolute())
    {
        return Err("the selected folder has invalid pending storage cleanup evidence".into());
    }
    Ok(())
}

fn write_marker_state(root: &Path, marker: &StorageMarker) -> Result<(), String> {
    validate_directory_chain(root)?;
    validate_regular_directory(root, "Storage marker parent")?;
    let bytes = serde_json::to_vec_pretty(marker).map_err(|error| error.to_string())?;
    AtomicFile::new(root.join(STORAGE_MARKER), AllowOverwrite)
        .write(|output| {
            output.write_all(&bytes)?;
            output.write_all(b"\n")?;
            output.flush()?;
            output.sync_all()
        })
        .map_err(|error| format!("could not save the storage marker: {error}"))
}

fn new_cleanup_token() -> Result<String, String> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?;
    let serial = MOVE_SERIAL.fetch_add(1, Ordering::Relaxed);
    let seed = format!("{}:{}:{serial}", std::process::id(), elapsed.as_nanos());
    let digest = Sha256::digest(seed.as_bytes());
    let mut token = String::with_capacity(64);
    for byte in digest {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        token.push(HEX[(byte >> 4) as usize] as char);
        token.push(HEX[(byte & 0x0f) as usize] as char);
    }
    Ok(token)
}

fn target_entries(root: &Path) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for entry in fs::read_dir(root)
        .map_err(|error| format!("could not inspect the selected storage folder: {error}"))?
    {
        let entry = entry
            .map_err(|error| format!("could not inspect the selected storage folder: {error}"))?;
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    names.sort_by_key(|name| name.to_ascii_lowercase());
    Ok(names)
}
fn reject_storage_name_variants(entries: &[String]) -> Result<(), String> {
    for name in entries {
        for required in [STORAGE_MARKER, MANAGED_DIRECTORY, CACHE_DIRECTORY] {
            if name.eq_ignore_ascii_case(required) && name != required {
                return Err(format!(
                    "storage entry must use the exact lowercase name {required}: {name}"
                ));
            }
        }
        let move_prefix = ".perfectsync-storage-move-";
        if name.to_ascii_lowercase().starts_with(move_prefix) && !name.starts_with(move_prefix) {
            return Err(format!(
                "storage move stage must use its exact lowercase name: {name}"
            ));
        }
    }
    Ok(())
}

fn validate_active_marker(root: &Path, required: bool) -> Result<(), String> {
    match read_marker(root)? {
        None if required => Err("the configured folder is not owned by Perfect Sync".into()),
        Some(marker) if marker.retired => Err("This storage location was retired by a move. Restore settings for the current location.".into()),
        Some(marker) if marker.pending_cleanup.is_some() || marker.moving.is_some() => Err(
            "Storage has an interrupted move. Back up both copies and restore the last verified location before retrying.".into()
        ),
        _ => Ok(()),
    }
}

fn validate_root_entries(root: &Path, custom: bool) -> Result<(), String> {
    let entries = target_entries(root)?;
    reject_storage_name_variants(&entries)?;
    if entries
        .iter()
        .any(|entry| entry.starts_with(".perfectsync-storage-move-"))
    {
        return Err("An interrupted storage move needs recovery".into());
    }
    if custom
        && entries.iter().any(|name| {
            name != STORAGE_MARKER && name != MANAGED_DIRECTORY && name != CACHE_DIRECTORY
        })
    {
        return Err("the configured Perfect Sync storage folder contains unexpected files".into());
    }
    Ok(())
}

pub(crate) fn validate_default_root(
    root: &Path,
    app_data_root: &Path,
    game_sources: &[PathBuf],
) -> Result<(), String> {
    validate_source_separation(root, game_sources, "The default storage folder")?;
    validate_source_separation(app_data_root, game_sources, "The application data folder")?;
    validate_active_marker(root, false)?;
    validate_root_entries(root, false)?;
    if root != app_data_root {
        validate_root_entries(app_data_root, false)?;
    }
    validate_storage_layout(
        &root.join(MANAGED_DIRECTORY),
        &app_data_root.join(CACHE_DIRECTORY),
        game_sources,
    )
}

pub fn validate_configured_root(
    configured: &str,
    default_root: &Path,
    app_data_root: &Path,
    game_sources: &[PathBuf],
) -> Result<PathBuf, String> {
    let requested = PathBuf::from(configured);
    validate_directory_chain(&requested)?;
    validate_source_separation(app_data_root, game_sources, "The application data folder")?;
    if !requested.is_absolute() || !requested.is_dir() {
        return Err("the configured storage folder is unavailable".into());
    }
    validate_regular_directory(&requested, "The configured storage folder")?;
    let target = fs::canonicalize(&requested)
        .map_err(|error| format!("could not open the configured storage folder: {error}"))?;
    validate_regular_directory(&target, "The configured storage folder")?;
    let default = canonical_or_original(default_root);
    let app_data = canonical_or_original(app_data_root);
    if paths_overlap(&target, &default) {
        return Err("the custom storage folder overlaps the local default".into());
    }
    if paths_overlap(&target, &app_data) {
        return Err(
            "managed storage must stay separate from Perfect Sync settings and profiles".into(),
        );
    }
    if overlaps_source(&target, game_sources) {
        return Err(
            "managed storage cannot contain an Among Us source or be placed inside one".into(),
        );
    }
    validate_active_marker(&target, true)?;
    validate_root_entries(&target, true)?;
    validate_storage_layout(
        &target.join(MANAGED_DIRECTORY),
        &target.join(CACHE_DIRECTORY),
        game_sources,
    )?;
    Ok(target)
}

pub fn resolve_target(
    selected: Option<&str>,
    current_root: &Path,
    default_root: &Path,
    app_data_root: &Path,
    game_sources: &[PathBuf],
) -> Result<Option<StorageTarget>, String> {
    let requested = match selected {
        Some(value) if !value.trim().is_empty() => PathBuf::from(value),
        Some(_) => return Err("Choose a storage folder or restore the default location".into()),
        None => default_root.to_path_buf(),
    };
    if !requested.is_absolute() {
        return Err("The storage folder must be an absolute path".into());
    }
    if !requested.is_dir() {
        return Err(format!("Storage folder not found: {}", requested.display()));
    }
    validate_directory_chain(&requested)?;
    validate_regular_directory(&requested, "The storage folder")?;
    let target = fs::canonicalize(&requested)
        .map_err(|error| format!("could not open the selected storage folder: {error}"))?;
    validate_regular_directory(&target, "The storage folder")?;

    let current =
        validate_source_separation(current_root, game_sources, "The active storage folder")?;
    let default = canonical_or_original(default_root);
    let app_data =
        validate_source_separation(app_data_root, game_sources, "The application data folder")?;
    let is_default = target == default;
    validate_active_marker(&current, current != default)?;
    if target == current {
        return Ok(None);
    }
    if paths_overlap(&target, &current) {
        return Err(
            "The new storage folder cannot contain the current storage folder or be inside it"
                .into(),
        );
    }
    if !is_default && paths_overlap(&target, &default) {
        return Err("The custom storage folder overlaps the local default".into());
    }
    if paths_overlap(&target, &app_data) && !(is_default && app_data == default) {
        return Err(
            "Managed storage must stay separate from Perfect Sync settings and profiles".into(),
        );
    }
    if overlaps_source(&target, game_sources) {
        return Err(
            "Managed storage cannot contain an Among Us source or be placed inside one".into(),
        );
    }

    let previous_marker = read_marker(&target)?;
    if previous_marker
        .as_ref()
        .is_some_and(|marker| marker.pending_cleanup.is_some() || marker.moving.is_some())
    {
        return Err("An interrupted storage move needs recovery. Keep the active storage and choose a different empty folder.".into());
    }
    let entries = target_entries(&target)?;
    let target_cache = if is_default {
        app_data.join(CACHE_DIRECTORY)
    } else {
        target.join(CACHE_DIRECTORY)
    };
    if !matches!(fs::symlink_metadata(&target_cache), Err(error) if error.kind() == io::ErrorKind::NotFound)
    {
        return Err("The destination package cache already exists; choose another folder".into());
    }
    reject_storage_name_variants(&entries)?;
    let reserved_exists = entries.iter().any(|name| {
        name == MANAGED_DIRECTORY
            || name == CACHE_DIRECTORY
            || name
                .to_ascii_lowercase()
                .starts_with(".perfectsync-storage-move-")
    });
    if reserved_exists {
        return Err(
            "The selected folder already contains managed game data or an interrupted storage move"
                .into(),
        );
    }
    if !is_default && entries.iter().any(|name| name != STORAGE_MARKER) {
        return Err("Choose an empty folder reserved for Perfect Sync storage".into());
    }

    Ok(Some(StorageTarget {
        configured_path: if is_default {
            None
        } else {
            Some(
                target
                    .to_str()
                    .ok_or("Storage paths must be valid Unicode")?
                    .to_owned(),
            )
        },
        cache_path: target_cache,
        root: if is_default {
            default_root.to_path_buf()
        } else {
            target
        },
        previous_marker,
        protected_sources: game_sources.to_vec(),
    }))
}

fn safe_relative(path: &Path) -> Result<PathBuf, String> {
    if path.as_os_str().is_empty() {
        return Ok(PathBuf::new());
    }
    if path
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
    {
        Ok(path.to_path_buf())
    } else {
        Err("managed storage contains an invalid relative path".into())
    }
}

pub(crate) fn save_tree_digest(root: &Path) -> Result<(usize, u64, String), String> {
    let tree = collect_tree(root)?.ok_or("The save folder is missing.")?;
    let mut digest = Sha256::new();
    for directory in &tree.directories {
        digest.update(b"directory\0");
        digest.update(directory.as_os_str().as_encoded_bytes());
        digest.update([0]);
    }
    for file in &tree.files {
        digest.update(b"file\0");
        digest.update(file.relative.as_os_str().as_encoded_bytes());
        digest.update([0]);
        digest.update(file.size.to_le_bytes());
        digest.update(file.sha256);
    }
    Ok((
        tree.files.len(),
        tree.bytes,
        format!("{:x}", digest.finalize()),
    ))
}

fn collect_tree(root: &Path) -> Result<Option<TreeManifest>, String> {
    validate_directory_chain(root.parent().ok_or("Storage has no parent directory")?)?;
    let metadata = match fs::symlink_metadata(root) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("could not inspect {}: {error}", root.display())),
    };
    if is_reparse(&metadata) || !metadata.is_dir() {
        return Err(format!(
            "managed storage path is not a regular directory: {}",
            root.display()
        ));
    }

    let mut directories = Vec::new();
    let mut files = Vec::new();
    let mut bytes = 0_u64;
    let mut buffer = vec![0_u8; COPY_BUFFER_BYTES];
    let mut pending = VecDeque::from([(root.to_path_buf(), PathBuf::new())]);
    while let Some((directory, relative_root)) = pending.pop_front() {
        let mut entries = fs::read_dir(&directory)
            .map_err(|error| format!("could not read {}: {error}", directory.display()))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("could not read {}: {error}", directory.display()))?;
        entries.sort_by_key(|entry| entry.file_name().to_ascii_lowercase());
        if entries.windows(2).any(|pair| {
            pair[0]
                .file_name()
                .eq_ignore_ascii_case(pair[1].file_name())
        }) {
            return Err("managed storage contains case aliases".into());
        }
        for entry in entries {
            let path = entry.path();
            let relative = safe_relative(&relative_root.join(entry.file_name()))?;
            let metadata = fs::symlink_metadata(&path)
                .map_err(|error| format!("could not inspect {}: {error}", path.display()))?;
            if is_reparse(&metadata) {
                return Err(format!(
                    "managed storage contains a link or reparse point: {}",
                    path.display()
                ));
            }
            if metadata.is_dir() {
                directories.push(relative.clone());
                pending.push_back((path, relative));
            } else if metadata.is_file() {
                if !path_has_single_link(&path, &metadata) {
                    return Err(format!(
                        "managed storage contains a multiply-linked file: {}",
                        path.display()
                    ));
                }
                bytes = bytes
                    .checked_add(metadata.len())
                    .ok_or_else(|| invalid("managed storage size overflow"))?;
                if files.len() >= MAX_STORAGE_FILES || bytes > MAX_STORAGE_BYTES {
                    return Err("managed storage exceeds the safe relocation limit".into());
                }
                files.push(TreeFile {
                    relative,
                    size: metadata.len(),
                    sha256: sha256_file(&path, metadata.len(), &mut buffer)?,
                });
            } else {
                return Err(format!(
                    "managed storage contains a special file: {}",
                    path.display()
                ));
            }
        }
    }
    directories.sort();
    files.sort_by(|left, right| left.relative.cmp(&right.relative));
    Ok(Some(TreeManifest {
        directories,
        files,
        bytes,
    }))
}

fn validate_source_separation(
    path: &Path,
    protected_sources: &[PathBuf],
    label: &str,
) -> Result<PathBuf, String> {
    validate_directory_chain(path)?;
    validate_regular_directory(path, label)?;
    let canonical = fs::canonicalize(path)
        .map_err(|error| format!("could not canonicalize {label} {}: {error}", path.display()))?;
    validate_regular_directory(&canonical, label)?;
    if overlaps_source(&canonical, protected_sources) {
        return Err(format!(
            "{label} overlaps a recorded Among Us source: {}",
            canonical.display()
        ));
    }
    Ok(canonical)
}

fn validate_storage_layout(
    managed_root: &Path,
    cache_root: &Path,
    protected_sources: &[PathBuf],
) -> Result<(), String> {
    for path in [managed_root, cache_root] {
        if matches!(fs::symlink_metadata(path), Err(error) if error.kind() == io::ErrorKind::NotFound)
        {
            continue;
        }
        validate_source_separation(path, protected_sources, "Managed storage")?;
        require_absent(&path.join(STORAGE_CLEANUP_MARKER))
            .map_err(|_| "An interrupted storage move needs recovery")?;
        if path == managed_root {
            for name in target_entries(path)? {
                if name == ".DS_Store" {
                    let file = path.join(&name);
                    let metadata =
                        fs::symlink_metadata(&file).map_err(|error| error.to_string())?;
                    if is_regular_file(&file, &metadata) {
                        continue;
                    }
                }
                if ![
                    SOURCE_RECORD_DIRECTORY,
                    WORKSPACE_DIRECTORY,
                    OBSOLETE_BASE_DIRECTORY,
                ]
                .contains(&name.as_str())
                {
                    return Err(format!(
                        "managed package storage contains an unexpected entry: {name}"
                    ));
                }
                let subtree = path.join(name);
                validate_regular_directory(&subtree, "Managed storage subtree")?;
                require_absent(&subtree.join(STORAGE_CLEANUP_MARKER))
                    .map_err(|_| "An interrupted storage move needs recovery")?;
            }
        }
    }
    Ok(())
}

fn validate_storage_payload(
    managed_root: &Path,
    cache_root: &Path,
    protected_sources: &[PathBuf],
) -> Result<[Option<TreeManifest>; 2], String> {
    validate_storage_layout(managed_root, cache_root, protected_sources)?;
    let trees = [collect_tree(managed_root)?, collect_tree(cache_root)?];
    for tree in trees.iter().flatten() {
        if tree.files.iter().any(|file| {
            file.relative
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(STORAGE_CLEANUP_MARKER))
        }) {
            return Err("An interrupted storage move needs recovery".into());
        }
    }
    Ok(trees)
}

fn create_cleanup_marker(root: &Path, token: &str) -> Result<(), String> {
    validate_directory_chain(root)?;
    validate_regular_directory(root, "The storage cleanup directory")?;
    let marker = root.join(STORAGE_CLEANUP_MARKER);
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker)
        .map_err(|error| format!("could not create a storage cleanup marker: {error}"))?;
    output
        .write_all(token.as_bytes())
        .and_then(|_| output.flush())
        .and_then(|_| output.sync_all())
        .map_err(|error| format!("could not finish a storage cleanup marker: {error}"))
}

fn verified_cleanup_marker(root: &Path, token: &str) -> Result<PathBuf, String> {
    validate_directory_chain(root)?;
    validate_regular_directory(root, "The storage cleanup directory")?;
    let marker = root.join(STORAGE_CLEANUP_MARKER);
    let metadata = fs::symlink_metadata(&marker)
        .map_err(|error| format!("could not inspect the storage cleanup marker: {error}"))?;
    if !is_regular_file(&marker, &metadata) || metadata.len() > 256 {
        return Err("the storage cleanup ownership marker is invalid".into());
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    File::open(&marker)
        .map_err(|error| format!("could not read the storage cleanup marker: {error}"))?
        .take(257)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("could not read the storage cleanup marker: {error}"))?;
    if bytes.len() as u64 != metadata.len() || bytes != token.as_bytes() {
        return Err("the storage cleanup ownership token changed".into());
    }
    Ok(marker)
}

fn disarm_cleanup_tree(root: &Path, token: &str) -> Result<(), String> {
    let marker = verified_cleanup_marker(root, token)?;
    fs::remove_file(marker)
        .map_err(|error| format!("could not disarm the storage cleanup marker: {error}"))
}

fn verify_tree(root: &Path, expected: &TreeManifest, token: Option<&str>) -> Result<(), String> {
    let mut actual = collect_tree(root)?.ok_or("A storage tree disappeared during relocation")?;
    if let Some(token) = token {
        verified_cleanup_marker(root, token)?;
        let index = actual
            .files
            .iter()
            .position(|file| file.relative == Path::new(STORAGE_CLEANUP_MARKER))
            .ok_or("Storage lost its cleanup ownership marker")?;
        actual.bytes -= actual.files.remove(index).size;
    }
    if &actual != expected {
        return Err("Storage changed during relocation. Both copies were retained.".into());
    }
    Ok(())
}

fn remove_owned_storage_tree_with<F>(
    root: &Path,
    manifest: &TreeManifest,
    token: &str,
    protected_sources: &[PathBuf],
    remove_root: F,
) -> Result<(), String>
where
    F: FnOnce(&Path) -> io::Result<()>,
{
    let root = validate_source_separation(
        root,
        protected_sources,
        "The owned storage cleanup directory",
    )?;
    let root = root.as_path();
    verify_tree(root, manifest, Some(token))?;
    let mut buffer = vec![0_u8; COPY_BUFFER_BYTES];
    for file in manifest.files.iter().rev() {
        let path = root.join(&file.relative);
        validate_directory_chain(path.parent().ok_or("Storage file has no parent")?)?;
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("could not revalidate owned storage file: {error}"))?;
        if is_reparse(&metadata)
            || !metadata.is_file()
            || !path_has_single_link(&path, &metadata)
            || metadata.len() != file.size
            || sha256_file(&path, file.size, &mut buffer)? != file.sha256
        {
            return Err(format!(
                "owned storage file changed before deletion: {}",
                path.display()
            ));
        }
        fs::remove_file(&path)
            .map_err(|error| format!("could not remove owned storage file: {error}"))?;
    }
    for directory in manifest.directories.iter().rev() {
        let path = root.join(directory);
        validate_directory_chain(&path)?;
        fs::remove_dir(&path)
            .map_err(|error| format!("could not remove owned storage directory: {error}"))?;
    }
    let marker = verified_cleanup_marker(root, token)?;
    fs::remove_file(&marker)
        .map_err(|error| format!("could not remove the storage cleanup marker: {error}"))?;
    validate_regular_directory(root, "The emptied owned storage directory")?;
    if fs::read_dir(root)
        .map_err(|error| format!("could not revalidate emptied owned storage: {error}"))?
        .next()
        .is_some()
    {
        create_cleanup_marker(root, token)?;
        return Err("owned storage changed before final directory removal".into());
    }
    match remove_root(root) {
        Ok(()) => Ok(()),
        Err(error) => {
            let restore = create_cleanup_marker(root, token);
            Err(match restore {
                Ok(()) => format!("could not remove owned storage directory: {error}"),
                Err(restore) => {
                    format!("could not remove owned storage directory: {error}; {restore}")
                }
            })
        }
    }
}

fn sha256_file(path: &Path, expected_size: u64, buffer: &mut [u8]) -> Result<[u8; 32], String> {
    let mut input = File::open(path)
        .map_err(|error| format!("could not verify {}: {error}", path.display()))?;
    let metadata = input
        .metadata()
        .map_err(|error| format!("could not verify {}: {error}", path.display()))?;
    if !metadata.is_file() || !has_single_link(&input, &metadata) || metadata.len() != expected_size
    {
        return Err(format!(
            "file changed during storage relocation: {}",
            path.display()
        ));
    }
    let mut hasher = Sha256::new();
    let mut read = 0_u64;
    loop {
        let count = input
            .read(buffer)
            .map_err(|error| format!("could not verify {}: {error}", path.display()))?;
        if count == 0 {
            break;
        }
        read = read
            .checked_add(count as u64)
            .ok_or_else(|| invalid("storage file size overflow"))?;
        hasher.update(&buffer[..count]);
    }
    if read != expected_size {
        return Err(format!(
            "file changed during storage relocation: {}",
            path.display()
        ));
    }
    Ok(hasher.finalize().into())
}

fn copy_file_verified(
    source: &Path,
    destination: &Path,
    expected: &TreeFile,
    buffer: &mut [u8],
) -> Result<(), String> {
    let expected_size = expected.size;
    validate_directory_chain(source.parent().ok_or("Source file has no parent")?)?;
    validate_directory_chain(destination.parent().ok_or("Copied file has no parent")?)?;
    let source_metadata = fs::symlink_metadata(source)
        .map_err(|error| format!("could not inspect {}: {error}", source.display()))?;
    if is_reparse(&source_metadata)
        || !source_metadata.is_file()
        || !path_has_single_link(source, &source_metadata)
        || source_metadata.len() != expected_size
    {
        return Err(format!(
            "file changed during storage relocation: {}",
            source.display()
        ));
    }
    let expected_digest = expected.sha256;

    let mut input = File::open(source)
        .map_err(|error| format!("could not open {}: {error}", source.display()))?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|error| format!("could not create {}: {error}", destination.display()))?;
    let mut copied = 0_u64;
    let mut copied_hasher = Sha256::new();
    loop {
        let count = input
            .read(buffer)
            .map_err(|error| format!("could not read {}: {error}", source.display()))?;
        if count == 0 {
            break;
        }
        copied = copied
            .checked_add(count as u64)
            .ok_or_else(|| invalid("storage file size overflow"))?;
        if copied > expected_size {
            return Err(format!(
                "file changed during storage relocation: {}",
                source.display()
            ));
        }
        copied_hasher.update(&buffer[..count]);
        output
            .write_all(&buffer[..count])
            .map_err(|error| format!("could not write {}: {error}", destination.display()))?;
    }
    output
        .flush()
        .and_then(|_| output.sync_all())
        .map_err(|error| format!("could not finish {}: {error}", destination.display()))?;
    if copied != expected_size || <[u8; 32]>::from(copied_hasher.finalize()) != expected_digest {
        return Err(format!(
            "managed storage changed during relocation: {}",
            source.display()
        ));
    }
    let destination_digest = sha256_file(destination, expected_size, buffer)?;
    if destination_digest != expected_digest {
        return Err(format!(
            "copied storage file failed verification: {}",
            destination.display()
        ));
    }
    Ok(())
}

struct VerifiedStorageCopy<'a, F> {
    token: &'a str,
    protected_sources: &'a [PathBuf],
    copied: &'a mut u64,
    total: u64,
    buffer: &'a mut [u8],
    progress: &'a mut F,
}

fn copy_tree_verified<F>(
    source: &Path,
    destination: &Path,
    manifest: &TreeManifest,
    copy: &mut VerifiedStorageCopy<'_, F>,
) -> Result<(), String>
where
    F: FnMut(u64, u64, &str),
{
    let parent = destination
        .parent()
        .ok_or_else(|| invalid("storage staging directory has no parent"))?;
    validate_source_separation(parent, copy.protected_sources, "The storage staging parent")?;
    fs::create_dir(destination)
        .map_err(|error| format!("could not create storage staging directory: {error}"))?;
    validate_source_separation(
        destination,
        copy.protected_sources,
        "The storage staging directory",
    )?;
    create_cleanup_marker(destination, copy.token)?;
    for relative in &manifest.directories {
        let directory = destination.join(relative);
        validate_directory_chain(
            directory
                .parent()
                .ok_or("Storage directory has no parent")?,
        )?;
        fs::create_dir(directory)
            .map_err(|error| format!("could not create storage directory: {error}"))?;
    }
    for file in &manifest.files {
        let source_file = source.join(&file.relative);
        let destination_file = destination.join(&file.relative);
        let message = format!("Copying {}", file.relative.display());
        (copy.progress)(*copy.copied, copy.total, &message);
        copy_file_verified(&source_file, &destination_file, file, copy.buffer)?;
        *copy.copied = copy
            .copied
            .checked_add(file.size)
            .ok_or_else(|| invalid("storage size overflow"))?;
        (copy.progress)(*copy.copied, copy.total, &message);
    }
    let after = collect_tree(source)?
        .ok_or_else(|| invalid("managed storage disappeared during relocation"))?;
    if &after != manifest {
        return Err(format!(
            "managed storage changed during relocation: {}",
            source.display()
        ));
    }
    verify_tree(destination, manifest, Some(copy.token))
}

fn marker_with_cleanup(pending_cleanup: Option<PendingStorageCleanup>) -> StorageMarker {
    StorageMarker {
        schema: STORAGE_SCHEMA,
        retired: false,
        moving: None,
        pending_cleanup,
    }
}

fn arm_cleanup_trees(trees: &[PathBuf], token: &str) -> Result<(), String> {
    let mut armed: Vec<&Path> = Vec::new();
    for tree in trees {
        if let Err(error) = create_cleanup_marker(tree, token) {
            let mut errors = vec![error];
            for armed_tree in armed.iter().rev() {
                match fs::symlink_metadata(armed_tree.join(STORAGE_CLEANUP_MARKER)) {
                    Ok(_) => {
                        if let Err(disarm) = disarm_cleanup_tree(armed_tree, token) {
                            errors.push(format!(
                                "partial cleanup marker could not be disarmed at {}: {disarm}",
                                armed_tree.display()
                            ));
                        }
                    }
                    Err(disarm) if disarm.kind() == io::ErrorKind::NotFound => {}
                    Err(disarm) => errors.push(format!(
                        "partial cleanup marker could not be inspected at {}: {disarm}",
                        armed_tree.display()
                    )),
                }
            }
            return Err(errors.join("; "));
        }
        armed.push(tree.as_path());
    }
    Ok(())
}

fn require_absent(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err("A storage destination already exists. No existing data was replaced.".into()),
        Err(error) => Err(format!("Could not check the storage destination: {error}")),
    }
}

fn move_marker(token: &str) -> StorageMarker {
    StorageMarker {
        moving: Some(token.to_owned()),
        ..marker_with_cleanup(None)
    }
}

pub fn copy_payload<F>(
    current_root: &Path,
    current_cache: &Path,
    target: &StorageTarget,
    mut progress: F,
) -> Result<PublishedStorage, String>
where
    F: FnMut(u64, u64, &str),
{
    validate_source_separation(current_root, &target.protected_sources, "Active storage")?;
    validate_source_separation(&target.root, &target.protected_sources, "New storage")?;
    validate_active_marker(current_root, false)?;
    let original_marker = read_marker(current_root)?;
    let managed = current_root.join(MANAGED_DIRECTORY);
    if !matches!(fs::symlink_metadata(managed.join(OBSOLETE_BASE_DIRECTORY)), Err(error) if error.kind() == io::ErrorKind::NotFound)
    {
        return Err("Legacy game bases were kept in place. Reconnect the original game drives and restart Perfect Sync. If an unassigned legacy vanilla copy remains, back up managed-games/workspace/current and managed-games/bases. Only move them aside after confirming that every profile migrated successfully. Keep both backups.".into());
    }
    let [managed_tree, cache_tree] =
        validate_storage_payload(&managed, current_cache, &target.protected_sources)?;
    let mut trees = Vec::new();
    let mut total = 0_u64;
    let mut total_files = 0;
    let token = new_cleanup_token()?;
    for (source, destination, name, snapshot) in [
        (
            managed,
            target.root.join(MANAGED_DIRECTORY),
            "managed",
            managed_tree,
        ),
        (
            current_cache.to_path_buf(),
            target.cache_path.clone(),
            "cache",
            cache_tree,
        ),
    ] {
        let stage = destination.with_file_name(format!(".perfectsync-storage-move-{token}-{name}"));
        require_absent(&destination)?;
        require_absent(&stage)?;
        if let Some(manifest) = snapshot {
            total += manifest.bytes;
            total_files += manifest.files.len();
            if total > MAX_STORAGE_BYTES || total_files > MAX_STORAGE_FILES {
                return Err("managed storage exceeds the safe relocation limit".into());
            }
            trees.push(RelocatedTree {
                source,
                stage,
                destination,
                manifest,
            });
        }
    }
    progress(0, total, "Preparing verified storage copy");
    validate_source_separation(&target.root, &target.protected_sources, "New storage")?;
    if read_marker(&target.root)? != target.previous_marker {
        return Err("The destination storage marker changed during relocation".into());
    }
    let published = PublishedStorage {
        root: target.root.clone(),
        previous_marker: target.previous_marker.clone(),
        protected_sources: target.protected_sources.clone(),
        trees,
        original_marker,
        original_root: current_root.to_path_buf(),
        original_cache: current_cache.to_path_buf(),
        destination_cache: target.cache_path.clone(),
        custom_destination: target.configured_path.is_some(),
        token,
        prepared: false,
    };
    write_marker_state(&target.root, &move_marker(&published.token))?;
    let mut copied = 0;
    let mut buffer = vec![0; COPY_BUFFER_BYTES];
    let mut copy = VerifiedStorageCopy {
        token: &published.token,
        protected_sources: &published.protected_sources,
        copied: &mut copied,
        total,
        buffer: &mut buffer,
        progress: &mut progress,
    };
    for tree in &published.trees {
        let mut publish = || -> Result<(), String> {
            copy_tree_verified(&tree.source, &tree.stage, &tree.manifest, &mut copy)?;
            validate_source_separation(
                &tree.stage,
                &published.protected_sources,
                "Verified storage stage",
            )?;
            require_absent(&tree.destination)?;
            fs::rename(&tree.stage, &tree.destination)
                .map_err(|error| format!("could not publish storage: {error}"))?;
            #[cfg(unix)]
            {
                let parent = tree.destination.parent().ok_or("Storage has no parent")?;
                File::open(parent)
                    .and_then(|dir| dir.sync_all())
                    .map_err(|error| format!("could not sync storage: {error}"))?;
            }
            Ok(())
        };
        if let Err(error) = publish() {
            return Err(match rollback_published(&published) {
                Ok(()) => error,
                Err(rollback) => format!("{error}; the original storage was kept. Check the interrupted copy before retrying: {rollback}"),
            });
        }
    }
    (copy.progress)(total, total, "Verified the relocated storage copy");
    Ok(published)
}

fn verify_publication(
    published: &PublishedStorage,
    current_root: &Path,
    current_cache: &Path,
) -> Result<(), String> {
    if current_root != published.original_root || current_cache != published.original_cache {
        return Err("The active storage location changed during relocation".into());
    }
    validate_source_separation(
        current_root,
        &published.protected_sources,
        "Original storage",
    )?;
    validate_source_separation(&published.root, &published.protected_sources, "New storage")?;
    let expected = if published.prepared {
        marker_with_cleanup(None)
    } else {
        move_marker(&published.token)
    };
    if read_marker(&published.root)? != Some(expected)
        || read_marker(current_root)? != published.original_marker
    {
        return Err("The storage ownership marker changed during relocation".into());
    }
    for (source, destination) in [
        (
            current_root.join(MANAGED_DIRECTORY),
            published.root.join(MANAGED_DIRECTORY),
        ),
        (
            current_cache.to_path_buf(),
            published.destination_cache.clone(),
        ),
    ] {
        if !published.trees.iter().any(|tree| tree.source == source) {
            require_absent(&source)?;
            require_absent(&destination)?;
        }
    }
    for tree in &published.trees {
        verify_tree(&tree.source, &tree.manifest, None)?;
        verify_tree(
            &tree.destination,
            &tree.manifest,
            (!published.prepared).then_some(published.token.as_str()),
        )?;
    }
    validate_root_entries(&published.root, published.custom_destination)?;
    if !published.custom_destination {
        let cache_parent = published
            .destination_cache
            .parent()
            .ok_or("Storage cache has no parent")?;
        if cache_parent != published.root {
            validate_root_entries(cache_parent, false)?;
        }
    }
    Ok(())
}

fn prepare_published_cleanup_with<F>(
    published: &mut PublishedStorage,
    current_root: &Path,
    current_cache: &Path,
    write_state: F,
) -> Result<(), String>
where
    F: FnOnce(&Path, &StorageMarker) -> Result<(), String>,
{
    verify_publication(published, current_root, current_cache)?;
    for tree in &published.trees {
        disarm_cleanup_tree(&tree.destination, &published.token)?;
    }
    write_state(&published.root, &marker_with_cleanup(None))?;
    published.prepared = true;
    Ok(())
}

pub fn prepare_published_cleanup(
    published: &mut PublishedStorage,
    current_root: &Path,
    current_cache: &Path,
) -> Result<(), String> {
    prepare_published_cleanup_with(published, current_root, current_cache, write_marker_state)
}

pub fn rollback_published(published: &PublishedStorage) -> Result<(), String> {
    validate_source_separation(
        &published.root,
        &published.protected_sources,
        "Storage rollback directory",
    )?;
    if published.prepared || read_marker(&published.root)? != Some(move_marker(&published.token)) {
        return Err("Storage rollback cannot verify ownership. Both copies were retained.".into());
    }
    for tree in &published.trees {
        verify_tree(&tree.source, &tree.manifest, None)?;
        for path in [&tree.stage, &tree.destination] {
            match fs::symlink_metadata(path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(format!("Could not inspect storage rollback: {error}")),
                Ok(_) => {}
            }
            remove_owned_storage_tree_with(
                path,
                &tree.manifest,
                &published.token,
                &published.protected_sources,
                |path| fs::remove_dir(path),
            )?;
        }
    }
    if let Some(marker) = &published.previous_marker {
        write_marker_state(&published.root, marker)
    } else {
        fs::remove_file(published.root.join(STORAGE_MARKER))
            .map_err(|error| format!("Could not remove storage marker: {error}"))
    }
}

pub fn disarm_published_cleanup(published: &PublishedStorage) -> Result<(), String> {
    validate_source_separation(&published.root, &published.protected_sources, "New storage")?;
    if published.prepared {
        return validate_active_marker(&published.root, true);
    }
    if read_marker(&published.root)? != Some(move_marker(&published.token)) {
        return Err(
            "The interrupted move's storage marker changed. Both copies were retained.".into(),
        );
    }
    for tree in &published.trees {
        verify_tree(&tree.destination, &tree.manifest, Some(&published.token))?;
        disarm_cleanup_tree(&tree.destination, &published.token)?;
    }
    write_marker_state(&published.root, &marker_with_cleanup(None))
}

fn retire_previous_storage(
    published: &PublishedStorage,
    current_root: &Path,
    current_cache: &Path,
) -> Result<(), String> {
    if !published.prepared {
        return Err("The relocated storage has not been prepared".into());
    }
    verify_publication(published, current_root, current_cache)?;
    write_marker_state(
        current_root,
        &StorageMarker {
            retired: true,
            ..marker_with_cleanup(None)
        },
    )?;
    let sources = published
        .trees
        .iter()
        .map(|tree| tree.source.clone())
        .collect::<Vec<_>>();
    arm_cleanup_trees(&sources, &published.token)?;
    for tree in &published.trees {
        remove_owned_storage_tree_with(
            &tree.source,
            &tree.manifest,
            &published.token,
            &published.protected_sources,
            |path| fs::remove_dir(path),
        )?;
    }
    Ok(())
}

pub fn commit_published_and_cleanup(
    published: &mut PublishedStorage,
    current_root: &Path,
    current_cache: &Path,
) -> Vec<String> {
    retire_previous_storage(published, current_root, current_cache)
        .err()
        .into_iter()
        .collect()
}

#[cfg(test)]
pub(crate) fn storage_fixture() -> tempfile::TempDir {
    #[cfg(target_os = "macos")]
    {
        tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap()
    }
    #[cfg(not(target_os = "macos"))]
    {
        tempfile::tempdir().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(root: &Path) -> StorageTarget {
        StorageTarget {
            root: root.to_path_buf(),
            configured_path: Some(root.to_string_lossy().into_owned()),
            cache_path: root.join(CACHE_DIRECTORY),
            previous_marker: None,
            protected_sources: Vec::new(),
        }
    }

    fn create_direct_source_payload(current: &Path, cache: &Path) {
        fs::create_dir_all(current.join("managed-games/sources")).unwrap();
        fs::create_dir_all(current.join("managed-games/workspace/profile/current/Empty")).unwrap();
        fs::create_dir_all(cache).unwrap();
        fs::write(
            current.join("managed-games/sources/instance.json"),
            b"source record",
        )
        .unwrap();
        fs::write(
            current.join("managed-games/workspace/profile/current/profile.bin"),
            b"profile",
        )
        .unwrap();
        fs::write(cache.join("package.zip"), b"archive").unwrap();
    }
    #[test]
    fn same_size_source_mutation_is_detected_after_the_full_copy() {
        let temp = storage_fixture();
        let current = temp.path().join("current");
        let cache = temp.path().join("cache");
        let target_root = temp.path().join("target");
        let source_record = current.join("managed-games/sources/instance.json");
        fs::create_dir_all(source_record.parent().unwrap()).unwrap();
        fs::create_dir(&cache).unwrap();
        fs::create_dir(&target_root).unwrap();
        fs::write(&source_record, b"aaaa").unwrap();
        let target = target(&target_root);
        let mut mutated = false;

        let error = copy_payload(&current, &cache, &target, |_, _, _| {
            if !mutated {
                fs::write(&source_record, b"bbbb").unwrap();
                mutated = true;
            }
        })
        .unwrap_err();

        assert!(error.contains("changed during relocation"), "{error}");
    }

    #[test]
    fn multiply_linked_managed_files_are_rejected() {
        let temp = storage_fixture();
        let sources = temp.path().join("managed-games/sources");
        fs::create_dir_all(&sources).unwrap();
        fs::write(sources.join("first.json"), b"record").unwrap();
        fs::hard_link(sources.join("first.json"), sources.join("second.json")).unwrap();

        assert!(collect_tree(&sources)
            .unwrap_err()
            .contains("multiply-linked"));
    }

    #[test]
    fn partial_cleanup_arming_disarms_only_the_markers_it_created() {
        let temp = storage_fixture();
        let first = temp.path().join("first");
        let second = temp.path().join("second");
        fs::create_dir(&first).unwrap();
        fs::create_dir(&second).unwrap();
        fs::write(second.join(STORAGE_CLEANUP_MARKER), "a".repeat(64)).unwrap();

        let error =
            arm_cleanup_trees(&[first.clone(), second.clone()], &"a".repeat(64)).unwrap_err();

        assert!(error.contains("could not create a storage cleanup marker"));
        assert!(!first.join(STORAGE_CLEANUP_MARKER).exists());
        assert_eq!(
            fs::read(second.join(STORAGE_CLEANUP_MARKER)).unwrap(),
            "a".repeat(64).as_bytes()
        );
    }

    #[test]
    fn failed_publication_does_not_arm_or_modify_the_original() {
        let temp = storage_fixture();
        let current = temp.path().join("current");
        let cache = temp.path().join("old-cache");
        let target_root = temp.path().join("target");
        create_direct_source_payload(&current, &cache);
        fs::create_dir(&target_root).unwrap();
        let target = target(&target_root);
        let mut published = copy_payload(&current, &cache, &target, |_, _, _| {}).unwrap();
        let error = prepare_published_cleanup_with(&mut published, &current, &cache, |_, _| {
            Err("storage evidence write failed".into())
        })
        .unwrap_err();
        assert!(error.contains("storage evidence write failed"));
        assert!(rollback_published(&published).is_err());
        assert_eq!(
            fs::read(current.join("managed-games/sources/instance.json")).unwrap(),
            b"source record"
        );
        assert_eq!(fs::read(cache.join("package.zip")).unwrap(), b"archive");
        assert!(!current
            .join(MANAGED_DIRECTORY)
            .join(STORAGE_CLEANUP_MARKER)
            .exists());
        assert!(!cache.join(STORAGE_CLEANUP_MARKER).exists());
        assert!(validate_active_marker(&target_root, true).is_err());
    }

    #[test]
    fn top_level_storage_names_require_exact_lowercase_spelling() {
        let temp = storage_fixture();
        let managed = temp.path().join("managed-games");
        let cache = temp.path().join("cache");
        fs::create_dir_all(managed.join("Sources")).unwrap();
        fs::create_dir(&cache).unwrap();
        assert!(validate_storage_payload(&managed, &cache, &[])
            .unwrap_err()
            .contains("unexpected entry"));

        let current = temp.path().join("current");
        let default = temp.path().join("default");
        let app_data = temp.path().join("app-data");
        let target_root = temp.path().join("target");
        for path in [&current, &default, &app_data, &target_root] {
            fs::create_dir_all(path).unwrap();
        }
        write_marker_state(&current, &marker_with_cleanup(None)).unwrap();
        fs::create_dir(target_root.join("Managed-Games")).unwrap();
        assert!(resolve_target(
            Some(target_root.to_str().unwrap()),
            &current,
            &default,
            &app_data,
            &[],
        )
        .unwrap_err()
        .contains("exact lowercase"));
    }

    #[test]
    fn pending_paths_cannot_delete_even_an_empty_unowned_directory() {
        let temp = storage_fixture();
        let target_root = temp.path().join("target");
        let stranded = temp.path().join("stranded");
        fs::create_dir(&target_root).unwrap();
        fs::create_dir(&stranded).unwrap();
        write_marker_state(
            &target_root,
            &marker_with_cleanup(Some(PendingStorageCleanup {
                token: "a".repeat(64),
                trees: vec![stranded.to_string_lossy().into_owned()],
            })),
        )
        .unwrap();

        assert!(validate_active_marker(&target_root, true).is_err());
        assert!(stranded.is_dir());
        fs::write(stranded.join("payload.bin"), b"payload").unwrap();
        write_marker_state(
            &target_root,
            &marker_with_cleanup(Some(PendingStorageCleanup {
                token: "a".repeat(64),
                trees: vec![stranded.to_string_lossy().into_owned()],
            })),
        )
        .unwrap();
        assert!(validate_active_marker(&target_root, true).is_err());
        assert_eq!(fs::read(stranded.join("payload.bin")).unwrap(), b"payload");
    }

    #[test]
    fn unverified_legacy_bases_prevent_a_partial_move() {
        let temp = storage_fixture();
        let current = temp.path().join("current");
        let cache = temp.path().join("old-cache");
        let target_root = temp.path().join("target");
        create_direct_source_payload(&current, &cache);
        fs::create_dir(&target_root).unwrap();
        let legacy = current.join("managed-games/bases/obsolete/game/Among Us.exe");
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        fs::write(&legacy, b"only surviving game").unwrap();
        assert!(copy_payload(&current, &cache, &target(&target_root), |_, _, _| {}).is_err());
        assert_eq!(fs::read(legacy).unwrap(), b"only surviving game");
        assert!(!target_root.join("managed-games/bases").exists());
        assert!(!target_root.join(STORAGE_MARKER).exists());
    }

    #[test]
    fn verified_copy_moves_direct_source_payload_and_preserves_empty_directories() {
        let temp = storage_fixture();
        let current = temp.path().join("current");
        let cache = temp.path().join("old-cache");
        let target_root = temp.path().join("target");
        create_direct_source_payload(&current, &cache);
        fs::create_dir(&target_root).unwrap();
        let target = target(&target_root);
        let mut last = (0, 0);

        let published = copy_payload(&current, &cache, &target, |copied, total, _| {
            last = (copied, total)
        })
        .unwrap();

        assert_eq!(
            fs::read(target_root.join("managed-games/sources/instance.json")).unwrap(),
            b"source record"
        );
        assert_eq!(
            fs::read(target_root.join("managed-games/workspace/profile/current/profile.bin"))
                .unwrap(),
            b"profile"
        );
        assert_eq!(
            fs::read(target_root.join("cache/package.zip")).unwrap(),
            b"archive"
        );
        assert!(!target_root.join("managed-games/bases").exists());
        assert!(target_root
            .join("managed-games/workspace/profile/current/Empty")
            .is_dir());
        assert_eq!(last.0, last.1);

        rollback_published(&published).unwrap();
        assert!(!target_root.join(MANAGED_DIRECTORY).exists());
        assert!(!target_root.join(CACHE_DIRECTORY).exists());
        assert!(!target_root.join(STORAGE_MARKER).exists());
    }

    #[test]
    fn committed_move_cleans_every_old_owned_subtree_and_disarms_the_copy() {
        let temp = storage_fixture();
        let current = temp.path().join("current");
        let cache = temp.path().join("old-cache");
        let target_root = temp.path().join("target");
        create_direct_source_payload(&current, &cache);
        fs::create_dir(&target_root).unwrap();
        let target = target(&target_root);
        let mut published = copy_payload(&current, &cache, &target, |_, _, _| {}).unwrap();
        prepare_published_cleanup(&mut published, &current, &cache).unwrap();
        assert!(validate_active_marker(&target_root, true).is_ok());
        for path in [
            current.join("managed-games/sources"),
            current.join("managed-games/workspace"),
            current.join(MANAGED_DIRECTORY),
            cache.clone(),
        ] {
            assert!(!path.join(STORAGE_CLEANUP_MARKER).exists());
        }
        for path in [
            target_root.join("managed-games/sources"),
            target_root.join("managed-games/workspace"),
            target_root.join(MANAGED_DIRECTORY),
            target_root.join(CACHE_DIRECTORY),
        ] {
            assert!(!path.join(STORAGE_CLEANUP_MARKER).exists());
        }

        assert!(commit_published_and_cleanup(&mut published, &current, &cache).is_empty());

        assert!(!current.join(MANAGED_DIRECTORY).exists());
        assert!(!cache.exists());
        assert!(validate_active_marker(&current, true).is_err());
        assert_eq!(
            fs::read(target_root.join("cache/package.zip")).unwrap(),
            b"archive"
        );
        for path in [
            target_root.join(MANAGED_DIRECTORY),
            target_root.join("managed-games/sources"),
            target_root.join("managed-games/workspace"),
            target_root.join(CACHE_DIRECTORY),
        ] {
            assert!(!path.join(STORAGE_CLEANUP_MARKER).exists());
        }
        assert!(read_marker(&target_root)
            .unwrap()
            .unwrap()
            .pending_cleanup
            .is_none());
    }

    #[test]
    fn cleanup_requires_the_exact_persisted_ownership_token() {
        let temp = storage_fixture();
        let current = temp.path().join("current");
        let cache = temp.path().join("old-cache");
        let target_root = temp.path().join("target");
        create_direct_source_payload(&current, &cache);
        fs::create_dir(&target_root).unwrap();
        let published =
            copy_payload(&current, &cache, &target(&target_root), |_, _, _| {}).unwrap();
        let marker = target_root
            .join(MANAGED_DIRECTORY)
            .join(STORAGE_CLEANUP_MARKER);
        fs::write(&marker, "b".repeat(64)).unwrap();
        assert!(rollback_published(&published).is_err());
        assert_eq!(fs::read(marker).unwrap(), "b".repeat(64).as_bytes());
        assert_eq!(
            fs::read(target_root.join("managed-games/sources/instance.json")).unwrap(),
            b"source record"
        );
        assert_eq!(
            fs::read(current.join("managed-games/sources/instance.json")).unwrap(),
            b"source record"
        );
    }

    #[test]
    fn matching_marker_and_arbitrary_paths_cannot_authorize_cleanup_on_restart() {
        let temp = storage_fixture();
        let target_root = temp.path().join("target");
        let old = temp.path().join("old");
        let token = "a".repeat(64);
        fs::create_dir(&target_root).unwrap();
        fs::create_dir(&old).unwrap();
        fs::write(old.join("old.bin"), b"old").unwrap();
        create_cleanup_marker(&old, &token).unwrap();
        write_marker_state(
            &target_root,
            &marker_with_cleanup(Some(PendingStorageCleanup {
                token,
                trees: vec![old.to_string_lossy().into_owned()],
            })),
        )
        .unwrap();

        let default = temp.path().join("default");
        let app = temp.path().join("app");
        fs::create_dir(&default).unwrap();
        fs::create_dir(&app).unwrap();
        for _ in 0..2 {
            assert!(
                validate_configured_root(target_root.to_str().unwrap(), &default, &app, &[])
                    .is_err()
            );
            assert!(resolve_target(
                Some(target_root.to_str().unwrap()),
                &default,
                &default,
                &app,
                &[]
            )
            .is_err());
            assert_eq!(fs::read(old.join("old.bin")).unwrap(), b"old");
            assert!(read_marker(&target_root)
                .unwrap()
                .unwrap()
                .pending_cleanup
                .is_some());
        }
    }

    #[test]
    fn final_directory_failure_restores_cleanup_marker() {
        let temp = storage_fixture();
        let tree = temp.path().join("tree");
        let token = "a".repeat(64);
        fs::create_dir(&tree).unwrap();
        fs::write(tree.join("payload.bin"), b"payload").unwrap();
        let manifest = collect_tree(&tree).unwrap().unwrap();
        create_cleanup_marker(&tree, &token).unwrap();

        let error = remove_owned_storage_tree_with(&tree, &manifest, &token, &[], |_| {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "held"))
        })
        .unwrap_err();

        assert!(error.contains("held"));
        assert_eq!(
            fs::read(tree.join(STORAGE_CLEANUP_MARKER)).unwrap(),
            token.as_bytes()
        );
    }

    #[test]
    fn ambiguous_rollback_disarms_cleanup_and_retains_the_copy() {
        let temp = storage_fixture();
        let current = temp.path().join("current");
        let cache = temp.path().join("old-cache");
        let target_root = temp.path().join("target");
        create_direct_source_payload(&current, &cache);
        fs::create_dir(&target_root).unwrap();
        let target = target(&target_root);
        let mut published = copy_payload(&current, &cache, &target, |_, _, _| {}).unwrap();
        prepare_published_cleanup(&mut published, &current, &cache).unwrap();

        disarm_published_cleanup(&published).unwrap();

        assert!(read_marker(&target_root)
            .unwrap()
            .unwrap()
            .pending_cleanup
            .is_none());
        assert_eq!(
            fs::read(target_root.join("managed-games/sources/instance.json")).unwrap(),
            b"source record"
        );
        assert_eq!(
            fs::read(current.join("managed-games/sources/instance.json")).unwrap(),
            b"source record"
        );
        for path in [
            current.join("managed-games/sources"),
            current.join("managed-games/workspace"),
            current.join("managed-games/bases"),
            current.join(MANAGED_DIRECTORY),
            cache.clone(),
            target_root.join("managed-games/sources"),
            target_root.join("managed-games/workspace"),
            target_root.join(MANAGED_DIRECTORY),
            target_root.join(CACHE_DIRECTORY),
        ] {
            assert!(!path.join(STORAGE_CLEANUP_MARKER).exists());
        }
    }

    #[test]
    fn rollback_refuses_replaced_cleanup_evidence_and_new_user_files() {
        let temp = storage_fixture();
        let current = temp.path().join("current");
        let cache = temp.path().join("old-cache");
        let target_root = temp.path().join("target");
        create_direct_source_payload(&current, &cache);
        fs::create_dir(&target_root).unwrap();
        let target = target(&target_root);
        let published = copy_payload(&current, &cache, &target, |_, _, _| {}).unwrap();
        let keep = target_root.join("managed-games/workspace/keep.bin");
        fs::write(&keep, b"user data").unwrap();
        assert!(rollback_published(&published).is_err());
        assert_eq!(fs::read(&keep).unwrap(), b"user data");
        let replaced = target_root
            .join(MANAGED_DIRECTORY)
            .join(STORAGE_CLEANUP_MARKER);
        fs::write(&replaced, "b".repeat(64)).unwrap();
        assert!(disarm_published_cleanup(&published).is_err());
        assert!(rollback_published(&published).is_err());
        assert_eq!(fs::read(replaced).unwrap(), "b".repeat(64).as_bytes());
        assert_eq!(
            fs::read(current.join("managed-games/sources/instance.json")).unwrap(),
            b"source record"
        );
    }

    #[test]
    fn abandoned_precommit_evidence_cannot_clean_the_authoritative_root() {
        let temp = storage_fixture();
        let current = temp.path().join("current");
        let cache = temp.path().join("old-cache");
        let target_root = temp.path().join("target");
        let default = temp.path().join("default");
        let app_data = temp.path().join("app-data");
        create_direct_source_payload(&current, &cache);
        for path in [&target_root, &default, &app_data] {
            fs::create_dir(path).unwrap();
        }
        write_marker_state(&current, &marker_with_cleanup(None)).unwrap();
        let target = target(&target_root);
        let mut published = copy_payload(&current, &cache, &target, |_, _, _| {}).unwrap();
        prepare_published_cleanup(&mut published, &current, &cache).unwrap();

        assert!(resolve_target(
            Some(target_root.to_str().unwrap()),
            &current,
            &default,
            &app_data,
            &[],
        )
        .unwrap_err()
        .contains("destination package cache already exists"));
        assert_eq!(
            fs::read(current.join("managed-games/sources/instance.json")).unwrap(),
            b"source record"
        );
    }

    #[test]
    fn first_run_can_move_empty_storage_and_return_to_the_shared_default() {
        let temp = storage_fixture();
        let app = temp.path().join("app");
        let custom = temp.path().join("custom");
        fs::create_dir(&app).unwrap();
        fs::create_dir(&custom).unwrap();
        fs::write(app.join("settings.json"), b"settings").unwrap();
        let first = resolve_target(Some(custom.to_str().unwrap()), &app, &app, &app, &[])
            .unwrap()
            .unwrap();
        let cache = app.join(CACHE_DIRECTORY);
        let mut published = copy_payload(&app, &cache, &first, |_, _, _| {}).unwrap();
        prepare_published_cleanup(&mut published, &app, &cache).unwrap();
        assert!(commit_published_and_cleanup(&mut published, &app, &cache).is_empty());
        let active =
            validate_configured_root(first.configured_path.as_deref().unwrap(), &app, &app, &[])
                .unwrap();
        let back = resolve_target(None, &active, &app, &app, &[])
            .unwrap()
            .unwrap();
        let custom_cache = active.join(CACHE_DIRECTORY);
        let mut restored = copy_payload(&active, &custom_cache, &back, |_, _, _| {}).unwrap();
        prepare_published_cleanup(&mut restored, &active, &custom_cache).unwrap();
        assert!(commit_published_and_cleanup(&mut restored, &active, &custom_cache).is_empty());
        validate_default_root(&app, &app, &[]).unwrap();
        assert_eq!(fs::read(app.join("settings.json")).unwrap(), b"settings");
    }

    #[test]
    fn relocation_preserves_exact_workspace_filenames() {
        use std::ffi::OsStr;
        #[cfg(all(unix, not(target_os = "macos")))]
        use std::os::unix::ffi::OsStrExt;

        let temp = storage_fixture();
        let current = temp.path().join("current");
        let cache = temp.path().join("cache");
        let destination = temp.path().join("destination");
        create_direct_source_payload(&current, &cache);
        fs::create_dir(&destination).unwrap();
        let workspace = Path::new("managed-games/workspace/profile/current");
        let saves = [
            (OsStr::new("save-雪-e\u{301}.bin"), b"unicode".as_slice()),
            (OsStr::new("save-\u{fffd}.bin"), b"lookalike".as_slice()),
            #[cfg(all(unix, not(target_os = "macos")))]
            (
                OsStr::from_bytes(b"save-\xff.bin"),
                b"portable save".as_slice(),
            ),
        ];
        for (name, contents) in saves {
            fs::write(current.join(workspace).join(name), contents).unwrap();
        }
        let mut published =
            copy_payload(&current, &cache, &target(&destination), |_, _, _| {}).unwrap();
        prepare_published_cleanup(&mut published, &current, &cache).unwrap();
        assert!(commit_published_and_cleanup(&mut published, &current, &cache).is_empty());
        for (name, contents) in saves {
            assert_eq!(
                fs::read(destination.join(workspace).join(name)).unwrap(),
                contents
            );
        }
    }

    #[test]
    fn restored_default_uses_the_original_root_and_the_application_cache() {
        for shared in [true, false] {
            let temp = storage_fixture();
            let app = temp.path().join("app");
            let default = if shared {
                app.clone()
            } else {
                temp.path().join("local")
            };
            let current = temp.path().join("custom");
            let cache = current.join(CACHE_DIRECTORY);
            create_direct_source_payload(&current, &cache);
            fs::create_dir_all(&app).unwrap();
            fs::create_dir_all(&default).unwrap();
            fs::write(app.join("settings.json"), b"settings").unwrap();
            write_marker_state(&current, &marker_with_cleanup(None)).unwrap();
            let target = resolve_target(None, &current, &default, &app, &[])
                .unwrap()
                .unwrap();
            assert_eq!(target.root, default);
            let mut published = copy_payload(&current, &cache, &target, |_, _, _| {}).unwrap();
            prepare_published_cleanup(&mut published, &current, &cache).unwrap();
            assert!(commit_published_and_cleanup(&mut published, &current, &cache).is_empty());
            validate_default_root(&default, &app, &[]).unwrap();
            assert_eq!(fs::read(app.join("settings.json")).unwrap(), b"settings");
            assert_eq!(fs::read(app.join("cache/package.zip")).unwrap(), b"archive");
            assert_eq!(
                fs::read(default.join("managed-games/sources/instance.json")).unwrap(),
                b"source record"
            );
            assert!(
                validate_configured_root(current.to_str().unwrap(), &default, &app, &[]).is_err()
            );
        }
    }

    #[test]
    fn interruption_before_switch_leaves_the_previous_workspace_usable() {
        let temp = storage_fixture();
        let current = temp.path().join("current");
        let app = temp.path().join("app");
        let cache = app.join(CACHE_DIRECTORY);
        let target_root = temp.path().join("target");
        create_direct_source_payload(&current, &cache);
        fs::create_dir(&target_root).unwrap();
        let published =
            copy_payload(&current, &cache, &target(&target_root), |_, _, _| {}).unwrap();
        drop(published);
        for _ in 0..2 {
            validate_default_root(&current, &app, &[]).unwrap();
            assert!(
                validate_configured_root(target_root.to_str().unwrap(), &current, &app, &[])
                    .is_err()
            );
            assert!(resolve_target(
                Some(target_root.to_str().unwrap()),
                &current,
                &current,
                &app,
                &[]
            )
            .is_err());
            assert_eq!(
                fs::read(current.join("managed-games/workspace/profile/current/profile.bin"))
                    .unwrap(),
                b"profile"
            );
            assert_eq!(fs::read(cache.join("package.zip")).unwrap(), b"archive");
        }
    }

    #[test]
    fn newly_added_source_file_blocks_the_switch_instead_of_being_deleted() {
        let temp = storage_fixture();
        let current = temp.path().join("current");
        let cache = temp.path().join("cache");
        let target_root = temp.path().join("target");
        create_direct_source_payload(&current, &cache);
        fs::create_dir(&target_root).unwrap();
        let mut published =
            copy_payload(&current, &cache, &target(&target_root), |_, _, _| {}).unwrap();
        let added = current.join("managed-games/workspace/profile/current/new-save");
        fs::write(&added, b"last save").unwrap();
        assert!(prepare_published_cleanup(&mut published, &current, &cache).is_err());
        assert!(rollback_published(&published).is_err());
        assert_eq!(fs::read(added).unwrap(), b"last save");
        assert_eq!(
            fs::read(target_root.join("managed-games/workspace/profile/current/profile.bin"))
                .unwrap(),
            b"profile"
        );
    }

    #[test]
    fn failed_cleanup_after_a_late_change_keeps_both_copies_on_restart() {
        for changed_copy in [false, true] {
            let temp = storage_fixture();
            let current = temp.path().join("current");
            let app = temp.path().join("app");
            let cache = app.join(CACHE_DIRECTORY);
            let target_root = temp.path().join("target");
            create_direct_source_payload(&current, &cache);
            fs::create_dir(&target_root).unwrap();
            let mut published =
                copy_payload(&current, &cache, &target(&target_root), |_, _, _| {}).unwrap();
            prepare_published_cleanup(&mut published, &current, &cache).unwrap();
            let changed = if changed_copy {
                target_root.join("cache/package.zip")
            } else {
                cache.join("package.zip")
            };
            fs::write(&changed, b"changed").unwrap();
            assert!(!commit_published_and_cleanup(&mut published, &current, &cache).is_empty());
            drop(published);
            validate_configured_root(target_root.to_str().unwrap(), &current, &app, &[]).unwrap();
            assert_eq!(fs::read(changed).unwrap(), b"changed");
            assert_eq!(
                fs::read(current.join("managed-games/sources/instance.json")).unwrap(),
                b"source record"
            );
            assert_eq!(
                fs::read(target_root.join("managed-games/sources/instance.json")).unwrap(),
                b"source record"
            );
            assert_eq!(
                fs::read(cache.join("package.zip")).unwrap(),
                if changed_copy { b"archive" } else { b"changed" }
            );
        }
    }

    #[test]
    fn late_root_entry_blocks_publication_and_retirement() {
        for after_preparation in [false, true] {
            let temp = storage_fixture();
            let current = temp.path().join("current");
            let app = temp.path().join("app");
            let cache = app.join(CACHE_DIRECTORY);
            let destination = temp.path().join("destination");
            create_direct_source_payload(&current, &cache);
            fs::create_dir(&destination).unwrap();
            let keep = destination.join("unrelated.txt");
            let mut published =
                copy_payload(&current, &cache, &target(&destination), |_, _, message| {
                    if !after_preparation && message.starts_with("Copying") && !keep.exists() {
                        fs::write(&keep, b"not managed").unwrap();
                    }
                })
                .unwrap();
            let prepared = prepare_published_cleanup(&mut published, &current, &cache);
            if after_preparation {
                prepared.unwrap();
                fs::write(&keep, b"not managed").unwrap();
                assert!(!commit_published_and_cleanup(&mut published, &current, &cache).is_empty());
            } else {
                assert!(prepared.is_err());
                rollback_published(&published).unwrap();
            }
            assert_eq!(fs::read(keep).unwrap(), b"not managed");
            validate_default_root(&current, &app, &[]).unwrap();
            assert_eq!(
                fs::read(current.join("managed-games/sources/instance.json")).unwrap(),
                b"source record"
            );
            assert_eq!(fs::read(cache.join("package.zip")).unwrap(), b"archive");
        }
    }

    #[test]
    fn finder_metadata_is_allowed_only_as_an_independent_file() {
        let temp = storage_fixture();
        let root = temp.path().join("default");
        let app = temp.path().join("app");
        let cache = app.join(CACHE_DIRECTORY);
        create_direct_source_payload(&root, &cache);
        let file = root.join(MANAGED_DIRECTORY).join(".DS_Store");
        fs::write(&file, b"finder metadata").unwrap();
        validate_default_root(&root, &app, &[]).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"finder metadata");
        fs::remove_file(&file).unwrap();
        fs::hard_link(cache.join("package.zip"), &file).unwrap();
        assert!(validate_default_root(&root, &app, &[]).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"archive");
        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        assert!(validate_default_root(&root, &app, &[]).is_err());
    }

    #[test]
    fn startup_checks_storage_roots_without_walking_other_profiles() {
        let temp = storage_fixture();
        let root = temp.path().join("custom");
        let app = temp.path().join("app");
        let cache = root.join(CACHE_DIRECTORY);
        create_direct_source_payload(&root, &cache);
        fs::create_dir(&app).unwrap();
        write_marker_state(&root, &marker_with_cleanup(None)).unwrap();
        let other = root.join("managed-games/workspace/other");
        fs::create_dir(&other).unwrap();
        fs::hard_link(cache.join("package.zip"), other.join("linked.zip")).unwrap();
        validate_configured_root(root.to_str().unwrap(), &app, &app, &[]).unwrap();
        assert_eq!(
            fs::read(root.join("managed-games/workspace/profile/current/profile.bin")).unwrap(),
            b"profile"
        );
        assert!(validate_storage_payload(&root.join(MANAGED_DIRECTORY), &cache, &[]).is_err());
        fs::write(cache.join(STORAGE_CLEANUP_MARKER), b"interrupted").unwrap();
        assert!(validate_configured_root(root.to_str().unwrap(), &app, &app, &[]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn oversized_sparse_cache_blocks_only_relocation() {
        let temp = storage_fixture();
        let root = temp.path().join("default");
        let app = temp.path().join("app");
        let cache = app.join(CACHE_DIRECTORY);
        create_direct_source_payload(&root, &cache);
        let large = cache.join("large.zip");
        File::create(&large)
            .unwrap()
            .set_len(MAX_STORAGE_BYTES + 1)
            .unwrap();
        validate_default_root(&root, &app, &[]).unwrap();
        assert!(
            validate_storage_payload(&root.join(MANAGED_DIRECTORY), &cache, &[])
                .unwrap_err()
                .contains("safe relocation limit")
        );
        assert_eq!(fs::metadata(large).unwrap().len(), MAX_STORAGE_BYTES + 1);
        assert_eq!(
            fs::read(root.join("managed-games/workspace/profile/current/profile.bin")).unwrap(),
            b"profile"
        );
    }

    #[test]
    fn interrupted_copy_cannot_replace_or_clean_a_late_destination() {
        let temp = storage_fixture();
        let current = temp.path().join("current");
        let app = temp.path().join("app");
        let cache = app.join(CACHE_DIRECTORY);
        let destination = temp.path().join("destination");
        create_direct_source_payload(&current, &cache);
        fs::create_dir(&destination).unwrap();
        let keep = destination.join("managed-games/foreign");
        let copy = copy_payload(&current, &cache, &target(&destination), |_, _, message| {
            if message.starts_with("Copying") && !keep.exists() {
                fs::create_dir(keep.parent().unwrap()).unwrap();
                fs::write(&keep, b"not managed").unwrap();
            }
        });
        assert!(copy.is_err());
        assert_eq!(fs::read(&keep).unwrap(), b"not managed");
        assert!(
            validate_configured_root(destination.to_str().unwrap(), &current, &app, &[]).is_err()
        );
        validate_default_root(&current, &app, &[]).unwrap();
        assert_eq!(
            fs::read(current.join("managed-games/sources/instance.json")).unwrap(),
            b"source record"
        );
        assert_eq!(fs::read(cache.join("package.zip")).unwrap(), b"archive");
    }

    #[test]
    fn source_overlap_or_a_nested_custom_target_cannot_reach_cleanup() {
        let temp = storage_fixture();
        let current = temp.path().join("current");
        let app = temp.path().join("app");
        let default = temp.path().join("default");
        let nested = default.join("child");
        let game = current.join("managed-games/workspace/game");
        for path in [&nested, &app, &game] {
            fs::create_dir_all(path).unwrap();
        }
        write_marker_state(&current, &marker_with_cleanup(None)).unwrap();
        fs::write(game.join("Among Us.exe"), b"protected").unwrap();
        assert!(resolve_target(
            Some(nested.to_str().unwrap()),
            &current,
            &default,
            &app,
            &[]
        )
        .is_err());
        let alias = current.join("MANAGED-GAMES/workspace/game");
        assert!(
            validate_configured_root(current.to_str().unwrap(), &default, &app, &[alias]).is_err()
        );
        assert!(
            resolve_target(None, &current, &default, &app, std::slice::from_ref(&game)).is_err()
        );
        assert_eq!(fs::read(game.join("Among Us.exe")).unwrap(), b"protected");
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn a_linked_ancestor_cannot_redirect_storage() {
        let temp = storage_fixture();
        let real = temp.path().join("real");
        let linked = temp.path().join("linked");
        let default = temp.path().join("default");
        let app = temp.path().join("app");
        for path in [&real.join("child"), &default, &app] {
            fs::create_dir_all(path).unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&real, &linked).unwrap();
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd")
            .current_dir(temp.path())
            .args(["/d", "/c", "mklink", "/J", "linked", "real"])
            .output()
            .unwrap()
            .status
            .success());
        let selected = linked.join("child");
        assert!(resolve_target(
            Some(selected.to_str().unwrap()),
            &default,
            &default,
            &app,
            &[]
        )
        .is_err());
        write_marker_state(&real.join("child"), &marker_with_cleanup(None)).unwrap();
        assert!(validate_configured_root(selected.to_str().unwrap(), &default, &app, &[]).is_err());
        assert!(real.join("child").join(STORAGE_MARKER).is_file());
    }

    #[test]
    fn target_must_be_empty_and_separate_from_sources() {
        let temp = storage_fixture();
        let current = temp.path().join("current");
        let default = temp.path().join("default");
        let app_data = temp.path().join("app-data");
        let target = temp.path().join("target");
        let game = temp.path().join("game");
        for path in [&current, &default, &app_data, &target, &game] {
            fs::create_dir_all(path).unwrap();
        }
        write_marker_state(&current, &marker_with_cleanup(None)).unwrap();
        fs::write(target.join("notes.txt"), b"owned by user").unwrap();
        assert!(resolve_target(
            Some(target.to_str().unwrap()),
            &current,
            &default,
            &app_data,
            std::slice::from_ref(&game),
        )
        .unwrap_err()
        .contains("empty folder"));
        assert!(resolve_target(
            Some(game.to_str().unwrap()),
            &current,
            &default,
            &app_data,
            std::slice::from_ref(&game),
        )
        .unwrap_err()
        .contains("Among Us source"));
    }

    #[test]
    fn configured_custom_root_requires_ownership_marker_and_known_contents() {
        let temp = storage_fixture();
        let target = temp.path().join("target");
        let default = temp.path().join("default");
        let app_data = temp.path().join("app-data");
        for path in [&target, &default, &app_data] {
            fs::create_dir_all(path).unwrap();
        }
        assert!(
            validate_configured_root(target.to_str().unwrap(), &default, &app_data, &[])
                .unwrap_err()
                .contains("not owned")
        );

        write_marker_state(&target, &marker_with_cleanup(None)).unwrap();
        fs::create_dir(target.join(MANAGED_DIRECTORY)).unwrap();
        assert!(
            validate_configured_root(target.to_str().unwrap(), &default, &app_data, &[]).is_ok()
        );

        fs::write(target.join("unrelated.txt"), b"user data").unwrap();
        assert!(
            validate_configured_root(target.to_str().unwrap(), &default, &app_data, &[])
                .unwrap_err()
                .contains("unexpected files")
        );
    }

    #[cfg(unix)]
    #[test]
    fn every_managed_subtree_rejects_links_independently() {
        use std::os::unix::fs::symlink;

        for relative in [
            "managed-games/sources/link",
            "managed-games/bases/link",
            "managed-games/workspace/profile/.stage.1/link",
            "cache/link",
        ] {
            let temp = storage_fixture();
            let root = temp.path().join("root");
            let outside = temp.path().join("outside");
            fs::create_dir_all(root.join("managed-games/sources")).unwrap();
            fs::create_dir_all(root.join("managed-games/bases")).unwrap();
            fs::create_dir_all(root.join("managed-games/workspace/profile/.stage.1")).unwrap();
            fs::create_dir_all(root.join("cache")).unwrap();
            fs::create_dir(&outside).unwrap();
            symlink(&outside, root.join(relative)).unwrap();

            assert!(validate_storage_payload(
                &root.join(MANAGED_DIRECTORY),
                &root.join(CACHE_DIRECTORY),
                &[],
            )
            .unwrap_err()
            .contains("reparse"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn linked_storage_target_is_rejected() {
        use std::os::unix::fs::symlink;
        let temp = storage_fixture();
        let current = temp.path().join("current");
        let default = temp.path().join("default");
        let app_data = temp.path().join("app-data");
        let real_target = temp.path().join("real-target");
        let linked_target = temp.path().join("linked-target");
        for path in [&current, &default, &app_data, &real_target] {
            fs::create_dir_all(path).unwrap();
        }
        symlink(&real_target, &linked_target).unwrap();
        assert!(resolve_target(
            Some(linked_target.to_str().unwrap()),
            &current,
            &default,
            &app_data,
            &[],
        )
        .unwrap_err()
        .contains("non-linked"));
    }
}
