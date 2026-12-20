//! ProfileManager: persist profile records and manage a profile's on-disk
//! `BepInEx/plugins` (install a mod DLL, extract a release zip, enable/disable
//! a plugin). All operations take an explicit `profiles_root` so they are
//! tested against temp directories.
//!
//! Records serialize in camelCase to match the frontend's TypeScript types
//! (`packageId`, `crewColor`, `gameBuild`).

use crate::types::{
    valid_levelimposter_map_id, LobbyManifest, ManifestMod, ModSource, ModTag, MAX_MANIFEST_MAPS,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

const MAX_PROFILE_ID_BYTES: usize = 64;
const MAX_DLL_NAME_BYTES: usize = 180;
const MAX_PROFILE_JSON_BYTES: u64 = 2 * 1024 * 1024;
const MAX_PLUGIN_BYTES: u64 = 256 * 1024 * 1024;
const MAX_PLUGIN_ARCHIVE_ENTRIES: usize = 4_096;
const MAX_PLUGIN_ARCHIVE_PATH_BYTES: usize = 1_024;
const MAX_TOU_BUNDLE_FILES: usize = 64;
const MAX_TOU_BUNDLE_BYTES: u64 = 384 * 1024 * 1024;
pub const TOU_BUNDLE_MARKER: &str = ".perfectsync-tou-mira.json";
pub const TOU_ROOT_DLL: &str = "TownOfUsMira.dll";
const TOU_PACKAGE_ID: &str = "AU-Avengers/TOU-Mira";
const TOU_BUNDLED_PACKAGE_IDS: &[&str] = &[
    "All-Of-Us-Mods/MiraAPI",
    "NuclearPowered/Reactor",
    "miniduikboot/Mini.RegionInstall",
];
pub const TOU_REQUIRED_FILES: &[&str] = &[
    "plugins/Mini.RegionInstall.dll",
    "plugins/MiraAPI.dll",
    "plugins/Reactor.dll",
    "plugins/TownOfUsMira.dll",
    "config/at.duikbo.regioninstall.cfg",
];

/// Dependency DLLs supplied by the complete Town of Us game package. Profile
/// copies are retained separately so they can resume if Town of Us is removed.
pub const TOU_RUNTIME_PLUGIN_FILES: &[&str] = &[
    "plugins/Mini.RegionInstall.dll",
    "plugins/MiraAPI.dll",
    "plugins/Reactor.dll",
];
static SAVE_LOCK: Mutex<()> = Mutex::new(());
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledMod {
    pub package_id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub repo: Option<String>,
    pub version: String,
    #[serde(default)]
    pub versions: Vec<String>,
    pub enabled: bool,
    pub source: ModSource,
    pub tags: Vec<ModTag>,
    #[serde(default)]
    pub managed: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub personal: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub update: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub update_asset: Option<String>,
    /// installed plugin file name, used to enable/disable/remove the mod
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub plugin_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub asset: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TouBundleManifest {
    files: Vec<String>,
    #[serde(default)]
    archive_sha256: Option<[u8; 32]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileRecord {
    pub id: String,
    pub name: String,
    pub crew_color: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub game_build: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub game_instance_id: Option<String>,
    #[serde(default)]
    pub mods: Vec<InstalledMod>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub levelimposter_maps: Vec<String>,
}

/// A directory of profiles, each `<root>/<id>/profile.json` plus its BepInEx tree.
pub struct ProfileStore {
    pub root: PathBuf,
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

pub(crate) fn is_windows_device_name(name: &str) -> bool {
    let stem = name
        .trim_end_matches(['.', ' '])
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"))
}

/// Validate the one portable component used for every profile directory.
pub fn validate_profile_id(id: &str) -> io::Result<()> {
    if id.is_empty()
        || id.len() > MAX_PROFILE_ID_BYTES
        || !id.is_ascii()
        || id.ends_with('.')
        || id.ends_with(' ')
        || is_windows_device_name(id)
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(invalid("invalid profile id"));
    }
    let mut components = Path::new(id).components();
    if !matches!(components.next(), Some(Component::Normal(_))) || components.next().is_some() {
        return Err(invalid("invalid profile id"));
    }
    Ok(())
}

/// Validate a single ASCII-only portable DLL filename. Paths and disabled-name suffixes are not accepted.
pub fn validate_dll_name(name: &str) -> io::Result<()> {
    if !name.is_ascii() {
        return Err(invalid(
            "DLL file name must be an ASCII-only portable basename",
        ));
    }
    if name.is_empty()
        || name.len() > MAX_DLL_NAME_BYTES
        || name.ends_with('.')
        || name.ends_with(' ')
        || name.chars().any(|c| {
            c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
        || is_windows_device_name(name)
        || !name
            .rsplit_once('.')
            .is_some_and(|(stem, ext)| !stem.is_empty() && ext.eq_ignore_ascii_case("dll"))
    {
        return Err(invalid("invalid DLL file name"));
    }
    let mut components = Path::new(name).components();
    if !matches!(components.next(), Some(Component::Normal(_))) || components.next().is_some() {
        return Err(invalid("invalid DLL file name"));
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn is_reparse(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
pub(crate) fn is_reparse(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

pub(crate) fn reject_reparse(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if is_reparse(&metadata) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("refusing reparse-point path {}", path.display()),
        )),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

pub(crate) fn unique_sibling(path: &Path, label: &str) -> io::Result<PathBuf> {
    let parent = path
        .parent()
        .ok_or_else(|| invalid("destination has no parent directory"))?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("destination has no portable file name"))?;
    for _ in 0..128 {
        let number = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{name}.{label}.{}.{number}", std::process::id()));
        match fs::symlink_metadata(&candidate) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(candidate),
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a unique temporary path",
    ))
}

#[cfg(windows)]
pub(crate) fn atomic_replace(source: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }
    let source: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    let destination: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    let result = unsafe {
        MoveFileExW(
            source.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
pub(crate) fn atomic_replace(source: &Path, destination: &Path) -> io::Result<()> {
    fs::rename(source, destination)
}

fn sync_parent(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        File::open(path)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

fn checked_profile_dir(root: &Path, id: &str, create: bool) -> io::Result<PathBuf> {
    validate_profile_id(id)?;
    reject_reparse(root)?;
    let dir = root.join(id);
    reject_reparse(&dir)?;
    if create {
        fs::create_dir_all(&dir)?;
        reject_reparse(&dir)?;
    }
    Ok(dir)
}

fn validate_record(profile: &ProfileRecord) -> io::Result<()> {
    validate_profile_id(&profile.id)?;
    let mut files = HashSet::new();
    for file in profile.mods.iter().filter_map(|m| m.file.as_deref()) {
        validate_dll_name(file)?;
        if !files.insert(file.to_ascii_lowercase()) {
            return Err(invalid(
                "profile contains duplicate or case-colliding DLL filenames",
            ));
        }
    }
    if profile.levelimposter_maps.len() > MAX_MANIFEST_MAPS {
        return Err(invalid("profile contains too many LevelImposter maps"));
    }
    let mut maps = HashSet::with_capacity(profile.levelimposter_maps.len());
    for id in &profile.levelimposter_maps {
        if !valid_levelimposter_map_id(id) || !maps.insert(id.to_ascii_lowercase()) {
            return Err(invalid(
                "profile contains invalid or duplicate LevelImposter map ids",
            ));
        }
    }
    Ok(())
}

impl ProfileStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn profile_dir(&self, id: &str) -> io::Result<PathBuf> {
        checked_profile_dir(&self.root, id, false)
    }

    fn reject_case_collision(&self, id: &str) -> io::Result<()> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        for entry in entries {
            let entry = entry?;
            if let Some(other) = entry.file_name().to_str() {
                if other != id && other.eq_ignore_ascii_case(id) {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "profile id collides case-insensitively with an existing profile",
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn save(&self, profile: &ProfileRecord) -> io::Result<()> {
        self.save_with_publisher(profile, atomic_replace)
    }

    fn save_with_publisher<F>(&self, profile: &ProfileRecord, publish: F) -> io::Result<()>
    where
        F: FnOnce(&Path, &Path) -> io::Result<()>,
    {
        validate_record(profile)?;
        let json = serde_json::to_vec_pretty(profile)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        if json.len() as u64 > MAX_PROFILE_JSON_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "profile manifest exceeds the size limit",
            ));
        }

        let _guard = SAVE_LOCK
            .lock()
            .map_err(|_| io::Error::other("profile save lock is poisoned"))?;
        reject_reparse(&self.root)?;
        fs::create_dir_all(&self.root)?;
        reject_reparse(&self.root)?;
        self.reject_case_collision(&profile.id)?;

        let dir = checked_profile_dir(&self.root, &profile.id, false)?;
        let created_dir = match fs::create_dir(&dir) {
            Ok(()) => true,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => false,
            Err(error) => return Err(error),
        };
        let manifest = dir.join("profile.json");
        let mut tmp = None;
        let result = (|| {
            reject_reparse(&dir)?;
            reject_reparse(&manifest)?;
            if manifest.exists() {
                self.load(&profile.id)?;
            }
            let tmp_path = unique_sibling(&manifest, "tmp")?;
            let mut file = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&tmp_path)?;
            tmp = Some(tmp_path.clone());
            file.write_all(&json)?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            sync_parent(&dir)?;
            reject_reparse(&manifest)?;
            publish(&tmp_path, &manifest)
        })();
        if result.is_err() {
            if let Some(tmp) = tmp {
                match fs::remove_file(tmp) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(_) => {}
                }
            }
            if created_dir && reject_reparse(&dir).is_ok() {
                match fs::remove_dir(&dir) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(_) => {}
                }
            }
        }
        result
    }

    /// `Ok(None)` means absent. Invalid, unreadable, or corrupt data is an error.
    pub fn load(&self, id: &str) -> io::Result<Option<ProfileRecord>> {
        let dir = checked_profile_dir(&self.root, id, false)?;
        let manifest = dir.join("profile.json");
        reject_reparse(&manifest)?;
        let metadata = match fs::metadata(&manifest) {
            Ok(metadata) => metadata,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if metadata.len() > MAX_PROFILE_JSON_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "profile manifest exceeds the size limit",
            ));
        }
        if !metadata.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "profile manifest is not a regular file",
            ));
        }
        let text = fs::read_to_string(&manifest)?;
        let profile: ProfileRecord = serde_json::from_str(&text)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        validate_record(&profile)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        if profile.id != id {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "persisted profile id does not match its directory",
            ));
        }
        Ok(Some(profile))
    }

    pub fn list(&self) -> io::Result<Vec<ProfileRecord>> {
        reject_reparse(&self.root)?;
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut ids = HashSet::new();
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if file_type.is_symlink() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "profile root contains a symlink or reparse point",
                ));
            }
            if !file_type.is_dir() {
                continue;
            }
            let name = entry.file_name().into_string().map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidData, "non-Unicode profile id")
            })?;
            if !ids.insert(name.to_ascii_lowercase()) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "profile ids collide case-insensitively",
                ));
            }
            validate_profile_id(&name)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
            let profile = self.load(&name)?.ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "profile directory has no manifest",
                )
            })?;
            out.push(profile);
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }

    pub fn delete(&self, id: &str) -> io::Result<()> {
        let dir = checked_profile_dir(&self.root, id, false)?;
        match fs::symlink_metadata(&dir) {
            Ok(metadata) if is_reparse(&metadata) => {
                return Err(invalid("refusing to delete a profile reparse point"));
            }
            Ok(metadata) if metadata.is_dir() => {
                self.load(id)?
                    .ok_or_else(|| invalid("profile directory has no manifest"))?;
                fs::remove_dir_all(dir)?;
            }
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "profile is not a directory",
                ))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        Ok(())
    }
}

/// Encode a profile's enabled, shareable mods into a lobby manifest.
/// Mod versions, release assets, and LevelImposter maps are preserved exactly.
pub fn to_manifest(profile: &ProfileRecord) -> LobbyManifest {
    let shared = profile.mods.iter().filter(|installed| {
        installed.enabled && !installed.personal && installed.source != ModSource::File
    });
    let levelimposter_enabled = shared.clone().any(|installed| {
        installed
            .package_id
            .eq_ignore_ascii_case("DigiWorm0/LevelImposter")
            || installed
                .repo
                .as_deref()
                .is_some_and(|repo| repo.eq_ignore_ascii_case("DigiWorm0/LevelImposter"))
    });
    let town_of_us_enabled = shared.clone().any(|installed| {
        installed.package_id.eq_ignore_ascii_case(TOU_PACKAGE_ID)
            || installed
                .repo
                .as_deref()
                .is_some_and(|repo| repo.eq_ignore_ascii_case(TOU_PACKAGE_ID))
    });
    LobbyManifest {
        v: 1,
        name: Some(profile.name.clone()),
        platform: None,
        game_build: None,
        mods: shared
            .filter(|m| {
                !(town_of_us_enabled
                    && TOU_BUNDLED_PACKAGE_IDS.iter().any(|bundled| {
                        m.package_id.eq_ignore_ascii_case(bundled)
                            || m.repo
                                .as_deref()
                                .is_some_and(|repo| repo.eq_ignore_ascii_case(bundled))
                    }))
            })
            .map(|m| ManifestMod {
                id: m.repo.as_ref().unwrap_or(&m.package_id).clone(),
                v: m.version.clone(),
                asset: m.asset.clone(),
            })
            .collect(),
        levelimposter_maps: if levelimposter_enabled {
            profile.levelimposter_maps.clone()
        } else {
            Vec::new()
        },
        loader: None,
    }
}

fn checked_plugins_dir(profiles_root: &Path, id: &str, create: bool) -> io::Result<PathBuf> {
    let profile = checked_profile_dir(profiles_root, id, create)?;
    let bep = profile.join("BepInEx");
    let plugins = bep.join("plugins");
    for path in [&bep, &plugins] {
        reject_reparse(path)?;
    }
    if create {
        fs::create_dir_all(&plugins)?;
        for path in [&bep, &plugins] {
            reject_reparse(path)?;
        }
    }
    Ok(plugins)
}

fn reject_case_collision(dir: &Path, name: &str) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let other = entry.file_name().into_string().map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidData, "non-Unicode plugin filename")
        })?;
        if other != name && other.eq_ignore_ascii_case(name) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "plugin filename collides case-insensitively",
            ));
        }
    }
    Ok(())
}

fn publish_plugin<R: Read>(
    profiles_root: &Path,
    id: &str,
    name: &str,
    mut reader: R,
    expected: u64,
) -> io::Result<PathBuf> {
    validate_dll_name(name)?;
    let plugins = checked_plugins_dir(profiles_root, id, true)?;
    reject_case_collision(&plugins, name)?;
    let destination = plugins.join(name);
    reject_reparse(&destination)?;
    let tmp = unique_sibling(&destination, "install")?;
    let result = (|| {
        let mut output = OpenOptions::new().create_new(true).write(true).open(&tmp)?;
        if expected == 0 || expected > MAX_PLUGIN_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "plugin DLL is empty or exceeds the expanded-size limit",
            ));
        }
        if io::copy(&mut reader.by_ref().take(expected + 1), &mut output)? != expected {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "plugin DLL size changed during installation",
            ));
        }
        output.sync_all()?;
        sync_parent(&plugins)?;
        reject_reparse(&destination)?;
        atomic_replace(&tmp, &destination)?;
        Ok(destination.clone())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub fn plugin_sha256(profiles_root: &Path, profile_id: &str, file: &str) -> io::Result<String> {
    validate_dll_name(file)?;
    let plugins = checked_plugins_dir(profiles_root, profile_id, false)?;
    reject_case_collision(&plugins, file)?;
    let path = plugins.join(file);
    let metadata = fs::symlink_metadata(&path)?;
    if is_reparse(&metadata)
        || !metadata.is_file()
        || metadata.len() == 0
        || metadata.len() > MAX_PLUGIN_BYTES
    {
        return Err(invalid("installed plugin is not a valid regular DLL file"));
    }
    crate::loader::regular_file_digest(&path)?
        .map(crate::loader::digest_hex)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "installed plugin disappeared"))
}

/// Copy a bare mod DLL into a profile's plugins directory. Returns the path.
pub fn install_plugin_dll(profiles_root: &Path, id: &str, dll_src: &Path) -> io::Result<PathBuf> {
    reject_reparse(dll_src)?;
    let metadata = fs::metadata(dll_src)?;
    if !metadata.is_file() {
        return Err(invalid("plugin source is not a regular file"));
    }
    let name = dll_src
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| invalid("source has no portable file name"))?;
    publish_plugin(
        profiles_root,
        id,
        name,
        File::open(dll_src)?,
        metadata.len(),
    )
}

/// Write downloaded plugin bytes into a profile's plugins directory atomically.
pub fn install_plugin_bytes(
    profiles_root: &Path,
    id: &str,
    file_name: &str,
    bytes: &[u8],
) -> io::Result<PathBuf> {
    publish_plugin(
        profiles_root,
        id,
        file_name,
        Cursor::new(bytes),
        bytes.len() as u64,
    )
}

/// Extract one catalog-declared DLL from a release ZIP without materializing
/// any archive-controlled path. The expected DLL must occur exactly once.
pub fn install_plugin_zip_bytes(
    profiles_root: &Path,
    id: &str,
    dll_name: &str,
    bytes: &[u8],
) -> io::Result<PathBuf> {
    validate_profile_id(id)?;
    validate_dll_name(dll_name)?;
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if archive.is_empty()
        || archive.len() > MAX_PLUGIN_ARCHIVE_ENTRIES
        || archive.has_duplicate_names()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "plugin ZIP is empty, too large or has duplicate names",
        ));
    }

    let mut selected = None;
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let entry_name = entry.name()?;
        if entry_name.len() > MAX_PLUGIN_ARCHIVE_PATH_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "plugin ZIP contains an overlong path",
            ));
        }
        let basename = entry_name.rsplit(['/', '\\']).next().unwrap_or_default();
        if !basename.eq_ignore_ascii_case(dll_name) {
            continue;
        }
        crate::loader::normalized_zip_path(&entry_name)?;
        if entry.is_dir() || entry.enclosed_name().is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "plugin ZIP uses an unsafe path for the declared DLL",
            ));
        }
        if entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "plugin ZIP declares the DLL as a symbolic link",
            ));
        }
        if entry.size() == 0 || entry.size() > MAX_PLUGIN_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "plugin DLL is empty or exceeds the expanded-size limit",
            ));
        }
        if selected.replace(index).is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "plugin ZIP contains the declared DLL more than once",
            ));
        }
    }

    let index = selected.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("plugin ZIP does not contain {dll_name}"),
        )
    })?;
    let entry = archive
        .by_index(index)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let expected = entry.size();
    publish_plugin(profiles_root, id, dll_name, entry, expected)
}

fn valid_tou_bundle_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_DLL_NAME_BYTES
        && name.is_ascii()
        && !name.chars().any(|c| {
            c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
        && !name.ends_with(['.', ' '])
        && !is_windows_device_name(name)
}

fn tou_bundle_relative(enclosed: &Path) -> io::Result<Option<PathBuf>> {
    let components: Vec<_> = enclosed
        .components()
        .filter_map(|component| match component {
            Component::Normal(component) => component.to_str(),
            _ => None,
        })
        .collect();
    let Some(bepinex) = components
        .iter()
        .position(|component| component.eq_ignore_ascii_case("BepInEx"))
    else {
        return Ok(None);
    };
    if components.len() != bepinex + 3 {
        return Ok(None);
    }
    let directory = components[bepinex + 1];
    let name = components[bepinex + 2];
    if !valid_tou_bundle_name(name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Town of Us ZIP contains a non-portable package filename",
        ));
    }
    let selected = tou_bundle_file(directory, name);
    Ok(selected.then(|| {
        PathBuf::from(if directory.eq_ignore_ascii_case("plugins") {
            "plugins"
        } else {
            "config"
        })
        .join(name)
    }))
}

fn tou_bundle_file(directory: &str, name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    (directory.eq_ignore_ascii_case("plugins")
        && (lower.ends_with(".dll") || lower.ends_with(".bundle") || lower.ends_with(".catalog")))
        || (directory.eq_ignore_ascii_case("config")
            && lower.ends_with(".cfg")
            && lower != "bepinex.cfg")
}

pub fn tou_package_config_name(path: &str) -> Option<&str> {
    let (directory, name) = path.rsplit_once('/')?;
    (directory.eq_ignore_ascii_case("BepInEx/config")
        && valid_tou_bundle_name(name)
        && tou_bundle_file("config", name))
    .then_some(name)
}

fn validate_tou_relative(relative: &Path) -> io::Result<()> {
    let components: Vec<_> = relative.components().collect();
    if components.len() != 2
        || !matches!(components[0], Component::Normal(_))
        || !matches!(components[1], Component::Normal(_))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Town of Us bundle manifest contains an unsafe path",
        ));
    }
    let directory = components[0].as_os_str().to_str().unwrap_or_default();
    let name = components[1].as_os_str().to_str().unwrap_or_default();
    if !matches!(directory, "plugins" | "config")
        || !valid_tou_bundle_name(name)
        || !tou_bundle_file(directory, name)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Town of Us bundle manifest contains an invalid file",
        ));
    }
    Ok(())
}

fn checked_profile_bepinex_dir(
    profiles_root: &Path,
    id: &str,
    create: bool,
) -> io::Result<PathBuf> {
    let profile = checked_profile_dir(profiles_root, id, create)?;
    let bepinex = profile.join("BepInEx");
    reject_reparse(&bepinex)?;
    if create {
        fs::create_dir_all(&bepinex)?;
        reject_reparse(&bepinex)?;
    }
    Ok(bepinex)
}

fn read_tou_bundle_manifest(bepinex: &Path) -> io::Result<(Vec<PathBuf>, Option<[u8; 32]>)> {
    let marker = bepinex.join(TOU_BUNDLE_MARKER);
    reject_reparse(&marker)?;
    let metadata = match fs::metadata(&marker) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok((Vec::new(), None)),
        Err(error) => return Err(error),
    };
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > MAX_PROFILE_JSON_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Town of Us bundle marker is invalid",
        ));
    }
    let manifest: TouBundleManifest = serde_json::from_reader(File::open(&marker)?)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if manifest.files.len() > MAX_TOU_BUNDLE_FILES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Town of Us bundle marker has too many files",
        ));
    }
    let mut seen = HashSet::new();
    let files = manifest
        .files
        .into_iter()
        .map(|name| {
            let relative = PathBuf::from(name);
            validate_tou_relative(&relative)?;
            let folded = relative
                .to_string_lossy()
                .replace('\\', "/")
                .to_ascii_lowercase();
            if !seen.insert(folded) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Town of Us bundle marker has duplicate files",
                ));
            }
            Ok(relative)
        })
        .collect::<io::Result<Vec<_>>>()?;
    Ok((files, manifest.archive_sha256))
}

pub fn tou_bundle_matches_archive(
    profiles_root: &Path,
    id: &str,
    bytes: &[u8],
) -> io::Result<bool> {
    let bepinex = checked_profile_bepinex_dir(profiles_root, id, false)?;
    let (_, expected) = read_tou_bundle_manifest(&bepinex)?;
    Ok(expected.is_some_and(|hash| hash == <[u8; 32]>::from(Sha256::digest(bytes))))
}

/// Return the profile-relative files owned by the complete Town of Us release.
pub fn tou_bundle_files(profiles_root: &Path, id: &str) -> io::Result<Vec<PathBuf>> {
    let bepinex = checked_profile_bepinex_dir(profiles_root, id, false)?;
    read_tou_bundle_manifest(&bepinex).map(|(files, _)| files)
}

pub fn tou_bundle_config_names(bepinex: &Path) -> io::Result<HashSet<String>> {
    reject_reparse(bepinex)?;
    let (files, _) = read_tou_bundle_manifest(bepinex)?;
    Ok(files
        .iter()
        .filter_map(|file| file.strip_prefix("config").ok())
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .collect())
}

fn publish_tou_bundle(bepinex: &Path, stage: &Path, incoming: &[PathBuf]) -> io::Result<()> {
    let (mut targets, _) = read_tou_bundle_manifest(bepinex)?;
    for folder in ["plugins", "config"] {
        reject_reparse(&bepinex.join(folder))?;
    }
    for relative in &mut targets {
        let path = bepinex.join(&*relative);
        if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"))
        {
            let disabled = path.with_file_name(format!(
                "{}.disabled",
                path.file_name().unwrap().to_string_lossy()
            ));
            reject_reparse(&disabled)?;
            if disabled.try_exists()? {
                if path.try_exists()? {
                    return Err(invalid("both enabled and disabled package plugins exist"));
                }
                relative.set_file_name(disabled.file_name().unwrap());
            }
        }
    }
    for relative in incoming {
        let path = bepinex.join(relative);
        let parent = path.parent().unwrap();
        let name = path.file_name().unwrap().to_str().unwrap();
        if parent.try_exists()? {
            reject_case_collision(parent, name)?;
        }
        let mut candidates = vec![relative.clone()];
        if name.to_ascii_lowercase().ends_with(".dll") {
            let disabled = format!("{name}.disabled");
            if parent.try_exists()? {
                reject_case_collision(parent, &disabled)?;
            }
            candidates.push(relative.with_file_name(disabled));
        }
        for candidate in candidates {
            let destination = bepinex.join(&candidate);
            reject_reparse(&destination)?;
            if destination.try_exists()? && !targets.contains(&candidate) {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!(
                        "Town of Us package would overwrite an unowned file {}",
                        candidate.display()
                    ),
                ));
            }
        }
    }
    targets.extend_from_slice(incoming);
    targets.sort();
    targets.dedup();
    let marker = Path::new(TOU_BUNDLE_MARKER);
    targets.push(marker.to_path_buf());
    let backup = unique_sibling(&bepinex.join(marker), "backup")?;
    crate::loader::commit_staged_files_with_sentinel(
        stage,
        bepinex,
        &backup,
        &targets,
        &[],
        Some(marker),
        |source, destination| fs::rename(source, destination),
    )
}

/// Remove every file owned by a previously installed Town of Us release bundle.
pub fn remove_tou_bundle(profiles_root: &Path, id: &str) -> io::Result<()> {
    let bepinex = checked_profile_bepinex_dir(profiles_root, id, false)?;
    let stage = unique_sibling(&bepinex.join(TOU_BUNDLE_MARKER), "remove")?;
    publish_tou_bundle(&bepinex, &stage, &[])
}

/// Extract the complete, bounded Town of Us plugin/config payload into a
/// transactionally staged profile. Loader/core files remain app-owned.
pub fn install_tou_bundle_zip_bytes(
    profiles_root: &Path,
    id: &str,
    bytes: &[u8],
) -> io::Result<String> {
    validate_profile_id(id)?;
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if archive.is_empty()
        || archive.len() > MAX_PLUGIN_ARCHIVE_ENTRIES
        || archive.has_duplicate_names()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Town of Us ZIP is empty, too large or has duplicate names",
        ));
    }
    let layout = crate::loader::ZipLayout::town_of_us(&archive)?;
    let mut selected = Vec::new();
    let mut archive_names = HashSet::new();
    let mut total_bytes = 0_u64;
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let Some((path, false)) = layout.entry_path(&entry)? else {
            continue;
        };
        let Some(relative) = tou_bundle_relative(&path)? else {
            continue;
        };
        if entry.size() == 0 || entry.size() > MAX_PLUGIN_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Town of Us package file is empty or too large",
            ));
        }
        total_bytes = total_bytes.checked_add(entry.size()).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Town of Us expanded size overflow",
            )
        })?;
        if total_bytes > MAX_TOU_BUNDLE_BYTES || selected.len() >= MAX_TOU_BUNDLE_FILES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Town of Us package exceeds managed bundle limits",
            ));
        }
        let folded = relative
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        if !archive_names.insert(folded.clone()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Town of Us ZIP contains duplicate package files",
            ));
        }
        if TOU_RUNTIME_PLUGIN_FILES
            .iter()
            .chain(crate::tou_cosmetics::MODERN_PACKAGE_FILES)
            .any(|runtime_file| folded.eq_ignore_ascii_case(runtime_file))
        {
            continue;
        }
        selected.push((index, relative, entry.size()));
    }
    crate::tou_cosmetics::validate_package_files(|name| {
        archive_names.contains(&name.to_ascii_lowercase())
    })?;
    let bepinex = checked_profile_bepinex_dir(profiles_root, id, true)?;
    let stage = unique_sibling(&bepinex.join(".perfectsync-tou-mira"), "install")?;
    fs::create_dir(&stage)?;
    let result = (|| {
        for (index, relative, expected_size) in &selected {
            let mut entry = archive
                .by_index(*index)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            let output_path = stage.join(relative);
            let parent = output_path
                .parent()
                .ok_or_else(|| invalid("Town of Us staged file has no parent"))?;
            fs::create_dir_all(parent)?;
            let mut output = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&output_path)?;
            let copied = io::copy(&mut entry.by_ref().take(*expected_size + 1), &mut output)?;
            if copied != *expected_size {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Town of Us package file changed size while extracting",
                ));
            }
            output.sync_all()?;
        }
        let incoming: Vec<_> = selected
            .into_iter()
            .map(|(_, relative, _)| relative)
            .collect();
        let files: Vec<String> = incoming
            .iter()
            .map(|relative| relative.to_string_lossy().replace('\\', "/"))
            .collect();
        let marker_bytes = serde_json::to_vec(&TouBundleManifest {
            files,
            archive_sha256: Some(Sha256::digest(bytes).into()),
        })
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let mut output = File::create(stage.join(TOU_BUNDLE_MARKER))?;
        output.write_all(&marker_bytes)?;
        output.sync_all()?;
        drop(output);
        publish_tou_bundle(&bepinex, &stage, &incoming)?;
        Ok(TOU_ROOT_DLL.to_string())
    })();
    let _ = fs::remove_dir_all(&stage);
    result
}

/// Remove a plugin file (enabled or `.disabled`) from a profile.
pub fn remove_plugin(profiles_root: &Path, id: &str, file_name: &str) -> io::Result<()> {
    validate_dll_name(file_name)?;
    let plugins = checked_plugins_dir(profiles_root, id, false)?;
    let active = plugins.join(file_name);
    let disabled = plugins.join(format!("{file_name}.disabled"));
    reject_reparse(&active)?;
    reject_reparse(&disabled)?;
    match (active.try_exists()?, disabled.try_exists()?) {
        (true, true) => return Err(invalid("both enabled and disabled plugin files exist")),
        (true, false) => fs::remove_file(active)?,
        (false, true) => fs::remove_file(disabled)?,
        (false, false) => {}
    }
    Ok(())
}

/// Enable/disable a plugin by toggling a `.disabled` suffix (BepInEx only loads `.dll`).
pub fn set_plugin_enabled(
    profiles_root: &Path,
    id: &str,
    dll_name: &str,
    enabled: bool,
) -> io::Result<()> {
    validate_dll_name(dll_name)?;
    let plugins = checked_plugins_dir(profiles_root, id, false)?;
    let active = plugins.join(dll_name);
    let disabled = plugins.join(format!("{dll_name}.disabled"));
    reject_reparse(&active)?;
    reject_reparse(&disabled)?;
    let active_exists = match fs::metadata(&active) {
        Ok(metadata) if metadata.is_file() => true,
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "plugin is not a regular file",
            ))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };
    let disabled_exists = match fs::metadata(&disabled) {
        Ok(metadata) if metadata.is_file() => true,
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "disabled plugin is not a regular file",
            ))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };
    if active_exists && disabled_exists {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "both enabled and disabled plugin files exist",
        ));
    }
    sync_parent(&plugins)?;
    if enabled {
        if disabled_exists {
            atomic_replace(&disabled, &active)?;
        } else if !active_exists {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "plugin file not found",
            ));
        }
    } else if active_exists {
        atomic_replace(&active, &disabled)?;
    } else if !disabled_exists {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "plugin file not found",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loader;

    fn sample_profile() -> ProfileRecord {
        ProfileRecord {
            id: "tou-night".into(),
            name: "ToU night".into(),
            crew_color: "#9b7bff".into(),
            game_build: Some("17.0.1".into()),
            game_instance_id: Some("steam".into()),
            mods: vec![InstalledMod {
                package_id: "AU-Avengers/TOU-Mira".into(),
                name: "Town of Us - Mira".into(),
                repo: Some("AU-Avengers/TOU-Mira".into()),
                version: "1.6.3".into(),
                versions: vec!["1.6.3".into()],
                enabled: true,
                source: ModSource::Github,
                tags: vec![ModTag::Role, ModTag::AllClient],
                managed: false,
                personal: false,
                update: None,
                update_asset: None,
                plugin_sha256: None,
                file: Some("TownOfUsMira.dll".into()),
                asset: Some("TownOfUsMira.zip".into()),
            }],
            levelimposter_maps: Vec::new(),
        }
    }

    #[test]
    fn store_round_trips_and_uses_camel_case() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ProfileStore::new(tmp.path());
        let p = sample_profile();
        store.save(&p).unwrap();

        // round-trip
        assert_eq!(store.load("tou-night").unwrap().unwrap(), p);
        let all = store.list().unwrap();
        assert_eq!(all.len(), 1);

        // serialized keys must match the TS types
        let raw = fs::read_to_string(tmp.path().join("tou-night").join("profile.json")).unwrap();
        assert!(raw.contains("\"packageId\""));
        assert!(raw.contains("\"crewColor\""));
        assert!(raw.contains("\"gameBuild\""));
        assert!(raw.contains("\"gameInstanceId\": \"steam\""));
        assert!(raw.contains("\"all-client\"")); // ModTag kebab
        assert!(raw.contains("\"github\"")); // ModSource lowercase

        store.delete("tou-night").unwrap();
        assert!(store.load("tou-night").unwrap().is_none());
    }

    #[test]
    fn profiles_persist_independent_game_instances() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ProfileStore::new(tmp.path());
        let mut steam = sample_profile();
        steam.id = "steam-profile".into();
        steam.name = "Steam profile".into();
        steam.game_instance_id = Some("steam".into());
        let mut epic = sample_profile();
        epic.id = "epic-profile".into();
        epic.name = "Epic profile".into();
        epic.game_instance_id = Some("epic".into());

        store.save(&steam).unwrap();
        store.save(&epic).unwrap();

        assert_eq!(
            store
                .load("steam-profile")
                .unwrap()
                .unwrap()
                .game_instance_id
                .as_deref(),
            Some("steam")
        );
        assert_eq!(
            store
                .load("epic-profile")
                .unwrap()
                .unwrap()
                .game_instance_id
                .as_deref(),
            Some("epic")
        );
    }

    #[test]
    fn failed_first_save_removes_the_profile_directory_it_created() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ProfileStore::new(tmp.path());
        let profile = sample_profile();
        let profile_dir = tmp.path().join(&profile.id);

        let error = store
            .save_with_publisher(&profile, |_, _| {
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "injected publication failure",
                ))
            })
            .unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(!profile_dir.exists());
    }

    #[test]
    fn failed_first_save_and_delete_leave_unowned_files_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ProfileStore::new(tmp.path());
        let profile = sample_profile();
        let sentinel = tmp.path().join(&profile.id).join("personal.txt");
        let error = store
            .save_with_publisher(&profile, |_, _| {
                fs::write(&sentinel, b"keep")?;
                Err(io::ErrorKind::PermissionDenied.into())
            })
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read(&sentinel).unwrap(), b"keep");
        assert!(store.delete(&profile.id).is_err());
        assert_eq!(fs::read(sentinel).unwrap(), b"keep");
    }

    #[test]
    fn failed_update_preserves_the_existing_profile_and_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ProfileStore::new(tmp.path());
        let old_profile = sample_profile();
        store.save(&old_profile).unwrap();
        let profile_dir = tmp.path().join(&old_profile.id);
        let manifest = profile_dir.join("profile.json");
        let old_manifest = fs::read(&manifest).unwrap();
        let marker = profile_dir.join("keep");
        fs::write(&marker, b"existing profile data").unwrap();

        let mut update = old_profile.clone();
        update.name = "replacement".into();
        for failure in [io::ErrorKind::PermissionDenied, io::ErrorKind::StorageFull] {
            let error = store
                .save_with_publisher(&update, |_, _| Err(failure.into()))
                .unwrap_err();
            assert_eq!(error.kind(), failure);
            assert!(profile_dir.is_dir());
            assert_eq!(fs::read(&manifest).unwrap(), old_manifest);
            assert_eq!(fs::read(&marker).unwrap(), b"existing profile data");
            let reopened = ProfileStore::new(tmp.path());
            assert_eq!(
                reopened.load(&old_profile.id).unwrap().as_ref(),
                Some(&old_profile)
            );
        }
        store.save(&update).unwrap();
        assert_eq!(store.load(&update.id).unwrap(), Some(update));
        assert_eq!(fs::read(marker).unwrap(), b"existing profile data");
    }

    #[test]
    fn rejects_non_ascii_dll_names_as_non_portable() {
        for name in ["Mód.dll", "\u{212a}ey.dll"] {
            let error = validate_dll_name(name).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            assert!(error.to_string().contains("ASCII-only portable basename"));
        }

        let tmp = tempfile::tempdir().unwrap();
        let store = ProfileStore::new(tmp.path());
        let mut profile = sample_profile();
        profile.mods[0].file = Some("\u{212a}ey.dll".into());
        let error = store.save(&profile).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(!tmp.path().join(&profile.id).exists());

        let error = install_plugin_bytes(tmp.path(), "safe", "\u{212a}ey.dll", b"x").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(!tmp.path().join("safe").exists());
    }

    #[test]
    fn to_manifest_keeps_enabled_mods_and_round_trips() {
        let mut p = sample_profile();
        p.mods.push(InstalledMod {
            package_id: "Disabled/Mod".into(),
            name: "Disabled".into(),
            repo: None,
            version: "0.1".into(),
            versions: vec!["0.1".into()],
            enabled: false,
            source: ModSource::Github,
            tags: vec![],
            managed: false,
            personal: false,
            update: None,
            update_asset: None,
            plugin_sha256: None,
            file: None,
            asset: None,
        });
        let manifest = to_manifest(&p);
        // disabled mod is excluded
        assert_eq!(manifest.mods.len(), 1);
        assert_eq!(manifest.mods[0].id, "AU-Avengers/TOU-Mira");
        assert_eq!(manifest.mods[0].v, "1.6.3");
        assert_eq!(manifest.mods[0].asset.as_deref(), Some("TownOfUsMira.zip"));
        assert!(manifest.game_build.is_none());
        // survives a codec round-trip
        let code = crate::codec::encode(&manifest).unwrap();
        assert_eq!(crate::codec::decode(&code).unwrap(), manifest);
    }

    #[test]
    fn personal_additions_survive_restart_without_changing_shared_requirements() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ProfileStore::new(tmp.path());
        let mut profile = sample_profile();
        profile.mods[0].personal = true;
        let mut maps = profile.mods[0].clone();
        maps.package_id = "DigiWorm0/LevelImposter".into();
        maps.repo = Some(maps.package_id.clone());
        maps.file = Some("LevelImposter.dll".into());
        profile.mods.push(maps);
        profile
            .levelimposter_maps
            .push("0ed1f569-eaf5-4ef6-b91c-f41ad78d4018".into());
        let mut shared = profile.mods[0].clone();
        shared.package_id = "NuclearPowered/Reactor".into();
        shared.repo = Some(shared.package_id.clone());
        shared.file = Some("Reactor.dll".into());
        shared.personal = false;
        profile.mods.push(shared);
        store.save(&profile).unwrap();
        let persisted = store.load(&profile.id).unwrap().unwrap();
        let manifest = to_manifest(&persisted);
        assert_eq!(manifest.mods.len(), 1);
        assert_eq!(manifest.mods[0].id, "NuclearPowered/Reactor");
        assert!(manifest.levelimposter_maps.is_empty());
    }

    #[test]
    fn to_manifest_keeps_town_of_us_bundle_dependencies_atomic() {
        let mut p = sample_profile();
        p.mods.push(InstalledMod {
            package_id: "NuclearPowered/Reactor".into(),
            name: "Reactor".into(),
            repo: Some("NuclearPowered/Reactor".into()),
            version: "2.3.0".into(),
            versions: vec!["2.3.0".into()],
            enabled: true,
            source: ModSource::Github,
            tags: vec![ModTag::Library],
            managed: true,
            personal: false,
            update: None,
            update_asset: None,
            plugin_sha256: None,
            file: Some("Reactor.dll".into()),
            asset: Some("Reactor.dll".into()),
        });

        let manifest = to_manifest(&p);
        assert_eq!(manifest.mods.len(), 1);
        assert_eq!(manifest.mods[0].id, TOU_PACKAGE_ID);

        p.mods[0].enabled = false;
        let without_tou = to_manifest(&p);
        assert_eq!(without_tou.mods.len(), 1);
        assert_eq!(without_tou.mods[0].id, "NuclearPowered/Reactor");
    }

    #[test]
    fn to_manifest_includes_maps_only_with_enabled_levelimposter() {
        let map_id = "0ed1f569-eaf5-4ef6-b91c-f41ad78d4018";
        let mut profile = sample_profile();
        profile.levelimposter_maps.push(map_id.into());
        profile.mods.push(InstalledMod {
            package_id: "DigiWorm0/LevelImposter".into(),
            name: "LevelImposter".into(),
            repo: Some("DigiWorm0/LevelImposter".into()),
            version: "v0.21.2-beta".into(),
            versions: vec!["v0.21.2-beta".into()],
            enabled: true,
            source: ModSource::Github,
            tags: vec![ModTag::Map],
            managed: false,
            personal: false,
            update: None,
            update_asset: None,
            plugin_sha256: None,
            file: Some("LevelImposter.dll".into()),
            asset: Some("LevelImposter.dll".into()),
        });

        assert_eq!(to_manifest(&profile).levelimposter_maps, [map_id]);
        profile
            .mods
            .iter_mut()
            .find(|installed| installed.package_id == "DigiWorm0/LevelImposter")
            .unwrap()
            .enabled = false;
        assert!(to_manifest(&profile).levelimposter_maps.is_empty());
    }

    fn plugin_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        {
            let mut archive = zip::ZipWriter::new(&mut bytes);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            for (name, contents) in entries {
                archive.start_file(*name, options).unwrap();
                archive.write_all(contents).unwrap();
            }
            archive.finish().unwrap();
        }
        bytes.into_inner()
    }

    fn tou_profile_zip(identity: u8, include_legacy: bool) -> Vec<u8> {
        let mut entries = TOU_REQUIRED_FILES
            .iter()
            .chain(crate::tou_cosmetics::LEGACY_PACKAGE_FILES)
            .map(|relative| (format!("Release/BepInEx/{relative}"), vec![identity]))
            .collect::<Vec<_>>();
        entries.push(("Release/BepInEx/config/BepInEx.cfg".into(), vec![identity]));
        if include_legacy {
            entries.push((
                "Release/BepInEx/plugins/LegacyBundled.dll".into(),
                vec![identity],
            ));
        }
        let mut bytes = Cursor::new(Vec::new());
        {
            let mut archive = zip::ZipWriter::new(&mut bytes);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            for (name, contents) in entries {
                archive.start_file(name, options).unwrap();
                archive.write_all(&contents).unwrap();
            }
            archive.finish().unwrap();
        }
        bytes.into_inner()
    }

    #[test]
    fn cached_bundle_must_match_the_exact_approved_archive() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let zip = tou_profile_zip(b'1', false);
        assert!(!tou_bundle_matches_archive(root, "p1", &zip).unwrap());
        install_tou_bundle_zip_bytes(root, "p1", &zip).unwrap();
        assert!(tou_bundle_matches_archive(root, "p1", &zip).unwrap());
        assert!(!tou_bundle_matches_archive(root, "p1", &tou_profile_zip(b'2', false)).unwrap());
        let marker = root.join("p1/BepInEx").join(TOU_BUNDLE_MARKER);
        fs::write(&marker, br#"{"files":["plugins/TownOfUsMira.dll"]}"#).unwrap();
        assert!(!tou_bundle_matches_archive(root, "p1", &zip).unwrap());
        fs::write(&marker, br#"{"files":[],"extra":true}"#).unwrap();
        assert!(tou_bundle_matches_archive(root, "p1", &zip).is_err());
    }

    #[test]
    fn replaces_the_owned_tou_profile_bundle_as_one_package() {
        let tmp = tempfile::tempdir().unwrap();
        let plugins = loader::profile_plugins_dir(tmp.path(), "p1");
        fs::create_dir_all(&plugins).unwrap();
        fs::write(plugins.join("User.dll"), b"user").unwrap();
        fs::write(plugins.join("MiraAPI.dll"), b"standalone mira").unwrap();

        let file =
            install_tou_bundle_zip_bytes(tmp.path(), "p1", &tou_profile_zip(b'1', true)).unwrap();
        assert_eq!(file, TOU_ROOT_DLL);
        assert_eq!(fs::read(plugins.join(TOU_ROOT_DLL)).unwrap(), b"1");
        assert!(plugins.join("LegacyBundled.dll").is_file());
        assert_eq!(
            fs::read(plugins.join("MiraAPI.dll")).unwrap(),
            b"standalone mira"
        );
        assert!(tmp
            .path()
            .join("p1/BepInEx/config/at.duikbo.regioninstall.cfg")
            .is_file());

        install_tou_bundle_zip_bytes(tmp.path(), "p1", &tou_profile_zip(b'2', false)).unwrap();
        assert_eq!(fs::read(plugins.join(TOU_ROOT_DLL)).unwrap(), b"2");
        assert!(!plugins.join("LegacyBundled.dll").exists());
        assert_eq!(fs::read(plugins.join("User.dll")).unwrap(), b"user");
        assert_eq!(
            fs::read(plugins.join("MiraAPI.dll")).unwrap(),
            b"standalone mira"
        );

        remove_tou_bundle(tmp.path(), "p1").unwrap();
        assert!(!plugins.join(TOU_ROOT_DLL).exists());
        assert!(!tmp
            .path()
            .join("p1/BepInEx")
            .join(TOU_BUNDLE_MARKER)
            .exists());
        assert_eq!(
            fs::read(plugins.join("MiraAPI.dll")).unwrap(),
            b"standalone mira"
        );
        assert_eq!(fs::read(plugins.join("User.dll")).unwrap(), b"user");
    }

    #[test]
    fn preserves_unowned_tou_config_and_replaces_owned_config() {
        let tmp = tempfile::tempdir().unwrap();
        let config = tmp
            .path()
            .join("p1/BepInEx/config/at.duikbo.regioninstall.cfg");
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(&config, b"unowned config").unwrap();

        let error = install_tou_bundle_zip_bytes(tmp.path(), "p1", &tou_profile_zip(b'1', false))
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&config).unwrap(), b"unowned config");

        fs::remove_file(&config).unwrap();
        install_tou_bundle_zip_bytes(tmp.path(), "p1", &tou_profile_zip(b'1', false)).unwrap();
        assert_eq!(fs::read(&config).unwrap(), b"1");

        install_tou_bundle_zip_bytes(tmp.path(), "p1", &tou_profile_zip(b'2', false)).unwrap();
        assert_eq!(fs::read(&config).unwrap(), b"2");

        remove_tou_bundle(tmp.path(), "p1").unwrap();
        assert!(!config.exists());

        fs::write(&config, b"personal config").unwrap();
        let error = install_tou_bundle_zip_bytes(tmp.path(), "p1", &tou_profile_zip(b'2', false))
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&config).unwrap(), b"personal config");
    }

    #[test]
    fn package_collision_preserves_disabled_plugin_and_prior_release() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        install_tou_bundle_zip_bytes(root, "p1", &tou_profile_zip(b'1', false)).unwrap();
        let plugins = loader::profile_plugins_dir(root, "p1");
        let disabled = plugins.join("LegacyBundled.dll.disabled");
        fs::write(&disabled, b"personal").unwrap();
        assert!(install_tou_bundle_zip_bytes(root, "p1", &tou_profile_zip(b'2', true)).is_err());
        assert_eq!(fs::read(plugins.join(TOU_ROOT_DLL)).unwrap(), b"1");
        remove_tou_bundle(root, "p1").unwrap();
        assert_eq!(fs::read(disabled).unwrap(), b"personal");
    }

    #[cfg(unix)]
    #[test]
    fn package_removal_refuses_redirected_config_before_removing_plugins() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        install_tou_bundle_zip_bytes(root, "p1", &tou_profile_zip(b'1', false)).unwrap();
        let config = root.join("p1/BepInEx/config");
        let external = root.join("external");
        fs::rename(&config, &external).unwrap();
        std::os::unix::fs::symlink(&external, &config).unwrap();
        assert!(remove_tou_bundle(root, "p1").is_err());
        assert_eq!(
            fs::read(external.join("at.duikbo.regioninstall.cfg")).unwrap(),
            b"1"
        );
        assert_eq!(
            fs::read(root.join("p1/BepInEx/plugins/TownOfUsMira.dll")).unwrap(),
            b"1"
        );
    }

    #[test]
    fn plugin_zip_rejects_aliases_and_size_mismatch_before_replacement() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let installed = install_plugin_bytes(root, "p1", "Mod.dll", b"old").unwrap();
        let mut wrong_size = plugin_zip(&[("Mod.dll", b"replacement")]);
        let central = wrong_size
            .windows(4)
            .position(|b| b == b"PK\x01\x02")
            .unwrap();
        wrong_size[central + 24] = 1;
        let mut duplicate = plugin_zip(&[("Mod.dll", b"new"), ("Alt.dll", b"other")]);
        while let Some(offset) = duplicate.windows(7).position(|name| name == b"Alt.dll") {
            duplicate[offset..offset + 7].copy_from_slice(b"Mod.dll");
        }
        for zip in [
            plugin_zip(&[("x/../Mod.dll", b"new")]),
            plugin_zip(&[("Mod.dll", b"new"), ("dir\\Mod.dll", b"other")]),
            duplicate,
            wrong_size,
        ] {
            assert!(install_plugin_zip_bytes(root, "p1", "Mod.dll", &zip).is_err());
            assert_eq!(fs::read(&installed).unwrap(), b"old");
        }
    }

    #[test]
    fn installs_exact_declared_dll_from_nested_release_zip() {
        let tmp = tempfile::tempdir().unwrap();
        let bytes = plugin_zip(&[
            ("README.md", b"docs"),
            ("BepInEx/plugins/TownOfUs.dll", b"plugin"),
        ]);
        let destination =
            install_plugin_zip_bytes(tmp.path(), "p1", "TownOfUs.dll", &bytes).unwrap();
        assert_eq!(
            destination,
            loader::profile_plugins_dir(tmp.path(), "p1").join("TownOfUs.dll")
        );
        assert_eq!(fs::read(destination).unwrap(), b"plugin");
        assert!(!tmp.path().join("p1").join("README.md").exists());
    }

    #[test]
    fn rejects_ambiguous_or_missing_dll_in_release_zip() {
        let tmp = tempfile::tempdir().unwrap();
        let duplicate = plugin_zip(&[("one/Mod.dll", b"one"), ("two/Mod.dll", b"two")]);
        assert_eq!(
            install_plugin_zip_bytes(tmp.path(), "p1", "Mod.dll", &duplicate)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
        let missing = plugin_zip(&[("Other.dll", b"other")]);
        assert_eq!(
            install_plugin_zip_bytes(tmp.path(), "p1", "Mod.dll", &missing)
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn sharing_preserves_installed_repository_even_without_the_host_catalog() {
        let mut profile = sample_profile();
        for (id, repo) in [
            ("Canonical/Mod", "Alias/Repository"),
            (
                "rewalo/TownOfUsMiraRolesExtension",
                "rewalo/TownOfUsMiraUnleashed",
            ),
            ("raspberrygitq/AleLuduMod", "raspberrygitq/Populoused"),
        ] {
            let installed = &mut profile.mods[0];
            installed.source = ModSource::Catalog;
            installed.package_id = id.into();
            installed.repo = Some(repo.into());
            installed.asset = Some("Release.dll".into());
            let code = crate::codec::encode(&to_manifest(&profile)).unwrap();
            let decoded = crate::codec::decode(&code).unwrap();
            assert_eq!(decoded.mods[0].id, repo);
            assert_eq!(decoded.mods[0].v, "1.6.3");
            assert_eq!(decoded.mods[0].asset.as_deref(), Some("Release.dll"));
        }
        profile.mods[0].repo = None;
        assert_eq!(to_manifest(&profile).mods[0].id, profile.mods[0].package_id);
    }

    #[test]
    fn to_manifest_keeps_custom_github_release_and_asset() {
        // A mod not in the catalog still retains the exact installed GitHub release.
        let p = ProfileRecord {
            id: "p".into(),
            name: "Custom".into(),
            crew_color: "#fff".into(),
            game_build: None,
            game_instance_id: None,
            mods: vec![InstalledMod {
                package_id: "SomeUser/CoolMod".into(),
                name: "CoolMod".into(),
                repo: Some("SomeUser/CoolMod".into()),
                version: "1.2.3".into(),
                versions: vec!["1.2.3".into()],
                enabled: true,
                source: ModSource::Github,
                tags: vec![],
                managed: false,
                personal: false,
                update: None,
                update_asset: None,
                plugin_sha256: None,
                file: Some("CoolMod.dll".into()),
                asset: Some("CoolMod.dll".into()),
            }],
            levelimposter_maps: Vec::new(),
        };
        let m = to_manifest(&p);
        // The recipient derives the repository from the id and installs this exact asset.
        assert_eq!(m.mods[0].id, "SomeUser/CoolMod");
        assert_eq!(m.mods[0].v, "1.2.3");
        assert_eq!(m.mods[0].asset.as_deref(), Some("CoolMod.dll"));
        assert_eq!(
            crate::resolver::parse_repo(&m.mods[0].id).as_deref(),
            Some("SomeUser/CoolMod")
        );
    }

    #[test]
    fn installs_bare_dll() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("Reactor.dll");
        fs::write(&src, b"dll-bytes").unwrap();
        let dest = install_plugin_dll(tmp.path(), "p1", &src).unwrap();
        assert!(dest.ends_with("Reactor.dll"));
        assert_eq!(fs::read(dest).unwrap(), b"dll-bytes");
    }

    #[test]
    fn toggles_plugin_enabled() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("Mod.dll");
        fs::write(&src, b"x").unwrap();
        install_plugin_dll(tmp.path(), "p1", &src).unwrap();
        let plugins = loader::profile_plugins_dir(tmp.path(), "p1");

        set_plugin_enabled(tmp.path(), "p1", "Mod.dll", false).unwrap();
        assert!(!plugins.join("Mod.dll").exists());
        assert!(plugins.join("Mod.dll.disabled").exists());

        set_plugin_enabled(tmp.path(), "p1", "Mod.dll", true).unwrap();
        assert!(plugins.join("Mod.dll").exists());
        assert!(!plugins.join("Mod.dll.disabled").exists());
    }

    #[test]
    fn removal_refuses_ambiguous_enabled_and_disabled_copies() {
        let tmp = tempfile::tempdir().unwrap();
        let active = install_plugin_bytes(tmp.path(), "p1", "Mod.dll", b"old").unwrap();
        let disabled = active.with_file_name("Mod.dll.disabled");
        fs::write(&disabled, b"personal").unwrap();
        assert!(remove_plugin(tmp.path(), "p1", "Mod.dll").is_err());
        assert_eq!(fs::read(active).unwrap(), b"old");
        assert_eq!(fs::read(disabled).unwrap(), b"personal");
    }

    #[test]
    fn changed_approved_dll_is_not_published_even_when_length_matches() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("profiles");
        let game = tmp.path().join("game");
        let store = ProfileStore::new(&root);
        let mut profile = sample_profile();
        let id = &profile.id;
        let active = install_plugin_bytes(&root, id, TOU_ROOT_DLL, b"first").unwrap();
        profile.mods[0].plugin_sha256 = Some(plugin_sha256(&root, id, TOU_ROOT_DLL).unwrap());
        store.save(&profile).unwrap();
        loader::sync_profile_plugins(&root, id, &game).unwrap();
        fs::write(active, b"other").unwrap();
        assert_eq!(
            loader::sync_profile_plugins(&root, id, &game)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
        assert!(loader::profile_plugins_are_current(&root, id, &game, &[]).is_err());
        assert_eq!(
            fs::read(game.join("BepInEx/plugins").join(TOU_ROOT_DLL)).unwrap(),
            b"first"
        );
    }

    #[test]
    fn only_enabled_profile_dlls_reach_the_workspace_and_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("profiles");
        let game = tmp.path().join("game");
        let store = ProfileStore::new(&root);
        let mut profile = sample_profile();
        profile.mods[0].package_id = "owner/Mod".into();
        profile.mods[0].repo = None;
        profile.mods[0].file = Some("Mod.dll".into());
        let id = &profile.id;
        store.save(&profile).unwrap();
        let personal = install_plugin_bytes(&root, id, "Extra.dll", b"personal").unwrap();
        let active = install_plugin_bytes(&root, id, "Mod.dll", b"first").unwrap();
        let plugins = game.join("BepInEx/plugins");
        let installed = plugins.join("Mod.dll");
        loader::sync_profile_plugins(&root, id, &game).unwrap();
        assert_eq!(fs::read(&installed).unwrap(), b"first");
        assert!(!plugins.join("Extra.dll").exists());
        assert!(loader::profile_plugins_are_current(&root, id, &game, &[]).unwrap());

        fs::create_dir(plugins.join("nested")).unwrap();
        let extra = plugins.join("nested/Extra.dll");
        fs::write(&extra, b"unknown").unwrap();
        assert!(!loader::profile_plugins_are_current(&root, id, &game, &[]).unwrap());
        fs::remove_file(extra).unwrap();

        fs::remove_file(&active).unwrap();
        assert!(loader::sync_profile_plugins(&root, id, &game).is_err());
        assert_eq!(fs::read(&installed).unwrap(), b"first");
        install_plugin_bytes(&root, id, "Mod.dll", b"other").unwrap();
        assert!(!loader::profile_plugins_are_current(&root, id, &game, &[]).unwrap());
        loader::sync_profile_plugins(&root, id, &game).unwrap();
        loader::sync_profile_plugins(&root, id, &game).unwrap();
        assert_eq!(fs::read(&installed).unwrap(), b"other");

        profile.mods[0].enabled = false;
        store.save(&profile).unwrap();
        assert!(!loader::profile_plugins_are_current(&root, id, &game, &[]).unwrap());
        loader::sync_profile_plugins(&root, id, &game).unwrap();
        assert!(!installed.exists());
        assert_eq!(fs::read(&active).unwrap(), b"other");
        assert_eq!(fs::read(personal).unwrap(), b"personal");
    }

    #[test]
    fn delete_rejects_unsafe_ids_and_keeps_root() {
        let tmp = tempfile::tempdir().unwrap();
        let sentinel = tmp.path().join("keep.txt");
        fs::write(&sentinel, b"keep").unwrap();
        let store = ProfileStore::new(tmp.path());
        assert!(store.delete("").is_err());
        assert!(store.delete(".").is_err());
        assert!(store.delete("..").is_err());
        assert!(tmp.path().is_dir());
        assert!(sentinel.exists());
    }

    #[test]
    fn install_plugin_bytes_basenames_and_rejects_traversal() {
        let tmp = tempfile::tempdir().unwrap();
        let plugins = loader::profile_plugins_dir(tmp.path(), "p1");

        let dest = install_plugin_bytes(tmp.path(), "p1", "Cool.dll", b"x").unwrap();
        assert_eq!(dest, plugins.join("Cool.dll"));
        assert!(dest.exists());

        assert!(install_plugin_bytes(tmp.path(), "p1", "../evil.dll", b"x").is_err());
        assert!(!plugins.parent().unwrap().join("evil.dll").exists());
    }
    #[test]
    fn corrupt_or_mismatched_profiles_are_reported_and_preserved() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ProfileStore::new(tmp.path());
        let profile_dir = tmp.path().join("safe");
        fs::create_dir_all(&profile_dir).unwrap();
        let manifest = profile_dir.join("profile.json");
        fs::write(&manifest, b"{broken").unwrap();
        assert_eq!(
            store.load("safe").unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        let mut replacement = sample_profile();
        replacement.id = "safe".into();
        assert!(store.save(&replacement).is_err());
        assert_eq!(fs::read(&manifest).unwrap(), b"{broken");

        fs::write(&manifest, serde_json::to_vec(&sample_profile()).unwrap()).unwrap();
        assert_eq!(
            store.load("safe").unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(store.list().is_err());
    }

    #[test]
    fn rejects_reserved_ids_and_dll_names_without_touching_sentinel() {
        let tmp = tempfile::tempdir().unwrap();
        let sentinel = tmp.path().join("sentinel");
        fs::write(&sentinel, b"keep").unwrap();
        for id in ["CON", "aux.txt", "bad.", "bad ", "C:\\escape", "/absolute"] {
            assert!(install_plugin_bytes(tmp.path(), id, "Safe.dll", b"x").is_err());
        }
        for name in [
            "CON.dll",
            "bad.dll.",
            "bad.dll ",
            "dir/mod.dll",
            "x.dll:stream",
        ] {
            assert!(install_plugin_bytes(tmp.path(), "safe", name, b"x").is_err());
        }
        assert_eq!(fs::read(sentinel).unwrap(), b"keep");
    }
}
