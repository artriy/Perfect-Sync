//! LoaderManager: install the Doorstop + BepInEx loader directly into the game
//! folder (the layout every manual install uses, so BepInEx finds everything),
//! and sync the active profile's plugins into it at launch.
//!
//! Why game-dir, not per-profile env redirect: BepInEx-IL2CPP derives its
//! `plugins/`, `config/`, `interop/` paths from the GAME executable directory,
//! not from the Doorstop target DLL. So mods only load when they live under
//! `<game>/BepInEx`. Profiles are kept outside the game dir and their plugins
//! are copied in on launch (instant switch, vanilla stays clean when removed).

use crate::types::Runtime;
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Mutex,
};
use std::time::{SystemTime, UNIX_EPOCH};

/// Game-dir files from the pack root (the rest of the pack is dirs).
pub const BOOTSTRAP_FILES: &[&str] = &["winhttp.dll", "doorstop_config.ini", ".doorstop_version"];

/// The BepInEx IL2CPP preloader (verified against BepInEx 6.0.0-pre.2).
pub const IL2CPP_PRELOADER: &str = "BepInEx.Unity.IL2CPP.dll";

/// Among Us Steam app id, written so a direct launch passes Steam auth.
pub const STEAM_APP_ID: &str = "945360";

const LOADER_MARKER: &str = ".perfectsync_loader";
pub const DOORSTOP_PATCH_MARKER: &str = ".perfectsync_doorstop";
pub const DOORSTOP_PATCH_TRANSACTION: &str = ".doorstop-fix.perfectsync-txn";
pub const MANAGED_TOU_PACKAGE_MARKER: &str = ".perfectsync-tou-package.json";
const DOORSTOP_GC_VARIABLE: &str = "GC_DISABLE_INCREMENTAL";
const MAX_DOORSTOP_CONFIG_BYTES: u64 = 1024 * 1024;
const MANAGED_PLUGINS_MARKER: &str = ".perfectsync-managed.json";
const PLUGIN_SYNC_TRANSACTION: &str = ".plugins.perfectsync-sync";
const PLUGIN_SYNC_STAGE: &str = "sync-stage";
const PLUGIN_SYNC_BACKUP: &str = "sync-old";
const PLUGIN_SYNC_JOURNAL: &str = "journal.json";
const PLUGIN_SYNC_JOURNAL_PENDING: &str = "journal.pending";
const PLUGIN_SYNC_COMMITTED: &str = "committed";
const PLUGIN_SYNC_COMMITTED_PENDING: &str = "committed.pending";
pub const UNMANAGED_QUARANTINE_DIR: &str = ".perfectsync-quarantine";
const QUARANTINE_MANIFEST_PENDING: &str = "manifest.pending.json";
const QUARANTINE_MANIFEST: &str = "manifest.json";
const MAX_PLUGIN_SYNC_JOURNAL_BYTES: u64 = 2 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 8_192;
const MAX_ZIP_PATH_BYTES: usize = 1_024;
const MAX_ZIP_ENTRY_BYTES: u64 = 512 * 1024 * 1024;
const MAX_ZIP_EXPANDED_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_MANAGED_MARKER_BYTES: u64 = 1024 * 1024;
const MAX_MANAGED_PLUGINS: usize = 4_096;
const MAX_MANAGED_PLUGIN_BYTES: u64 = 512 * 1024 * 1024;
const MAX_MANAGED_PLUGIN_TOTAL_BYTES: u64 = 1024 * 1024 * 1024;
const LEVELIMPOSTER_MAP_DIRECTORY: &str = "LevelImposter";
const MANAGED_LEVELIMPOSTER_MAPS_MARKER: &str = ".perfectsync-maps.json";
const SPLASH_SCREEN_ORIGINAL: &str =
    "BepInEx/patchers/BepInEx.SplashScreen/BepInEx.SplashScreen.GUI.exe";
const SPLASH_SCREEN_RUNTIME_NAME: &str =
    "BepInEx/patchers/BepInEx.SplashScreen/Among Us.SplashScreen.GUI.exe";
const SPLASH_SCREEN_CONFIG: &str = "BepInEx.SplashScreen.cfg";
const THETA_SPLASH_PATCHER: &str =
    "BepInEx/patchers/ThetaHalo.SplashScreen/SplashScreen.PatcherPlugin.dll";
const THETA_SPLASH_LOG: &str = "BepInEx/patchers/ThetaHalo.SplashScreen/splash.log";
const TOU_GC_FIX: &str = "BepInEx/patchers/Il2CppInteropGcFix.dll";
const TOU_RELEASE_ROOT: &str = "TouMira-x64-Release /";
const MAX_MANAGED_LEVELIMPOSTER_MAPS: usize = 4_096;
const MAX_MANAGED_LEVELIMPOSTER_MAP_BYTES: u64 = 256 * 1024 * 1024;
const MAX_MANAGED_LEVELIMPOSTER_MAP_TOTAL_BYTES: u64 = 1024 * 1024 * 1024;
static QUARANTINE_COUNTER: AtomicU64 = AtomicU64::new(0);
static PACK_CACHE_LOCK: Mutex<()> = Mutex::new(());
static LOADER_LOCK: Mutex<()> = Mutex::new(());
static SYNC_LOCK: Mutex<()> = Mutex::new(());

/// True if a BepInEx loader installed by THIS app is present (winhttp proxy,
/// IL2CPP preloader, and our marker). A foreign/old install lacking the marker
/// reads false, so the app reinstalls the current build (auto-heals stale loaders).
pub fn has_loader(game_dir: &Path) -> bool {
    validate_pack_root(game_dir).is_ok() && installed_version(game_dir).is_some()
}

fn doorstop_patch_record(version: &str, arch: &str) -> io::Result<String> {
    cache_component(version)?;
    if !matches!(arch, "x86" | "x64") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unsupported Doorstop architecture",
        ));
    }
    Ok(format!("{version}:win:{arch}"))
}

/// True when the pinned Windows Doorstop patch was applied for this game architecture.
///
/// Among Us remains a Windows executable on every supported host. Linux uses
/// Proton and macOS uses Wine, so both must load the Windows proxy selected
/// from the actual PE bitness rather than a host-native Doorstop library.
pub fn has_doorstop_patch(game_dir: &Path, version: &str, arch: &str) -> bool {
    let Ok(expected) = doorstop_patch_record(version, arch) else {
        return false;
    };
    loader_record(game_dir, DOORSTOP_PATCH_MARKER).is_some_and(|record| record == expected)
}

pub fn has_doorstop_patch_marker(game_dir: &Path) -> bool {
    game_dir
        .join("BepInEx")
        .join(DOORSTOP_PATCH_MARKER)
        .is_file()
}

/// Remove only Perfect Sync's patch marker after an unchecked full reinstall.
pub fn clear_doorstop_patch_marker(game_dir: &Path) -> io::Result<()> {
    let bepinex = game_dir.join("BepInEx");
    let marker = bepinex.join(DOORSTOP_PATCH_MARKER);
    crate::profile::reject_reparse(game_dir)?;
    crate::profile::reject_reparse(&bepinex)?;
    match fs::symlink_metadata(&marker) {
        Ok(metadata) if metadata.is_file() && !crate::profile::is_reparse(&metadata) => {
            fs::remove_file(marker)
        }
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Doorstop patch marker is not a regular file",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// True if the recorded loader build is older than `latest` (so it should be
/// reinstalled). A missing/blank record counts as outdated.
pub fn is_outdated(installed: Option<&str>, latest: &str) -> bool {
    let Some(current) = installed else {
        return true;
    };
    if current == latest {
        return false;
    }
    match crate::version::cmp(latest, current) {
        Some(std::cmp::Ordering::Greater) => true,
        Some(_) => false,
        None => true,
    }
}

/// The loader build id this app recorded (e.g. "be.764"), if any.
pub fn installed_version(game_dir: &Path) -> Option<String> {
    loader_record(game_dir, LOADER_MARKER)
}

fn loader_record(game_dir: &Path, name: &str) -> Option<String> {
    let relative = Path::new("BepInEx").join(name);
    reject_relative_reparse(game_dir, &relative).ok()?;
    let path = game_dir.join(relative);
    let metadata = fs::metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_MANAGED_MARKER_BYTES {
        return None;
    }
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Scrape the builds.bepinex.dev listing HTML for the NEWEST IL2CPP win-<arch>
/// build.
pub fn parse_latest_build(html: &str, arch: &str) -> Option<(String, String)> {
    let pat = format!(
        r#"projects/bepinex_be/(\d+)/(BepInEx-Unity\.IL2CPP-win-{}[^"'<> ]+\.zip)"#,
        regex::escape(arch)
    );
    let re = Regex::new(&pat).ok()?;
    let mut best: Option<(u64, String)> = None;
    for captures in re.captures_iter(html) {
        let number: u64 = captures[1].parse().unwrap_or(0);
        let path = format!("projects/bepinex_be/{}/{}", &captures[1], &captures[2]);
        if best.as_ref().is_none_or(|(current, _)| number > *current) {
            best = Some((number, path));
        }
    }
    best.map(|(number, path)| {
        (
            format!("be.{number}"),
            format!("https://builds.bepinex.dev/{path}"),
        )
    })
}

pub fn profile_bepinex_dir(profiles_root: &Path, profile_id: &str) -> PathBuf {
    profiles_root.join(profile_id).join("BepInEx")
}

pub fn profile_plugins_dir(profiles_root: &Path, profile_id: &str) -> PathBuf {
    profile_bepinex_dir(profiles_root, profile_id).join("plugins")
}

fn checked_profile_bepinex_dir(profiles_root: &Path, profile_id: &str) -> io::Result<PathBuf> {
    crate::profile::validate_profile_id(profile_id)?;
    crate::profile::reject_reparse(profiles_root)?;
    let profile = profiles_root.join(profile_id);
    let bep = profile.join("BepInEx");
    for path in [&profile, &bep] {
        crate::profile::reject_reparse(path)?;
    }
    Ok(bep)
}

/// Create the per-profile BepInEx subdirs (profile is where mods are stored).
pub fn ensure_profile_layout(profiles_root: &Path, profile_id: &str) -> io::Result<()> {
    let bep = checked_profile_bepinex_dir(profiles_root, profile_id)?;
    for sub in ["plugins", "config"] {
        let path = bep.join(sub);
        crate::profile::reject_reparse(&path)?;
        fs::create_dir_all(&path)?;
        crate::profile::reject_reparse(&path)?;
    }
    Ok(())
}

fn cache_component(value: &str) -> io::Result<()> {
    let mut components = Path::new(value).components();
    let single =
        matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none();
    if value.is_empty()
        || value.len() > 128
        || !value.is_ascii()
        || value.ends_with('.')
        || value.ends_with(' ')
        || crate::profile::is_windows_device_name(value)
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
        || !single
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unsafe loader cache key",
        ));
    }
    Ok(())
}

pub fn loader_cache_dir(cache_root: &Path, version: &str, arch: &str) -> io::Result<PathBuf> {
    cache_component(version)?;
    if !matches!(arch, "x86" | "x64") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unsupported loader architecture",
        ));
    }
    crate::profile::reject_reparse(cache_root)?;
    let bepinex = cache_root.join("bepinex");
    let version_dir = bepinex.join(version);
    let destination = version_dir.join(arch);
    for path in [&bepinex, &version_dir, &destination] {
        crate::profile::reject_reparse(path)?;
    }
    if bepinex.is_dir() {
        for entry in fs::read_dir(&bepinex)? {
            let entry = entry?;
            let other = entry.file_name().into_string().map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidData, "non-Unicode loader cache key")
            })?;
            if other != version && other.eq_ignore_ascii_case(version) {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "loader cache key collides case-insensitively",
                ));
            }
        }
    }
    Ok(destination)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    crate::profile::reject_reparse(src)?;
    crate::profile::reject_reparse(dst)?;
    let metadata = fs::metadata(src)?;
    if !metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "source is not a directory",
        ));
    }
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        crate::profile::reject_reparse(&from)?;
        let to = dst.join(entry.file_name());
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "source tree contains a symlink",
            ));
        }
        if file_type.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else if file_type.is_file() {
            let mut input = File::open(&from)?;
            let mut output = OpenOptions::new().create_new(true).write(true).open(&to)?;
            io::copy(&mut input, &mut output)?;
            output.sync_all()?;
        } else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "source tree contains a special file",
            ));
        }
    }
    Ok(())
}

fn overlay_dir(src: &Path, dst: &Path) -> io::Result<()> {
    crate::profile::reject_reparse(src)?;
    crate::profile::reject_reparse(dst)?;
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        crate::profile::reject_reparse(&from)?;
        let to = dst.join(entry.file_name());
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "loader pack contains a symlink",
            ));
        }
        if file_type.is_dir() {
            overlay_dir(&from, &to)?;
        } else if file_type.is_file() {
            crate::profile::reject_reparse(&to)?;
            let tmp = crate::profile::unique_sibling(&to, "overlay")?;
            let mut input = File::open(&from)?;
            let mut output = OpenOptions::new().create_new(true).write(true).open(&tmp)?;
            io::copy(&mut input, &mut output)?;
            output.sync_all()?;
            drop(output);
            drop(input);
            crate::profile::atomic_replace(&tmp, &to)?;
        } else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "loader pack contains a special file",
            ));
        }
    }
    Ok(())
}

fn regular_nonempty(path: &Path) -> bool {
    crate::profile::reject_reparse(path).is_ok()
        && fs::metadata(path).is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0)
}

fn validate_pack_root(root: &Path) -> io::Result<()> {
    let mandatory = [
        PathBuf::from("winhttp.dll"),
        PathBuf::from("doorstop_config.ini"),
        PathBuf::from("dotnet").join("coreclr.dll"),
        PathBuf::from("BepInEx").join("core").join(IL2CPP_PRELOADER),
    ];
    for relative in &mandatory {
        reject_relative_reparse(root, relative)?;
        if !regular_nonempty(&root.join(relative)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "loader pack is missing mandatory file {}",
                    relative.display()
                ),
            ));
        }
    }
    Ok(())
}

fn remove_any(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if crate::profile::is_reparse(&metadata) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to remove a symlink",
        )),
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn rollback_targets(
    stage: &Path,
    destination_root: &Path,
    backup: &Path,
    installed: &[PathBuf],
    moved: &[PathBuf],
    created_dirs: &[PathBuf],
) -> io::Result<()> {
    let mut failure = None;
    for relative in installed.iter().rev() {
        let source = destination_root.join(relative);
        let destination = stage.join(relative);
        match fs::symlink_metadata(&destination) {
            Ok(_) => {
                failure = failure.or(Some(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "rollback stage target unexpectedly exists",
                )));
                continue;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                failure = failure.or(Some(error));
                continue;
            }
        }
        if let Some(parent) = destination.parent() {
            if let Err(error) = fs::create_dir_all(parent) {
                failure = failure.or(Some(error));
                continue;
            }
        }
        if let Err(error) = fs::rename(source, destination) {
            failure = failure.or(Some(error));
        }
    }
    for relative in moved.iter().rev() {
        let source = backup.join(relative);
        let destination = destination_root.join(relative);
        match fs::symlink_metadata(&destination) {
            Ok(_) => {
                failure = failure.or(Some(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "rollback destination target unexpectedly exists",
                )));
                continue;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                failure = failure.or(Some(error));
                continue;
            }
        }
        if let Some(parent) = destination.parent() {
            if let Err(error) = fs::create_dir_all(parent) {
                failure = failure.or(Some(error));
                continue;
            }
        }
        if let Err(error) = fs::rename(source, destination) {
            failure = failure.or(Some(error));
        }
    }
    for relative in created_dirs.iter().rev() {
        match fs::remove_dir(destination_root.join(relative)) {
            Ok(()) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty
                ) => {}
            Err(error) => {
                failure = failure.or(Some(error));
            }
        }
    }
    if failure.is_none() {
        if let Err(error) = remove_any(backup) {
            failure = Some(error);
        }
    }
    failure.map_or(Ok(()), Err)
}

fn commit_error(
    error: io::Error,
    stage: &Path,
    destination_root: &Path,
    backup: &Path,
    installed: &[PathBuf],
    moved: &[PathBuf],
    created_dirs: &[PathBuf],
) -> io::Error {
    match rollback_targets(
        stage,
        destination_root,
        backup,
        installed,
        moved,
        created_dirs,
    ) {
        Ok(()) => error,
        Err(rollback) => io::Error::new(
            error.kind(),
            format!("{error}; loader transaction rollback also failed: {rollback}"),
        ),
    }
}

struct CommitPolicy<'a> {
    sentinel: Option<&'a Path>,
    cleanup_backup: bool,
}

fn commit_staged_files_with_sentinel_impl<F>(
    stage: &Path,
    destination_root: &Path,
    backup: &Path,
    targets: &[PathBuf],
    required_dirs: &[PathBuf],
    policy: CommitPolicy<'_>,
    mut rename: F,
) -> io::Result<()>
where
    F: FnMut(&Path, &Path) -> io::Result<()>,
{
    let mut publication = Vec::with_capacity(targets.len());
    let mut sentinel = None;
    for relative in targets {
        reject_relative_reparse(destination_root, relative)?;
        let source = stage.join(relative);
        let install = match fs::symlink_metadata(&source) {
            Ok(metadata) if crate::profile::is_reparse(&metadata) || !metadata.is_file() => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "staged target is not a regular file",
                ));
            }
            Ok(_) => true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(error),
        };
        let destination = destination_root.join(relative);
        let replace = match fs::symlink_metadata(&destination) {
            Ok(metadata) if crate::profile::is_reparse(&metadata) || !metadata.is_file() => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "transaction target collides with a non-file",
                ));
            }
            Ok(_) => true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(error),
        };
        if policy.sentinel.is_some_and(|marker| marker == relative) {
            sentinel = Some((relative, install, replace));
        } else {
            publication.push((relative, install, replace));
        }
    }

    let mut directories = required_dirs.to_vec();
    directories.sort_by(|left, right| {
        left.components()
            .count()
            .cmp(&right.components().count())
            .then_with(|| left.cmp(right))
    });
    directories.dedup();
    for relative in &directories {
        let destination = destination_root.join(relative);
        crate::profile::reject_reparse(&destination)?;
        match fs::metadata(destination) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "transaction directory collides with a file",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    let mut created_dirs = Vec::new();
    for relative in directories {
        let destination = destination_root.join(&relative);
        if !destination.exists() {
            if let Err(error) = fs::create_dir(&destination) {
                return Err(commit_error(
                    error,
                    stage,
                    destination_root,
                    backup,
                    &[],
                    &[],
                    &created_dirs,
                ));
            }
            created_dirs.push(relative);
        }
    }

    let mut moved = Vec::new();
    let mut installed = Vec::new();
    if let Some((relative, _, true)) = sentinel {
        let destination = destination_root.join(relative);
        let saved = backup.join(relative);
        if let Some(parent) = saved.parent() {
            if let Err(error) = fs::create_dir_all(parent) {
                return Err(commit_error(
                    error,
                    stage,
                    destination_root,
                    backup,
                    &installed,
                    &moved,
                    &created_dirs,
                ));
            }
        }
        if let Err(error) = rename(&destination, &saved) {
            return Err(commit_error(
                error,
                stage,
                destination_root,
                backup,
                &installed,
                &moved,
                &created_dirs,
            ));
        }
        moved.push(relative.to_path_buf());
    }
    for (relative, install, replace) in publication {
        let destination = destination_root.join(relative);
        if replace {
            let saved = backup.join(relative);
            if let Some(parent) = saved.parent() {
                if let Err(error) = fs::create_dir_all(parent) {
                    return Err(commit_error(
                        error,
                        stage,
                        destination_root,
                        backup,
                        &installed,
                        &moved,
                        &created_dirs,
                    ));
                }
            }
            if let Err(error) = rename(&destination, &saved) {
                return Err(commit_error(
                    error,
                    stage,
                    destination_root,
                    backup,
                    &installed,
                    &moved,
                    &created_dirs,
                ));
            }
            moved.push(relative.clone());
        }

        let source = stage.join(relative);
        if install {
            if let Some(parent) = destination.parent() {
                if let Err(error) = fs::create_dir_all(parent) {
                    return Err(commit_error(
                        error,
                        stage,
                        destination_root,
                        backup,
                        &installed,
                        &moved,
                        &created_dirs,
                    ));
                }
            }
            if let Err(error) = rename(&source, &destination) {
                return Err(commit_error(
                    error,
                    stage,
                    destination_root,
                    backup,
                    &installed,
                    &moved,
                    &created_dirs,
                ));
            }
            installed.push(relative.clone());
        }
    }
    if let Some((relative, true, _)) = sentinel {
        let source = stage.join(relative);
        let destination = destination_root.join(relative);
        if let Err(error) = rename(&source, &destination) {
            return Err(commit_error(
                error,
                stage,
                destination_root,
                backup,
                &installed,
                &moved,
                &created_dirs,
            ));
        }
        installed.push(relative.to_path_buf());
    }
    if policy.cleanup_backup {
        let _ = remove_any(backup);
    }
    Ok(())
}

pub(crate) fn commit_staged_files_with_sentinel<F>(
    stage: &Path,
    destination_root: &Path,
    backup: &Path,
    targets: &[PathBuf],
    required_dirs: &[PathBuf],
    sentinel: Option<&Path>,
    rename: F,
) -> io::Result<()>
where
    F: FnMut(&Path, &Path) -> io::Result<()>,
{
    commit_staged_files_with_sentinel_impl(
        stage,
        destination_root,
        backup,
        targets,
        required_dirs,
        CommitPolicy {
            sentinel,
            cleanup_backup: true,
        },
        rename,
    )
}

fn commit_staged_files_with<F>(
    stage: &Path,
    destination_root: &Path,
    backup: &Path,
    targets: &[PathBuf],
    required_dirs: &[PathBuf],
    rename: F,
) -> io::Result<()>
where
    F: FnMut(&Path, &Path) -> io::Result<()>,
{
    commit_staged_files_with_sentinel(
        stage,
        destination_root,
        backup,
        targets,
        required_dirs,
        None,
        rename,
    )
}
fn commit_staged_files(
    stage: &Path,
    destination_root: &Path,
    backup: &Path,
    targets: &[PathBuf],
    required_dirs: &[PathBuf],
) -> io::Result<()> {
    commit_staged_files_with(
        stage,
        destination_root,
        backup,
        targets,
        required_dirs,
        |source, destination| fs::rename(source, destination),
    )
}

fn commit_staged_files_retaining_backup(
    stage: &Path,
    destination_root: &Path,
    backup: &Path,
    targets: &[PathBuf],
    required_dirs: &[PathBuf],
) -> io::Result<()> {
    commit_staged_files_with_sentinel_impl(
        stage,
        destination_root,
        backup,
        targets,
        required_dirs,
        CommitPolicy {
            sentinel: None,
            cleanup_backup: false,
        },
        |source, destination| fs::rename(source, destination),
    )
}

/// Install a validated pack as a rollback-safe replacement. The marker is the final target.
pub fn install_pack(pack_dir: &Path, game_dir: &Path, version: &str) -> io::Result<()> {
    cache_component(version)?;
    validate_pack_root(pack_dir)?;
    crate::profile::reject_reparse(game_dir)?;
    crate::profile::reject_reparse(&game_dir.join("BepInEx"))?;
    crate::profile::reject_reparse(&game_dir.join("dotnet"))?;
    let _guard = LOADER_LOCK
        .lock()
        .map_err(|_| io::Error::other("loader install lock is poisoned"))?;
    let transaction =
        crate::profile::unique_sibling(&game_dir.join(".perfectsync-loader"), "stage")?;
    let stage = transaction.join("new");
    let backup = transaction.join("old");
    fs::create_dir_all(&stage)?;
    fs::create_dir_all(&backup)?;

    let result = (|| {
        for file in BOOTSTRAP_FILES {
            let source = pack_dir.join(file);
            crate::profile::reject_reparse(&source)?;
            if source.try_exists()? {
                let mut input = File::open(&source)?;
                let mut output = OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(stage.join(file))?;
                io::copy(&mut input, &mut output)?;
                output.sync_all()?;
                drop(output);
                drop(input);
            }
        }
        let existing_dotnet = game_dir.join("dotnet");
        if existing_dotnet.is_dir() {
            copy_dir_recursive(&existing_dotnet, &stage.join("dotnet"))?;
        }
        overlay_dir(&pack_dir.join("dotnet"), &stage.join("dotnet"))?;
        copy_dir_recursive(
            &pack_dir.join("BepInEx").join("core"),
            &stage.join("BepInEx").join("core"),
        )?;
        let config = stage.join("BepInEx/config");
        let pack_config = pack_dir.join("BepInEx/config");
        if pack_config.is_dir() {
            copy_dir_recursive(&pack_config, &config)?;
        }
        let existing_config = game_dir.join("BepInEx/config");
        if existing_config.is_dir() {
            overlay_dir(&existing_config, &config)?;
        }
        write_console_off(&stage)?;
        ensure_steam_appid(&stage)?;
        fs::create_dir_all(stage.join("BepInEx"))?;
        fs::create_dir_all(stage.join("BepInEx").join("interop"))?;
        fs::create_dir_all(stage.join("BepInEx").join("cache"))?;
        let mut marker = File::create(stage.join("BepInEx").join(LOADER_MARKER))?;
        let existing_plugins = game_dir.join("BepInEx").join("plugins");
        crate::profile::reject_reparse(&existing_plugins)?;
        if !existing_plugins.exists() {
            fs::create_dir_all(stage.join("BepInEx").join("plugins"))?;
        }
        marker.write_all(version.as_bytes())?;
        marker.sync_all()?;
        drop(marker);

        let replacement_dirs = [
            PathBuf::from("dotnet"),
            PathBuf::from("BepInEx").join("core"),
            PathBuf::from("BepInEx").join("config"),
            PathBuf::from("BepInEx").join("interop"),
            PathBuf::from("BepInEx").join("cache"),
        ];
        let mut target_set = HashSet::new();
        let mut staged_files = Vec::new();
        collect_regular_files(&stage, &stage, &mut staged_files)?;
        target_set.extend(staged_files);
        for relative in &replacement_dirs {
            let current = game_dir.join(relative);
            if current.is_dir() {
                let mut existing_files = Vec::new();
                collect_regular_files(game_dir, &current, &mut existing_files)?;
                target_set.extend(existing_files);
            }
        }
        for relative in BOOTSTRAP_FILES
            .iter()
            .map(|file| PathBuf::from(*file))
            .chain([PathBuf::from("steam_appid.txt")])
        {
            if stage.join(&relative).exists() {
                target_set.insert(relative);
            }
        }
        let marker_relative = PathBuf::from("BepInEx").join(LOADER_MARKER);
        target_set.insert(marker_relative.clone());
        let mut targets: Vec<_> = target_set.into_iter().collect();
        targets.sort();
        targets.retain(|relative| relative != &marker_relative);
        targets.push(marker_relative.clone());

        let mut required_dirs = vec![PathBuf::new()];
        collect_directories(&stage, &stage, &mut required_dirs)?;
        commit_staged_files_with_sentinel(
            &stage,
            game_dir,
            &backup,
            &targets,
            &required_dirs,
            Some(&marker_relative),
            |source, destination| fs::rename(source, destination),
        )
    })();
    let backup_empty = fs::read_dir(&backup).is_ok_and(|mut entries| entries.next().is_none());
    if result.is_err() && !backup_empty && backup.try_exists().unwrap_or(true) {
        let _ = fs::remove_dir_all(&stage);
    } else {
        let _ = fs::remove_dir_all(&transaction);
    }
    result
}

fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "file has no parent"))?;
    crate::profile::reject_reparse(parent)?;
    fs::create_dir_all(parent)?;
    crate::profile::reject_reparse(path)?;
    let temporary = crate::profile::unique_sibling(path, "write")?;
    let result = (|| {
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        crate::profile::atomic_replace(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

fn configured_doorstop_ini(bytes: &[u8]) -> io::Result<Vec<u8>> {
    let source = std::str::from_utf8(bytes).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Doorstop configuration is not UTF-8",
        )
    })?;
    let (bom, body) = source
        .strip_prefix('\u{feff}')
        .map_or(("", source), |body| ("\u{feff}", body));
    let lower = body.to_ascii_lowercase();
    if !lower.contains("target_assembly") || !lower.contains("bepinex") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Doorstop configuration does not target BepInEx",
        ));
    }

    let newline = if body.contains("\r\n") { "\r\n" } else { "\n" };
    let had_trailing_newline = body.ends_with('\n') || body.ends_with('\r');
    let mut lines: Vec<String> = body.lines().map(str::to_string).collect();
    let mut environment_header = None;
    let mut in_environment = false;
    let mut variable_lines = Vec::new();

    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if let Some(section) = trimmed
            .strip_prefix('[')
            .and_then(|value| value.strip_suffix(']'))
        {
            in_environment = section.trim().eq_ignore_ascii_case("Environment");
            if in_environment && environment_header.is_none() {
                environment_header = Some(index);
            }
            continue;
        }
        if in_environment
            && !trimmed.starts_with('#')
            && !trimmed.starts_with(';')
            && trimmed
                .split_once('=')
                .is_some_and(|(key, _)| key.trim().eq_ignore_ascii_case(DOORSTOP_GC_VARIABLE))
        {
            variable_lines.push(index);
        }
    }

    if let Some(first) = variable_lines.first().copied() {
        lines[first] = format!("{DOORSTOP_GC_VARIABLE}=1");
        for duplicate in variable_lines.into_iter().skip(1).rev() {
            lines.remove(duplicate);
        }
    } else if let Some(header) = environment_header {
        lines.insert(header + 1, format!("{DOORSTOP_GC_VARIABLE}=1"));
    } else {
        if lines.last().is_some_and(|line| !line.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.push("[Environment]".to_string());
        lines.push(format!("{DOORSTOP_GC_VARIABLE}=1"));
    }

    let mut configured = String::with_capacity(source.len() + 64);
    configured.push_str(bom);
    configured.push_str(&lines.join(newline));
    if had_trailing_newline {
        configured.push_str(newline);
    }
    Ok(configured.into_bytes())
}

fn copy_new_synced(source: &Path, destination: &Path) -> io::Result<()> {
    if !regular_nonempty(source) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "Doorstop patch file is missing or empty: {}",
                source.display()
            ),
        ));
    }
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut input = File::open(source)?;
    let mut output = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(destination)?;
    io::copy(&mut input, &mut output)?;
    output.sync_all()
}

fn write_new_synced(destination: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut output = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(destination)?;
    output.write_all(bytes)?;
    output.sync_all()
}

fn validate_windows_proxy_arch(path: &Path, arch: &str) -> io::Result<()> {
    let bytes = fs::read(path)?;
    let pe_offset = bytes
        .get(0x3c..0x40)
        .and_then(|value| value.try_into().ok())
        .map(u32::from_le_bytes)
        .map(|value| value as usize)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Doorstop proxy is not a PE file",
            )
        })?;
    if bytes.get(pe_offset..pe_offset + 4) != Some(b"PE\0\0") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Doorstop proxy is not a PE file",
        ));
    }
    let machine = bytes
        .get(pe_offset + 4..pe_offset + 6)
        .and_then(|value| value.try_into().ok())
        .map(u16::from_le_bytes)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Doorstop proxy has no COFF header",
            )
        })?;
    let expected = match arch {
        "x86" => 0x014c,
        "x64" => 0x8664,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unsupported Doorstop architecture",
            ));
        }
    };
    if machine != expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Doorstop proxy architecture does not match {arch} Among Us"),
        ));
    }
    Ok(())
}

/// Force the BepInEx console window off (keep the on-disk log).
pub fn write_console_off(game_dir: &Path) -> io::Result<()> {
    let relative = Path::new("BepInEx/config/BepInEx.cfg");
    reject_relative_reparse(game_dir, relative)?;
    let path = game_dir.join(relative);
    let existing = match fs::metadata(&path) {
        Ok(metadata) if metadata.is_file() && metadata.len() <= MAX_DOORSTOP_CONFIG_BYTES => {
            fs::read(&path)?
        }
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid BepInEx configuration",
            ))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error),
    };
    let settings = [
        ("Logging.Console", "Enabled", "false"),
        ("Logging.Disk", "Enabled", "true"),
        ("Logging.Disk", "WriteUnityLog", "false"),
    ];
    if let Some(configured) = configured_bepinex_settings(&existing, &settings)? {
        atomic_write(&path, &configured)?;
    }
    Ok(())
}

fn configured_bepinex_settings(
    bytes: &[u8],
    settings: &[(&str, &str, &str)],
) -> io::Result<Option<Vec<u8>>> {
    let source = std::str::from_utf8(bytes).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "BepInEx configuration is not UTF-8",
        )
    })?;
    let (bom, body) = source
        .strip_prefix('\u{feff}')
        .map_or(("", source), |body| ("\u{feff}", body));
    let newline = if body.contains("\r\n") { "\r\n" } else { "\n" };
    let had_trailing_newline = body.ends_with('\n') || body.ends_with('\r');
    let mut lines: Vec<String> = body.lines().map(str::to_string).collect();
    let mut changed = false;
    for &(section, key, desired) in settings {
        let mut header = None;
        let mut in_section = false;
        let mut found = false;
        for (index, line) in lines.iter_mut().enumerate() {
            let trimmed = line.trim();
            if let Some(name) = trimmed
                .strip_prefix('[')
                .and_then(|value| value.strip_suffix(']'))
            {
                in_section = name.trim() == section;
                if in_section {
                    header = Some(index);
                }
                continue;
            }
            if !in_section {
                continue;
            }
            if let Some((name, value)) = trimmed.split_once('=') {
                if name.trim() == key {
                    found = true;
                    if !value.trim().eq_ignore_ascii_case(desired) {
                        *line = format!("{key} = {desired}");
                        changed = true;
                    }
                }
            }
        }
        if !found {
            let setting = format!("{key} = {desired}");
            if let Some(header) = header {
                lines.insert(header + 1, setting);
            } else {
                if lines.last().is_some_and(|line| !line.is_empty()) {
                    lines.push(String::new());
                }
                lines.push(format!("[{section}]"));
                lines.push(String::new());
                lines.push(setting);
            }
            changed = true;
        }
    }
    if !changed {
        return Ok(None);
    }

    let mut configured = String::with_capacity(source.len() + 32);
    configured.push_str(bom);
    configured.push_str(&lines.join(newline));
    if had_trailing_newline {
        configured.push_str(newline);
    }
    Ok(Some(configured.into_bytes()))
}

pub fn disable_splash_screen(game_dir: &Path) -> io::Result<()> {
    crate::profile::reject_reparse(game_dir)?;
    let cfg_dir = game_dir.join("BepInEx").join("config");
    let path = cfg_dir.join(SPLASH_SCREEN_CONFIG);
    crate::profile::reject_reparse(&game_dir.join("BepInEx"))?;
    crate::profile::reject_reparse(&cfg_dir)?;
    crate::profile::reject_reparse(&path)?;
    let existing = match fs::read(&path) {
        Ok(existing) => existing,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if !game_dir.join(SPLASH_SCREEN_ORIGINAL).is_file()
                && !game_dir.join(SPLASH_SCREEN_RUNTIME_NAME).is_file()
            {
                return Ok(());
            }
            fs::create_dir_all(&cfg_dir)?;
            atomic_write(&path, b"[General]\n\nEnabled = false\n")?;
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    if let Some(configured) =
        configured_bepinex_settings(&existing, &[("General", "Enabled", "false")])?
    {
        atomic_write(&path, &configured)?;
    }
    Ok(())
}

/// Write `steam_appid.txt` next to the exe so a direct launch passes Steam auth.
pub fn ensure_steam_appid(game_dir: &Path) -> io::Result<()> {
    crate::profile::reject_reparse(game_dir)?;
    atomic_write(&game_dir.join("steam_appid.txt"), STEAM_APP_ID.as_bytes())
}

pub(crate) fn normalized_zip_path(name: &str) -> io::Result<(PathBuf, bool)> {
    if name.len() > MAX_ZIP_PATH_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "ZIP entry path is too long",
        ));
    }
    let normalized = name.replace('\\', "/");
    let is_dir = normalized.ends_with('/');
    let body = normalized.strip_suffix('/').unwrap_or(&normalized);
    if body.split('/').any(|part| {
        part.is_empty()
            || part.ends_with(['.', ' '])
            || crate::profile::is_windows_device_name(part)
            || part
                .chars()
                .any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    }) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsafe ZIP entry path",
        ));
    }
    Ok((PathBuf::from(body), is_dir))
}

fn corsac_bundle(name: &str) -> bool {
    name.strip_prefix("CorsacCosmetics/Bundles/")
        .and_then(|file| {
            file.strip_prefix("Bundles/")
                .unwrap_or(file)
                .strip_prefix("TownOfUs.")
        })
        .and_then(|stem| stem.strip_suffix(".ccb"))
        .is_some_and(|stem| {
            !stem.is_empty() && stem.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
}

fn tou_release_file(relative: &str) -> bool {
    match relative.rsplit_once('/') {
        None => {
            BOOTSTRAP_FILES.contains(&relative)
                || matches!(relative, "steam_appid.txt" | "changelog.txt")
        }
        Some(("dotnet", file)) => {
            file == ".version" || file.ends_with(".dll") || file.ends_with(".json")
        }
        Some(("CorsacCosmetics/Bundles", _)) => corsac_bundle(relative),
        Some(("BepInEx", "splash.cfg")) => true,
        Some(("BepInEx/core", file)) => {
            file.ends_with(".dll") || file.ends_with(".xml") || file.ends_with(".dll.config")
        }
        Some(("BepInEx/config", file)) => file.ends_with(".cfg"),
        Some(("BepInEx/plugins", _)) => crate::profile::TOU_REQUIRED_FILES
            .iter()
            .chain(crate::tou_cosmetics::MODERN_PACKAGE_FILES)
            .any(|name| relative.strip_prefix("BepInEx/") == Some(*name)),
        Some(("BepInEx/assets" | "BepInEx/patchers/ThetaHalo.SplashScreen/assets", file)) => {
            matches!(file, "SplashBanner.png" | "SplashIcon.png")
        }
        _ => matches!(
            relative,
            TOU_GC_FIX
                | THETA_SPLASH_PATCHER
                | "BepInEx/patchers/ThetaHalo.SplashScreen/ThetaHalo.BepInExSplash.exe"
                | "BepInEx/patchers/ThetaHalo.SplashScreen/raylib.dll"
                | "BepInEx/patchers/ThetaHalo.SplashScreen/splash.cfg"
                | THETA_SPLASH_LOG
        ),
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ZipLayout {
    Standard,
    TouRelease,
}

impl ZipLayout {
    pub(crate) fn town_of_us(archive: &zip::ZipArchive<io::Cursor<&[u8]>>) -> io::Result<Self> {
        if archive.len() > MAX_ZIP_ENTRIES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "ZIP has too many entries",
            ));
        }
        if !archive
            .file_names()
            .any(|name| name.starts_with(TOU_RELEASE_ROOT))
        {
            return Ok(Self::Standard);
        }
        let mut preloader = false;
        let mut gc_fix = false;
        let mut cosmetics = false;
        for name in archive.file_names() {
            let relative = name.strip_prefix(TOU_RELEASE_ROOT).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "mixed Town of Us ZIP roots")
            })?;
            preloader |= relative == "BepInEx/core/BepInEx.Unity.IL2CPP.dll";
            gc_fix |= relative == TOU_GC_FIX;
            cosmetics |= corsac_bundle(relative);
        }
        if !preloader || !gc_fix || !cosmetics {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Town of Us x64 ZIP is missing its preloader, GC fix, or Corsac bundles",
            ));
        }
        Ok(Self::TouRelease)
    }

    pub(crate) fn entry_path(
        self,
        file: &zip::read::ZipFile<'_>,
    ) -> io::Result<Option<(PathBuf, bool)>> {
        if file
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "ZIP contains a symbolic link",
            ));
        }
        let name = file.name();
        if matches!(self, Self::Standard) {
            return normalized_zip_path(name).map(Some);
        }
        let relative = name.strip_prefix(TOU_RELEASE_ROOT).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "mixed Town of Us ZIP roots")
        })?;
        if name.len() > MAX_ZIP_PATH_BYTES || relative.contains('\\') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unsafe Town of Us ZIP path",
            ));
        }
        let kind = if file.is_dir() { 0o040000 } else { 0o100000 };
        if file.unix_mode().is_some_and(|mode| mode & 0o170000 != kind)
            || (file.is_dir() && file.size() != 0)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid Town of Us ZIP entry type",
            ));
        }
        if matches!(relative, "" | "CorsacCosmetics/Nameplates/") {
            return Ok(None);
        }
        let (path, is_dir) = normalized_zip_path(relative)?;
        if is_dir {
            if !matches!(
                relative,
                "BepInEx/"
                    | "BepInEx/core/"
                    | "BepInEx/plugins/"
                    | "BepInEx/config/"
                    | "BepInEx/assets/"
                    | "BepInEx/patchers/"
                    | "BepInEx/patchers/ThetaHalo.SplashScreen/"
                    | "BepInEx/patchers/ThetaHalo.SplashScreen/assets/"
                    | "dotnet/"
                    | "CorsacCosmetics/"
                    | "CorsacCosmetics/Bundles/"
                    | "CorsacCosmetics/Hats/"
                    | "CorsacCosmetics/Visors/"
                    | "CorsacCosmetics/NamePlates/"
            ) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unexpected Town of Us ZIP directory",
                ));
            }
        } else if !tou_release_file(relative)
            || (file.size() == 0 && relative != THETA_SPLASH_LOG)
            || !valid_tou_package_relative(&path)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unexpected or empty Town of Us x64 package file: {relative}"),
            ));
        }
        Ok(Some((path, is_dir)))
    }
}

fn extract_zip_to_empty(bytes: &[u8], dest: &Path) -> io::Result<()> {
    let archive = zip::ZipArchive::new(io::Cursor::new(bytes))
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    extract_archive_to_empty(archive, dest, ZipLayout::Standard)
}

fn extract_archive_to_empty(
    mut archive: zip::ZipArchive<io::Cursor<&[u8]>>,
    dest: &Path,
    layout: ZipLayout,
) -> io::Result<()> {
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "ZIP has too many entries",
        ));
    }
    let mut expanded = 0_u64;
    let mut paths = HashSet::new();
    let mut directories = HashMap::<String, PathBuf>::new();
    for index in 0..archive.len() {
        let file = archive
            .by_index(index)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        let Some((relative, is_dir)) = layout.entry_path(&file)? else {
            continue;
        };
        for parent in relative.ancestors().skip(usize::from(!is_dir)) {
            let key = plugin_path_key(&parent.to_string_lossy());
            if let Some(prior) = directories.get(&key) {
                if prior.as_path() != parent {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "ZIP directories collide case-insensitively",
                    ));
                }
                break;
            }
            if paths.contains(&key) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "ZIP file collides with a directory",
                ));
            }
            if directories.len() >= MAX_ZIP_ENTRIES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "ZIP has too many directories",
                ));
            }
            directories.insert(key, parent.to_path_buf());
        }
        let key = relative
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        if (!is_dir && directories.contains_key(&key)) || !paths.insert(key) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "ZIP contains duplicate or case-colliding paths",
            ));
        }
        if is_dir || file.is_dir() {
            continue;
        }
        if file.size() > MAX_ZIP_ENTRY_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "ZIP entry is too large",
            ));
        }
        expanded = expanded
            .checked_add(file.size())
            .filter(|size| *size <= MAX_ZIP_EXPANDED_BYTES)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "ZIP expanded size is too large")
            })?;
    }
    fs::create_dir_all(dest)?;
    for index in 0..archive.len() {
        let mut file = archive
            .by_index(index)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        let Some((relative, is_dir)) = layout.entry_path(&file)? else {
            continue;
        };
        if matches!(layout, ZipLayout::TouRelease)
            && (relative == Path::new(THETA_SPLASH_LOG) || relative == Path::new("changelog.txt"))
        {
            continue;
        }
        let output_path = dest.join(relative);
        if is_dir || file.is_dir() {
            fs::create_dir_all(output_path)?;
            continue;
        }
        if let Some(parent) = output_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let expected = file.size();
        let mut output = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&output_path)?;
        let written = io::copy(&mut file.by_ref().take(expected + 1), &mut output)?;
        if written != expected {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "ZIP entry size mismatch",
            ));
        }
        output.sync_all()?;
    }
    Ok(())
}

fn collect_regular_files(root: &Path, current: &Path, output: &mut Vec<PathBuf>) -> io::Result<()> {
    crate::profile::reject_reparse(current)?;
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        let path = entry.path();
        crate::profile::reject_reparse(&path)?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "staged tree contains a symlink",
            ));
        }
        if file_type.is_dir() {
            collect_regular_files(root, &path, output)?;
        } else if file_type.is_file() {
            output.push(
                path.strip_prefix(root)
                    .map_err(io::Error::other)?
                    .to_path_buf(),
            );
        } else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "staged tree contains a special file",
            ));
        }
    }
    Ok(())
}

fn collect_directories(root: &Path, current: &Path, output: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "staged tree contains a symlink",
            ));
        }
        if file_type.is_dir() {
            output.push(
                path.strip_prefix(root)
                    .map_err(io::Error::other)?
                    .to_path_buf(),
            );
            collect_directories(root, &path, output)?;
        } else if !file_type.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "staged tree contains a special file",
            ));
        }
    }
    Ok(())
}

fn reject_relative_reparse(base: &Path, relative: &Path) -> io::Result<()> {
    let mut current = base.to_path_buf();
    crate::profile::reject_reparse(&current)?;
    for component in relative.components() {
        let Component::Normal(component) = component else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unsafe relative path",
            ));
        };
        current.push(component);
        crate::profile::reject_reparse(&current)?;
    }
    Ok(())
}

/// Extract a bounded archive, fully validating it before publishing any entry.
pub fn extract_all(bytes: &[u8], dest: &Path) -> io::Result<()> {
    crate::profile::reject_reparse(dest)?;
    if let Some(parent) = dest.parent() {
        crate::profile::reject_reparse(parent)?;
    }
    let stage = crate::profile::unique_sibling(dest, "extract")?;
    let backup = crate::profile::unique_sibling(dest, "extract-backup")?;
    let result = (|| {
        extract_zip_to_empty(bytes, &stage)?;
        let mut files = Vec::new();
        collect_regular_files(&stage, &stage, &mut files)?;
        let mut directories = vec![PathBuf::new()];
        collect_directories(&stage, &stage, &mut directories)?;
        commit_staged_files(&stage, dest, &backup, &files, &directories)
    })();
    let _ = fs::remove_dir_all(&stage);
    if result.is_ok() || !backup.exists() {
        let _ = fs::remove_dir_all(&backup);
    }
    result
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManagedTouPackage {
    key: String,
    files: Vec<String>,
    #[serde(default)]
    plugin_sha256: Option<HashMap<String, String>>,
}

fn tou_plugin_path(name: &str) -> Option<String> {
    let key = plugin_path_key(name);
    key.strip_prefix("bepinex/plugins/")
        .filter(|path| path.ends_with(".dll"))
        .map(str::to_owned)
}

fn tou_payload_digest_key(name: &str) -> Option<String> {
    if corsac_bundle(name)
        || matches!(
            name,
            THETA_SPLASH_PATCHER
                | TOU_GC_FIX
                | "BepInEx/patchers/ThetaHalo.SplashScreen/ThetaHalo.BepInExSplash.exe"
                | "BepInEx/patchers/ThetaHalo.SplashScreen/raylib.dll"
        )
    {
        return Some(name.to_ascii_lowercase());
    }
    tou_plugin_path(name)
}

fn tou_plugin_matches(
    game_dir: &Path,
    managed: &ManagedTouPackage,
    name: &str,
) -> io::Result<bool> {
    let Some(hashes) = &managed.plugin_sha256 else {
        return Ok(!corsac_bundle(name));
    };
    let Some(plugin) = tou_payload_digest_key(name) else {
        return Ok(true);
    };
    let expected = hashes.get(&plugin).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Town of Us package is missing a plugin digest",
        )
    })?;
    reject_relative_reparse(game_dir, Path::new(name))?;
    Ok(regular_file_digest(&game_dir.join(name))?
        .is_some_and(|digest| digest_hex(digest) == *expected))
}

fn valid_tou_package_relative(relative: &Path) -> bool {
    let components: Vec<_> = relative.components().collect();
    if components.is_empty()
        || components
            .iter()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return false;
    }
    let names: Vec<_> = components
        .iter()
        .map(|component| component.as_os_str().to_str())
        .collect();
    if names.iter().any(|name| {
        name.is_none_or(|name| {
            name.is_empty() || !name.is_ascii() || name.to_ascii_lowercase().contains("perfectsync")
        })
    }) {
        return false;
    }
    let first = names[0].unwrap_or_default();
    if first == "CorsacCosmetics" {
        return corsac_bundle(&relative.to_string_lossy().replace('\\', "/"));
    }
    if first.eq_ignore_ascii_case("BepInEx") || first.eq_ignore_ascii_case("dotnet") {
        return components.len() >= 2;
    }
    components.len() == 1
        && (BOOTSTRAP_FILES
            .iter()
            .any(|allowed| first.eq_ignore_ascii_case(allowed))
            || first.eq_ignore_ascii_case("changelog.txt")
            || first.eq_ignore_ascii_case("steam_appid.txt"))
}

fn read_managed_tou_package(game_dir: &Path) -> io::Result<Option<ManagedTouPackage>> {
    let relative = Path::new("BepInEx").join(MANAGED_TOU_PACKAGE_MARKER);
    reject_relative_reparse(game_dir, &relative)?;
    let marker = game_dir.join(relative);
    let metadata = match fs::symlink_metadata(&marker) {
        Ok(metadata) if crate::profile::is_reparse(&metadata) || !metadata.is_file() => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "managed Town of Us package marker is not a regular file",
            ));
        }
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if metadata.len() == 0 || metadata.len() > MAX_MANAGED_MARKER_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "managed Town of Us package marker has an invalid size",
        ));
    }
    let managed: ManagedTouPackage = serde_json::from_slice(&fs::read(marker)?)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if managed.key.is_empty()
        || managed.key.len() > 128
        || !managed.key.bytes().all(|byte| byte.is_ascii_hexdigit())
        || managed.files.is_empty()
        || managed.files.len() > MAX_ZIP_ENTRIES
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "managed Town of Us package marker is invalid",
        ));
    }
    let mut seen = HashSet::with_capacity(managed.files.len());
    for name in &managed.files {
        let relative = PathBuf::from(name);
        if name.contains('\\')
            || normalized_zip_path(name)?.1
            || !valid_tou_package_relative(&relative)
            || !seen.insert(name.to_ascii_lowercase())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "managed Town of Us package marker contains an invalid path",
            ));
        }
    }
    Ok(Some(managed))
}

pub fn managed_tou_package_key(game_dir: &Path) -> io::Result<Option<String>> {
    read_managed_tou_package(game_dir).map(|managed| managed.map(|record| record.key))
}

/// Whether the complete release-matched Town of Us package is already present.
pub fn tou_package_is_current(game_dir: &Path, key: &str) -> io::Result<bool> {
    let Some(managed) = read_managed_tou_package(game_dir)? else {
        return Ok(false);
    };
    if managed.key != key {
        return Ok(false);
    }
    for name in &managed.files {
        let original = game_dir.join(name);
        reject_relative_reparse(game_dir, Path::new(name))?;
        if !tou_plugin_matches(game_dir, &managed, name)? {
            return Ok(false);
        }
        let metadata = match fs::metadata(&original) {
            Ok(metadata) => Some(metadata),
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    && name.eq_ignore_ascii_case(SPLASH_SCREEN_ORIGINAL) =>
            {
                let runtime = game_dir.join(SPLASH_SCREEN_RUNTIME_NAME);
                crate::profile::reject_reparse(&runtime)?;
                match fs::metadata(runtime) {
                    Ok(metadata) => Some(metadata),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                    Err(error) => return Err(error),
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        if !metadata.is_some_and(|metadata| metadata.is_file() && metadata.len() > 0) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn publish_tou_package(game_dir: &Path, stage: &Path, installing: bool) -> io::Result<()> {
    let marker = Path::new("BepInEx").join(MANAGED_TOU_PACKAGE_MARKER);
    let mut targets = HashSet::new();
    if let Some(managed) = read_managed_tou_package(game_dir)? {
        for name in &managed.files {
            let relative = Path::new(name);
            reject_relative_reparse(game_dir, relative)?;
            if game_dir.join(relative).try_exists()?
                && !tou_plugin_matches(game_dir, &managed, name)?
            {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("Town of Us plugin changed outside Perfect Sync: {name}"),
                ));
            }
            targets.insert(relative.to_path_buf());
        }
        targets.insert(Path::new("BepInEx").join(LOADER_MARKER));
    } else if !installing {
        return Ok(());
    }
    targets.insert(Path::new("BepInEx").join(DOORSTOP_PATCH_MARKER));
    targets.insert(marker.clone());
    let mut directories = Vec::new();
    if installing {
        let mut staged = Vec::new();
        collect_regular_files(stage, stage, &mut staged)?;
        for relative in staged {
            reject_relative_reparse(game_dir, &relative)?;
            if !targets.contains(&relative)
                && game_dir.join(&relative).try_exists()?
                && relative != Path::new("steam_appid.txt")
            {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!(
                        "Town of Us would overwrite an unowned file: {}",
                        relative.display()
                    ),
                ));
            }
            targets.insert(relative);
        }
        directories.push(PathBuf::new());
        collect_directories(stage, stage, &mut directories)?;
    }
    let backup = crate::profile::unique_sibling(game_dir, "tou-old")?;
    let mut targets: Vec<_> = targets.into_iter().collect();
    targets.sort();
    commit_staged_files_with_sentinel(
        stage,
        game_dir,
        &backup,
        &targets,
        &directories,
        Some(&marker),
        |source, destination| fs::rename(source, destination),
    )
}

pub fn remove_tou_package(game_dir: &Path) -> io::Result<()> {
    let _guard = LOADER_LOCK
        .lock()
        .map_err(|_| io::Error::other("loader install lock is poisoned"))?;
    let stage = crate::profile::unique_sibling(game_dir, "tou-remove")?;
    publish_tou_package(game_dir, &stage, false)
}

pub fn install_tou_package(
    bytes: &[u8],
    game_dir: &Path,
    key: &str,
    loader_version: &str,
    runtime: Runtime,
) -> io::Result<()> {
    if key.is_empty() || key.len() > 128 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid Town of Us package key",
        ));
    }
    cache_component(loader_version)?;
    crate::profile::reject_reparse(game_dir)?;
    let _guard = LOADER_LOCK
        .lock()
        .map_err(|_| io::Error::other("loader install lock is poisoned"))?;
    let extraction = crate::profile::unique_sibling(game_dir, "tou-package")?;
    let result = (|| {
        let archive = zip::ZipArchive::new(io::Cursor::new(bytes))
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let layout = ZipLayout::town_of_us(&archive)?;
        extract_archive_to_empty(archive, &extraction, layout)?;
        let package_root = locate_pack_root(&extraction).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Town of Us ZIP has no unique complete BepInEx package root",
            )
        })?;
        validate_pack_root(&package_root)?;
        crate::tou_cosmetics::validate_package_files(|name| {
            regular_nonempty(&package_root.join("BepInEx").join(name))
        })?;
        if runtime == Runtime::Crossover {
            let patcher = package_root.join(THETA_SPLASH_PATCHER);
            if patcher.try_exists()? {
                fs::remove_file(patcher)?;
            }
        }

        let mut files = Vec::new();
        collect_regular_files(&package_root, &package_root, &mut files)?;
        if files.is_empty() || files.len() > MAX_ZIP_ENTRIES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Town of Us ZIP has an invalid file count",
            ));
        }
        let mut names = Vec::with_capacity(files.len());
        let mut seen = HashSet::with_capacity(files.len());
        let mut plugin_sha256 = HashMap::new();
        for relative in &files {
            if !valid_tou_package_relative(relative) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "Town of Us ZIP contains an unsupported game-root path {}",
                        relative.display()
                    ),
                ));
            }
            let name = relative.to_string_lossy().replace('\\', "/");
            if !seen.insert(name.to_ascii_lowercase()) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Town of Us ZIP contains case-colliding game-root paths",
                ));
            }
            if let Some(plugin) = tou_payload_digest_key(&name) {
                let digest =
                    regular_file_digest(&package_root.join(relative))?.ok_or_else(|| {
                        io::Error::new(io::ErrorKind::NotFound, "Town of Us plugin disappeared")
                    })?;
                plugin_sha256.insert(plugin, digest_hex(digest));
            }
            names.push(name);
        }

        names.sort_by_key(|name| name.to_ascii_lowercase());
        let marker_bytes = serde_json::to_vec(&ManagedTouPackage {
            key: key.to_string(),
            files: names,
            plugin_sha256: Some(plugin_sha256),
        })
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        if marker_bytes.len() as u64 > MAX_MANAGED_MARKER_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "managed Town of Us package marker would be too large",
            ));
        }
        let bepinex = package_root.join("BepInEx");
        for folder in ["cache", "interop", "config"] {
            fs::create_dir_all(bepinex.join(folder))?;
        }
        if !bepinex.join("config/BepInEx.cfg").try_exists()?
            && !game_dir.join("BepInEx/config/BepInEx.cfg").try_exists()?
        {
            write_console_off(&package_root)?;
        }
        if !package_root.join("steam_appid.txt").try_exists()? {
            ensure_steam_appid(&package_root)?;
        }
        write_new_synced(&bepinex.join(LOADER_MARKER), loader_version.as_bytes())?;
        write_new_synced(&bepinex.join(MANAGED_TOU_PACKAGE_MARKER), &marker_bytes)?;
        publish_tou_package(game_dir, &package_root, true)
    })();
    let _ = fs::remove_dir_all(&extraction);
    result
}

/// Apply the patched Windows UnityDoorstop proxy without replacing BepInEx's
/// target assembly configuration. The patch is transactionally installed after
/// BepInEx, and its marker is committed last.
pub fn install_windows_doorstop_patch(
    bytes: &[u8],
    game_dir: &Path,
    version: &str,
    arch: &str,
) -> io::Result<()> {
    let marker_record = doorstop_patch_record(version, arch)?;
    crate::profile::reject_reparse(game_dir)?;
    crate::profile::reject_reparse(&game_dir.join("BepInEx"))?;
    if !has_loader(game_dir) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "BepInEx must be installed by Perfect Sync before applying the Doorstop patch",
        ));
    }

    let _guard = LOADER_LOCK
        .lock()
        .map_err(|_| io::Error::other("loader install lock is poisoned"))?;
    let transaction = game_dir.join(DOORSTOP_PATCH_TRANSACTION);
    fs::create_dir(&transaction)?;
    let archive = transaction.join("archive");
    let stage = transaction.join("new");
    let backup = transaction.join("old");
    fs::create_dir_all(&stage)?;
    fs::create_dir_all(&backup)?;

    let result = (|| {
        extract_zip_to_empty(bytes, &archive)?;
        let payload = archive.join(arch);
        crate::profile::reject_reparse(&payload)?;
        if !payload.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Doorstop archive does not contain its {arch} payload"),
            ));
        }

        let proxy = payload.join("winhttp.dll");
        let released_version = payload.join(".doorstop_version");
        let released_config = payload.join("doorstop_config.ini");
        for required in [&proxy, &released_version, &released_config] {
            if !regular_nonempty(required) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "Doorstop archive is missing mandatory file {}",
                        required
                            .strip_prefix(&archive)
                            .unwrap_or(required)
                            .display()
                    ),
                ));
            }
        }
        validate_windows_proxy_arch(&proxy, arch)?;
        if fs::read_to_string(&released_version)
            .ok()
            .is_none_or(|value| value.trim() != version)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Doorstop archive version does not match the pinned release",
            ));
        }
        let released_config_bytes = fs::read(&released_config)?;
        if !std::str::from_utf8(&released_config_bytes)
            .ok()
            .is_some_and(|value| value.to_ascii_lowercase().contains("[environment]"))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Doorstop archive does not support process environment configuration",
            ));
        }

        let installed_config = game_dir.join("doorstop_config.ini");
        crate::profile::reject_reparse(&installed_config)?;
        let config_metadata = fs::metadata(&installed_config)?;
        if !config_metadata.is_file()
            || config_metadata.len() == 0
            || config_metadata.len() > MAX_DOORSTOP_CONFIG_BYTES
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "installed BepInEx Doorstop configuration is invalid",
            ));
        }
        let configured = configured_doorstop_ini(&fs::read(&installed_config)?)?;

        copy_new_synced(&proxy, &stage.join("winhttp.dll"))?;
        copy_new_synced(&released_version, &stage.join(".doorstop_version"))?;
        write_new_synced(&stage.join("doorstop_config.ini"), &configured)?;
        let marker_relative = PathBuf::from("BepInEx").join(DOORSTOP_PATCH_MARKER);
        write_new_synced(&stage.join(&marker_relative), marker_record.as_bytes())?;

        let targets = [
            PathBuf::from("winhttp.dll"),
            PathBuf::from(".doorstop_version"),
            PathBuf::from("doorstop_config.ini"),
            marker_relative.clone(),
        ];
        let required_dirs = [PathBuf::new(), PathBuf::from("BepInEx")];
        commit_staged_files_with_sentinel(
            &stage,
            game_dir,
            &backup,
            &targets,
            &required_dirs,
            Some(&marker_relative),
            |source, destination| fs::rename(source, destination),
        )
    })();
    remove_any(&archive).ok();
    let backup_empty = fs::read_dir(&backup)
        .ok()
        .is_some_and(|mut entries| entries.next().is_none());
    if result.is_ok() || matches!(backup.try_exists(), Ok(false)) || backup_empty {
        remove_any(&transaction).ok();
    }
    result
}

/// Find the unique complete pack root (the cache itself or exactly one child).
pub fn locate_pack_root(dir: &Path) -> Option<PathBuf> {
    crate::profile::reject_reparse(dir).ok()?;
    let mut candidates = Vec::new();
    if dir.join("winhttp.dll").exists() {
        candidates.push(dir.to_path_buf());
    }
    for entry in fs::read_dir(dir).ok()? {
        let entry = entry.ok()?;
        if entry.file_type().ok()?.is_symlink() {
            return None;
        }
        let path = entry.path();
        crate::profile::reject_reparse(&path).ok()?;
        if path.is_dir() && path.join("winhttp.dll").exists() {
            candidates.push(path);
        }
    }
    if candidates.len() != 1 || validate_pack_root(&candidates[0]).is_err() {
        return None;
    }
    candidates.pop()
}

fn publish_pack_cache_with<F>(bytes: &[u8], cache_dir: &Path, mut rename: F) -> io::Result<PathBuf>
where
    F: FnMut(&Path, &Path) -> io::Result<()>,
{
    let _guard = PACK_CACHE_LOCK
        .lock()
        .map_err(|_| io::Error::other("pack cache lock is poisoned"))?;
    let parent = cache_dir
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "loader cache has no parent"))?;
    crate::profile::reject_reparse(parent)?;
    crate::profile::reject_reparse(cache_dir)?;
    let stage = crate::profile::unique_sibling(cache_dir, "cache-stage")?;
    let backup = crate::profile::unique_sibling(cache_dir, "cache-old")?;
    let result = (|| {
        extract_zip_to_empty(bytes, &stage)?;
        let staged_root = locate_pack_root(&stage).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "archive does not contain exactly one complete loader pack",
            )
        })?;
        let relative_root = staged_root
            .strip_prefix(&stage)
            .map_err(io::Error::other)?
            .to_path_buf();

        let had_live = match fs::symlink_metadata(cache_dir) {
            Ok(metadata) if metadata.is_dir() && !crate::profile::is_reparse(&metadata) => true,
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "loader cache target is not a regular directory",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(error),
        };
        if had_live {
            rename(cache_dir, &backup)?;
        }
        if let Err(error) = rename(&stage, cache_dir) {
            if had_live {
                if let Err(rollback) = rename(&backup, cache_dir) {
                    return Err(io::Error::new(
                        error.kind(),
                        format!(
                            "{error}; loader cache publication rollback also failed: {rollback}"
                        ),
                    ));
                }
            }
            return Err(error);
        }
        if had_live {
            let _ = remove_any(&backup);
        }
        Ok(cache_dir.join(relative_root))
    })();
    let _ = remove_any(&stage);
    result
}

/// Publish a complete loader cache using a serialized whole-directory swap.
pub fn publish_pack_cache(bytes: &[u8], cache_dir: &Path) -> io::Result<PathBuf> {
    publish_pack_cache_with(bytes, cache_dir, |source, destination| {
        fs::rename(source, destination)
    })
}

/// Extract a downloaded pack into a validated cache and install it.
pub fn install_pack_from_zip(
    bytes: &[u8],
    game_dir: &Path,
    cache_dir: &Path,
    version: &str,
) -> io::Result<()> {
    let root = publish_pack_cache(bytes, cache_dir)?;
    install_pack(&root, game_dir, version)
}

/// True if the loader is installed in the game dir (proxy + preloader present).
pub fn is_installed(game_dir: &Path) -> bool {
    regular_nonempty(&game_dir.join("winhttp.dll"))
        && regular_nonempty(&game_dir.join("BepInEx").join("core").join(IL2CPP_PRELOADER))
}

#[derive(Debug, Serialize, Deserialize)]
struct ManagedPlugins {
    names: Vec<String>,
    #[serde(default)]
    sha256: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UnmanagedPlugin {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub importable: bool,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UnmanagedPluginSelection {
    pub path: String,
    pub sha256: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct QuarantinedPlugin {
    original_path: String,
    size: u64,
    sha256: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PluginQuarantineManifest {
    created_at: u128,
    files: Vec<QuarantinedPlugin>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PluginSyncJournal {
    targets: Vec<PluginSyncTarget>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PluginSyncTarget {
    name: String,
    old_sha256: Option<[u8; 32]>,
    new_sha256: Option<[u8; 32]>,
}

fn plugin_sync_transaction(destination: &Path) -> io::Result<PathBuf> {
    let parent = destination.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "plugin destination has no parent directory",
        )
    })?;
    Ok(parent.join(PLUGIN_SYNC_TRANSACTION))
}

pub(crate) fn regular_file_digest(path: &Path) -> io::Result<Option<[u8; 32]>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) if crate::profile::is_reparse(&metadata) || !metadata.is_file() => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "transaction target is not a regular file: {}",
                    path.display()
                ),
            ));
        }
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "transaction target changed while it was opened",
        ));
    }
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    let mut read_bytes = 0_u64;
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
        read_bytes = read_bytes
            .checked_add(count as u64)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "file size overflow"))?;
    }
    if read_bytes != metadata.len() || file.metadata()?.len() != metadata.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "transaction target changed while it was hashed",
        ));
    }
    Ok(Some(digest.finalize().into()))
}

fn valid_sync_artifact_name(name: &str) -> bool {
    name == MANAGED_PLUGINS_MARKER || crate::profile::validate_dll_name(name).is_ok()
}

fn validate_sync_artifact_dir(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if crate::profile::is_reparse(&metadata) || !metadata.is_dir() => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "plugin sync artifact directory is not a regular directory",
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    }
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let name = entry.file_name().into_string().map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "plugin sync artifact has a non-Unicode name",
            )
        })?;
        let file_type = entry.file_type()?;
        if !valid_sync_artifact_name(&name) || file_type.is_symlink() || !file_type.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "plugin sync artifact contains an ambiguous entry",
            ));
        }
    }
    Ok(())
}

fn validate_sync_transaction_tree(transaction: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(transaction)?;
    if crate::profile::is_reparse(&metadata) || !metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "plugin sync transaction is not a regular directory",
        ));
    }
    for entry in fs::read_dir(transaction)? {
        let entry = entry?;
        crate::profile::reject_reparse(&entry.path())?;
        let name = entry.file_name().into_string().map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "plugin sync transaction has a non-Unicode entry",
            )
        })?;
        let file_type = entry.file_type()?;
        match name.as_str() {
            PLUGIN_SYNC_STAGE | PLUGIN_SYNC_BACKUP
                if file_type.is_dir() && !file_type.is_symlink() =>
            {
                validate_sync_artifact_dir(&entry.path())?;
            }
            PLUGIN_SYNC_JOURNAL
            | PLUGIN_SYNC_JOURNAL_PENDING
            | PLUGIN_SYNC_COMMITTED
            | PLUGIN_SYNC_COMMITTED_PENDING
                if file_type.is_file() && !file_type.is_symlink() => {}
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "plugin sync transaction contains an ambiguous entry",
                ));
            }
        }
    }
    Ok(())
}

fn sync_artifact_dir_is_empty(path: &Path) -> io::Result<bool> {
    match fs::read_dir(path) {
        Ok(mut entries) => Ok(entries.next().transpose()?.is_none()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error),
    }
}

fn write_sync_record(
    transaction: &Path,
    pending_name: &str,
    final_name: &str,
    bytes: &[u8],
) -> io::Result<()> {
    let pending = transaction.join(pending_name);
    let final_path = transaction.join(final_name);
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&pending)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(pending, final_path)
}

fn read_plugin_sync_journal(path: &Path) -> io::Result<PluginSyncJournal> {
    let metadata = fs::symlink_metadata(path)?;
    if crate::profile::is_reparse(&metadata)
        || !metadata.is_file()
        || metadata.len() > MAX_PLUGIN_SYNC_JOURNAL_BYTES
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "plugin sync journal is invalid or too large",
        ));
    }
    let journal: PluginSyncJournal = serde_json::from_slice(&fs::read(path)?)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if journal.targets.is_empty() || journal.targets.len() > MAX_MANAGED_PLUGINS + 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "plugin sync journal has an invalid target count",
        ));
    }
    let mut names = HashSet::with_capacity(journal.targets.len());
    for (index, target) in journal.targets.iter().enumerate() {
        if !valid_sync_artifact_name(&target.name)
            || !names.insert(target.name.to_ascii_lowercase())
            || (target.old_sha256.is_none() && target.new_sha256.is_none())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "plugin sync journal contains an invalid target",
            ));
        }
        if target.name == MANAGED_PLUGINS_MARKER
            && (index + 1 != journal.targets.len() || target.new_sha256.is_none())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "plugin sync marker is not the final journal target",
            ));
        }
    }
    if journal
        .targets
        .last()
        .is_none_or(|target| target.name != MANAGED_PLUGINS_MARKER)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "plugin sync journal is missing its ownership marker",
        ));
    }
    for directory in [
        path.parent().unwrap().join(PLUGIN_SYNC_STAGE),
        path.parent().unwrap().join(PLUGIN_SYNC_BACKUP),
    ] {
        if directory.exists() {
            for entry in fs::read_dir(directory)? {
                let name = entry?
                    .file_name()
                    .into_string()
                    .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid artifact"))?;
                if !names.contains(&name.to_ascii_lowercase()) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "plugin sync artifact is absent from its journal",
                    ));
                }
            }
        }
    }
    Ok(journal)
}

fn interrupted_sync_ambiguity(name: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("interrupted plugin sync state is ambiguous for {name}"),
    )
}

fn recover_interrupted_plugin_sync(destination: &Path) -> io::Result<()> {
    let transaction = plugin_sync_transaction(destination)?;
    match fs::symlink_metadata(&transaction) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
        Ok(_) => {}
    }
    validate_sync_transaction_tree(&transaction)?;
    let journal_path = transaction.join(PLUGIN_SYNC_JOURNAL);
    if !journal_path.try_exists()? {
        if transaction.join(PLUGIN_SYNC_COMMITTED).try_exists()?
            || !sync_artifact_dir_is_empty(&transaction.join(PLUGIN_SYNC_STAGE))?
            || !sync_artifact_dir_is_empty(&transaction.join(PLUGIN_SYNC_BACKUP))?
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "journal-less plugin sync transaction is ambiguous",
            ));
        }
        return remove_any(&transaction);
    }
    let journal = read_plugin_sync_journal(&journal_path)?;
    crate::profile::reject_reparse(destination)?;
    if transaction.join(PLUGIN_SYNC_COMMITTED).try_exists()? {
        for target in &journal.targets {
            let backup = transaction.join(PLUGIN_SYNC_BACKUP).join(&target.name);
            let saved = regular_file_digest(&backup)?;
            if regular_file_digest(&destination.join(&target.name))? != target.new_sha256
                || (saved.is_some() && saved != target.old_sha256)
                || transaction
                    .join(PLUGIN_SYNC_STAGE)
                    .join(&target.name)
                    .try_exists()?
            {
                return Err(interrupted_sync_ambiguity(&target.name));
            }
        }
        return remove_any(&transaction);
    }
    if !destination.exists() {
        if journal
            .targets
            .iter()
            .any(|target| target.old_sha256.is_some())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "interrupted plugin sync lost its destination",
            ));
        }
        fs::create_dir(destination)?;
    }
    let stage = transaction.join(PLUGIN_SYNC_STAGE);
    let backup = transaction.join(PLUGIN_SYNC_BACKUP);
    for target in &journal.targets {
        let destination_path = destination.join(&target.name);
        let stage_path = stage.join(&target.name);
        let backup_path = backup.join(&target.name);
        let destination_digest = regular_file_digest(&destination_path)?;
        let stage_digest = regular_file_digest(&stage_path)?;
        let backup_digest = regular_file_digest(&backup_path)?;
        if stage_digest.is_some() && stage_digest != target.new_sha256 {
            return Err(interrupted_sync_ambiguity(&target.name));
        }
        if backup_digest.is_some() && backup_digest != target.old_sha256 {
            return Err(interrupted_sync_ambiguity(&target.name));
        }
        if let Some(new_digest) = target.new_sha256 {
            if stage_digest.is_some() {
                if backup_digest.is_none() {
                    match target.old_sha256 {
                        Some(old_digest) if destination_digest == Some(old_digest) => {
                            fs::create_dir_all(&backup)?;
                            fs::rename(&destination_path, &backup_path)?;
                        }
                        None if destination_digest.is_none() => {}
                        _ => return Err(interrupted_sync_ambiguity(&target.name)),
                    }
                } else if destination_digest.is_some() {
                    return Err(interrupted_sync_ambiguity(&target.name));
                }
                fs::rename(&stage_path, &destination_path)?;
            } else if destination_digest != Some(new_digest) {
                return Err(interrupted_sync_ambiguity(&target.name));
            }
        } else {
            if stage_digest.is_some() {
                return Err(interrupted_sync_ambiguity(&target.name));
            }
            if backup_digest.is_none() {
                if destination_digest != target.old_sha256 {
                    return Err(interrupted_sync_ambiguity(&target.name));
                }
                fs::create_dir_all(&backup)?;
                fs::rename(&destination_path, &backup_path)?;
            } else if destination_digest.is_some() {
                return Err(interrupted_sync_ambiguity(&target.name));
            }
        }
    }
    let committed_pending = transaction.join(PLUGIN_SYNC_COMMITTED_PENDING);
    match fs::remove_file(&committed_pending) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    write_sync_record(
        &transaction,
        PLUGIN_SYNC_COMMITTED_PENDING,
        PLUGIN_SYNC_COMMITTED,
        b"committed",
    )?;
    remove_any(&transaction)
}

fn read_managed_plugins(marker: &Path, allow_name_only: bool) -> io::Result<HashSet<String>> {
    crate::profile::reject_reparse(marker)?;
    match fs::metadata(marker) {
        Ok(metadata) if metadata.is_file() && metadata.len() <= MAX_MANAGED_MARKER_BYTES => {}
        Ok(metadata) if metadata.len() > MAX_MANAGED_MARKER_BYTES => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "managed plugin marker is too large",
            ));
        }
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "managed plugin marker is not a regular file",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(HashSet::new()),
        Err(error) => return Err(error),
    }
    let text = fs::read_to_string(marker)?;
    let managed: ManagedPlugins =
        serde_json::from_str(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if managed.names.len() > MAX_MANAGED_PLUGINS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "managed plugin marker has too many names",
        ));
    }
    if managed
        .sha256
        .as_ref()
        .is_some_and(|hashes| hashes.len() != managed.names.len())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "incomplete managed plugin digests",
        ));
    }
    let mut names = HashSet::new();
    for name in &managed.names {
        crate::profile::validate_dll_name(name)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        if !names.insert(name.to_ascii_lowercase()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "managed plugin marker has duplicate names",
            ));
        }
    }
    if let Some(hashes) = managed.sha256 {
        let plugins = marker.parent().unwrap();
        for (name, hash) in managed.names.into_iter().zip(hashes) {
            if regular_file_digest(&plugins.join(&name))?
                .is_none_or(|digest| digest_hex(digest) != hash)
            {
                names.remove(&name.to_ascii_lowercase());
            }
        }
    } else if !allow_name_only {
        names.clear();
    }
    Ok(names)
}

fn plugin_path_key(path: &str) -> String {
    path.replace('\\', "/").to_ascii_lowercase()
}

fn managed_tou_plugin_paths(game_dir: &Path) -> io::Result<HashSet<String>> {
    let Some(managed) = read_managed_tou_package(game_dir)? else {
        return Ok(HashSet::new());
    };
    let mut paths = HashSet::new();
    for file in &managed.files {
        if let Some(relative) = tou_plugin_path(file) {
            if tou_plugin_matches(game_dir, &managed, file)? {
                paths.insert(relative);
            }
        }
    }
    Ok(paths)
}

fn shadowed_profile_plugins(
    shadowed_names: &[String],
    package: &HashSet<String>,
) -> io::Result<HashSet<String>> {
    if shadowed_names.len() > MAX_MANAGED_PLUGINS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "too many shadowed plugin names",
        ));
    }
    let mut shadowed = HashSet::with_capacity(shadowed_names.len());
    for name in shadowed_names {
        crate::profile::validate_dll_name(name)?;
        if !shadowed.insert(name.to_ascii_lowercase()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "shadowed plugin names collide case-insensitively",
            ));
        }
    }
    for path in crate::tou_cosmetics::MODERN_PACKAGE_FILES {
        let name = path.strip_prefix("plugins/").unwrap().to_ascii_lowercase();
        if package.contains(&name) {
            shadowed.insert(name);
        }
    }
    Ok(shadowed)
}

struct ProfilePlugin<'a> {
    name: String,
    path: PathBuf,
    size: u64,
    approved: Option<&'a str>,
}

impl ProfilePlugin<'_> {
    fn verify_digest(&self, digest: &[u8; 32]) -> io::Result<()> {
        if self
            .approved
            .is_some_and(|approved| !approved.eq_ignore_ascii_case(&digest_hex(*digest)))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{} changed since installation. Reinstall the mod before launching.",
                    self.name
                ),
            ));
        }
        Ok(())
    }

    fn matches(&self, path: &Path) -> io::Result<bool> {
        let digest = regular_file_digest(&self.path)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "profile plugin disappeared"))?;
        self.verify_digest(&digest)?;
        Ok(regular_file_digest(path)? == Some(digest))
    }
}

fn selected_profile_plugins<'a>(
    source: &Path,
    profile: Option<&'a crate::profile::ProfileRecord>,
    shadowed: &HashSet<String>,
) -> io::Result<HashMap<String, ProfilePlugin<'a>>> {
    crate::profile::reject_reparse(source)?;
    let mut enabled = HashMap::new();
    if let Some(profile) = profile {
        for installed in profile.mods.iter().filter(|installed| installed.enabled) {
            let name = installed
                .file
                .as_deref()
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "{} has no installed DLL. Reinstall the mod.",
                            installed.name
                        ),
                    )
                })?
                .to_ascii_lowercase();
            if !shadowed.contains(&name) {
                enabled.insert(name, installed.plugin_sha256.as_deref());
            }
        }
    }
    let mut selected = HashMap::new();
    let mut total = 0_u64;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)?;
        if crate::profile::is_reparse(&metadata) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "profile plugins contain a link or reparse point",
            ));
        }
        if !metadata.is_file() {
            continue;
        }
        let name = entry.file_name().into_string().map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "non-Unicode profile plugin filename",
            )
        })?;
        let key = name.to_ascii_lowercase();
        if !key.ends_with(".dll")
            || shadowed.contains(&key)
            || (profile.is_some() && !enabled.contains_key(&key))
        {
            continue;
        }
        crate::profile::validate_dll_name(&name)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
        let size = metadata.len();
        if size == 0 || size > MAX_MANAGED_PLUGIN_BYTES || selected.len() >= MAX_MANAGED_PLUGINS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "profile DLL is empty or exceeds managed plugin limits",
            ));
        }
        total += size;
        if total > MAX_MANAGED_PLUGIN_TOTAL_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "profile DLLs exceed the aggregate size limit",
            ));
        }
        let approved = enabled.get(&key).copied().flatten();
        if selected
            .insert(
                key,
                ProfilePlugin {
                    name,
                    path,
                    size,
                    approved,
                },
            )
            .is_some()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "profile has case-colliding DLLs",
            ));
        }
    }
    if let Some(name) = enabled.keys().find(|key| !selected.contains_key(*key)) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("Enabled plugin {name} is missing. Reinstall the mod."),
        ));
    }
    Ok(selected)
}

fn collect_plugin_dlls(
    root: &Path,
    directory: &Path,
    output: &mut Vec<(String, u64)>,
) -> io::Result<()> {
    crate::profile::reject_reparse(directory)?;
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)?;
        if crate::profile::is_reparse(&metadata) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "game plugins contain a link or reparse point: {}",
                    path.display()
                ),
            ));
        }
        if metadata.is_dir() {
            collect_plugin_dlls(root, &path, output)?;
            continue;
        }
        if !metadata.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("game plugins contain a special file: {}", path.display()),
            ));
        }
        if !path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("dll"))
        {
            continue;
        }
        if metadata.len() == 0 || metadata.len() > MAX_MANAGED_PLUGIN_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("plugin DLL has an invalid size: {}", path.display()),
            ));
        }
        if output.len() >= MAX_MANAGED_PLUGINS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "game folder has too many plugin DLLs",
            ));
        }
        let relative = path.strip_prefix(root).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidData, "plugin path escaped its root")
        })?;
        if relative.components().any(|component| {
            !matches!(component, Component::Normal(_))
                || component.as_os_str().to_string_lossy().contains('\\')
        }) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "game plugin has an unsafe relative path",
            ));
        }
        let portable = relative
            .to_str()
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "non-Unicode game plugin path")
            })?
            .replace('\\', "/");
        if portable.len() > MAX_ZIP_PATH_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "game plugin path is too long",
            ));
        }
        output.push((portable, metadata.len()));
    }
    Ok(())
}

fn game_plugin_dlls(destination: &Path) -> io::Result<Vec<(String, u64)>> {
    let mut plugins = Vec::new();
    collect_plugin_dlls(destination, destination, &mut plugins)?;
    let mut names = HashSet::with_capacity(plugins.len());
    for (path, _) in &plugins {
        if !names.insert(plugin_path_key(path)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "game plugin paths collide case-insensitively",
            ));
        }
    }
    Ok(plugins)
}

pub fn profile_plugins_are_current(
    profiles_root: &Path,
    profile_id: &str,
    game_dir: &Path,
    shadowed_names: &[String],
) -> io::Result<bool> {
    let _guard = SYNC_LOCK
        .lock()
        .map_err(|_| io::Error::other("plugin sync lock is poisoned"))?;
    let profile = crate::profile::ProfileStore::new(profiles_root)
        .load(profile_id)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "profile not found"))?;
    let source = checked_profile_bepinex_dir(profiles_root, profile_id)?.join("plugins");
    reject_relative_reparse(game_dir, Path::new("BepInEx/plugins"))?;
    let destination = game_dir.join("BepInEx/plugins");
    if !destination.is_dir() || plugin_sync_transaction(&destination)?.try_exists()? {
        return Ok(false);
    }
    let mut package = managed_tou_plugin_paths(game_dir)?;
    if package.is_empty() != shadowed_names.is_empty() {
        return Ok(false);
    }
    let shadowed = shadowed_profile_plugins(shadowed_names, &package)?;
    let mut selected = selected_profile_plugins(&source, Some(&profile), &shadowed)?;
    for (path, size) in game_plugin_dlls(&destination)? {
        let key = plugin_path_key(&path);
        let bundled = package.remove(&key);
        if let Some(expected) = selected.remove(&key) {
            if expected.size != size || !expected.matches(&destination.join(path))? {
                return Ok(false);
            }
        } else if !bundled {
            return Ok(false);
        }
    }
    Ok(selected.is_empty() && package.is_empty())
}

fn unmanaged_plugins_unlocked(
    profiles_root: &Path,
    profile_id: &str,
    game_dir: &Path,
) -> io::Result<Vec<UnmanagedPlugin>> {
    let source = checked_profile_bepinex_dir(profiles_root, profile_id)?.join("plugins");
    crate::profile::reject_reparse(&source)?;
    let destination = game_dir.join("BepInEx").join("plugins");
    crate::profile::reject_reparse(game_dir)?;
    crate::profile::reject_reparse(&game_dir.join("BepInEx"))?;
    crate::profile::reject_reparse(&destination)?;
    if !destination.is_dir() {
        return Ok(Vec::new());
    }
    let profile = crate::profile::ProfileStore::new(profiles_root).load(profile_id)?;
    let previously_owned =
        read_managed_plugins(&destination.join(MANAGED_PLUGINS_MARKER), profile.is_none())?;
    let package_owned = managed_tou_plugin_paths(game_dir)?;
    let enabled: HashMap<_, _> = profile
        .iter()
        .flat_map(|record| &record.mods)
        .filter(|installed| installed.enabled)
        .filter_map(|installed| {
            installed
                .file
                .as_deref()
                .map(|name| (name.to_ascii_lowercase(), installed))
        })
        .collect();
    let mut unmanaged = Vec::new();
    for (path, size) in game_plugin_dlls(&destination)? {
        let key = plugin_path_key(&path);
        if previously_owned.contains(&key) || package_owned.contains(&key) {
            continue;
        }
        let digest = regular_file_digest(&destination.join(&path))?.ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "plugin disappeared during review")
        })?;
        let sha256 = digest_hex(digest);
        let name = path.rsplit('/').next().unwrap();
        let importable = !path.contains('/') && crate::profile::validate_dll_name(name).is_ok();
        if importable {
            let installed = enabled.get(&key);
            if let Some(approved) = installed.and_then(|plugin| plugin.plugin_sha256.as_deref()) {
                if approved.eq_ignore_ascii_case(&sha256) {
                    continue;
                }
            } else if profile.is_none() || installed.is_some() {
                let candidate = source.join(
                    installed
                        .and_then(|plugin| plugin.file.as_deref())
                        .unwrap_or(name),
                );
                if fs::symlink_metadata(&candidate).is_ok_and(|metadata| {
                    metadata.is_file()
                        && !crate::profile::is_reparse(&metadata)
                        && metadata.len() == size
                }) && regular_file_digest(&candidate)? == Some(digest)
                {
                    continue;
                }
            }
        }
        unmanaged.push(UnmanagedPlugin {
            name: name.to_string(),
            path,
            size,
            importable,
            sha256,
        });
    }
    unmanaged.sort_by(|left, right| {
        left.path
            .to_ascii_lowercase()
            .cmp(&right.path.to_ascii_lowercase())
    });
    Ok(unmanaged)
}

/// List every loadable DLL that is not owned by Perfect Sync or identical to
/// the selected profile's copy.
pub fn unmanaged_plugins(
    profiles_root: &Path,
    profile_id: &str,
    game_dir: &Path,
) -> io::Result<Vec<UnmanagedPlugin>> {
    let _guard = SYNC_LOCK
        .lock()
        .map_err(|_| io::Error::other("plugin sync lock is poisoned"))?;
    unmanaged_plugins_unlocked(profiles_root, profile_id, game_dir)
}

fn resolve_unmanaged_selection(
    plugins: Vec<UnmanagedPlugin>,
    selected_paths: &[UnmanagedPluginSelection],
) -> io::Result<Vec<UnmanagedPlugin>> {
    if selected_paths.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "select at least one unmanaged plugin",
        ));
    }
    if selected_paths.len() > MAX_MANAGED_PLUGINS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "too many unmanaged plugins selected",
        ));
    }
    let mut requested = HashMap::with_capacity(selected_paths.len());
    for selection in selected_paths {
        let path = &selection.path;
        if path.is_empty()
            || path.len() > MAX_ZIP_PATH_BYTES
            || selection.sha256.len() != 64
            || !selection
                .sha256
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid unmanaged plugin selection",
            ));
        }
        if requested
            .insert(path.as_str(), selection.sha256.as_str())
            .is_some()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unmanaged plugin selection contains duplicates",
            ));
        }
    }
    let mut selected = Vec::with_capacity(selected_paths.len());
    for plugin in plugins {
        if let Some(approved) = requested.remove(plugin.path.as_str()) {
            if approved != plugin.sha256 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "{} changed since review. Review the folder again.",
                        plugin.path
                    ),
                ));
            }
            selected.push(plugin);
        }
    }
    if !requested.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unmanaged plugin selection is stale; review the folder again",
        ));
    }
    Ok(selected)
}

/// Re-read the game folder and return exactly the selected unmanaged DLLs.
pub fn selected_unmanaged_plugins(
    profiles_root: &Path,
    profile_id: &str,
    game_dir: &Path,
    selected_paths: &[UnmanagedPluginSelection],
) -> io::Result<Vec<UnmanagedPlugin>> {
    let _guard = SYNC_LOCK
        .lock()
        .map_err(|_| io::Error::other("plugin sync lock is poisoned"))?;
    resolve_unmanaged_selection(
        unmanaged_plugins_unlocked(profiles_root, profile_id, game_dir)?,
        selected_paths,
    )
}

pub(crate) fn digest_hex(digest: [u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(64);
    for byte in digest {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

fn verify_reviewed_bytes(path: &Path, plugin: &UnmanagedPlugin) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if crate::profile::is_reparse(&metadata)
        || !metadata.is_file()
        || metadata.len() != plugin.size
        || regular_file_digest(path)?.is_none_or(|digest| digest_hex(digest) != plugin.sha256)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "{} changed since review. Review the folder again.",
                plugin.path
            ),
        ));
    }
    Ok(())
}

pub fn verify_unmanaged_plugin(game_dir: &Path, plugin: &UnmanagedPlugin) -> io::Result<()> {
    let relative = Path::new("BepInEx/plugins");
    reject_relative_reparse(game_dir, relative)?;
    let root = game_dir.join(relative);
    reject_relative_reparse(&root, Path::new(&plugin.path))?;
    verify_reviewed_bytes(&root.join(&plugin.path), plugin)
}

/// Move unmanaged DLLs outside BepInEx's plugin scan without deleting them.
pub fn quarantine_unmanaged_plugins(
    profiles_root: &Path,
    profile_id: &str,
    game_dir: &Path,
    selected_paths: &[UnmanagedPluginSelection],
) -> io::Result<Vec<UnmanagedPlugin>> {
    move_unmanaged_plugins_with(
        profiles_root,
        profile_id,
        game_dir,
        selected_paths,
        UnmanagedAction::Quarantine,
        |source, destination| fs::rename(source, destination),
    )
}

pub fn delete_unmanaged_plugins(
    profiles_root: &Path,
    profile_id: &str,
    game_dir: &Path,
    selected_paths: &[UnmanagedPluginSelection],
) -> io::Result<Vec<UnmanagedPlugin>> {
    move_unmanaged_plugins_with(
        profiles_root,
        profile_id,
        game_dir,
        selected_paths,
        UnmanagedAction::Delete,
        |source, destination| fs::rename(source, destination),
    )
}

enum UnmanagedAction {
    Quarantine,
    Delete,
}

fn quarantine_manifest(plugins: &[UnmanagedPlugin], created_at: u128) -> io::Result<Vec<u8>> {
    let manifest = PluginQuarantineManifest {
        created_at,
        files: plugins
            .iter()
            .map(|plugin| QuarantinedPlugin {
                original_path: plugin.path.clone(),
                size: plugin.size,
                sha256: plugin.sha256.clone(),
            })
            .collect(),
    };
    let bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if bytes.len() as u64 > MAX_MANAGED_MARKER_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "plugin quarantine manifest is too large",
        ));
    }
    Ok(bytes)
}

fn move_unmanaged_plugins_with(
    profiles_root: &Path,
    profile_id: &str,
    game_dir: &Path,
    selected_paths: &[UnmanagedPluginSelection],
    action: UnmanagedAction,
    mut rename: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> io::Result<Vec<UnmanagedPlugin>> {
    let _guard = SYNC_LOCK
        .lock()
        .map_err(|_| io::Error::other("plugin sync lock is poisoned"))?;
    let plugins = resolve_unmanaged_selection(
        unmanaged_plugins_unlocked(profiles_root, profile_id, game_dir)?,
        selected_paths,
    )?;
    let check_path = |path: &Path| {
        let relative = path.strip_prefix(game_dir).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "plugin path escaped game folder",
            )
        })?;
        reject_relative_reparse(game_dir, relative)
    };
    let require_vacant = |path: &Path| {
        check_path(path)?;
        match fs::symlink_metadata(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
            Ok(_) => Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("refusing to replace {}", path.display()),
            )),
        }
    };
    let created_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| io::Error::other("system clock is before the Unix epoch"))?
        .as_millis();
    let batch_name = format!(
        "{created_at}-{}-{}",
        std::process::id(),
        QUARANTINE_COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let bepinex = game_dir.join("BepInEx");
    let source_root = bepinex.join("plugins");
    let (batch, manifest) = match action {
        UnmanagedAction::Quarantine => {
            let bytes = quarantine_manifest(&plugins, created_at)?;
            let quarantine = bepinex.join(UNMANAGED_QUARANTINE_DIR);
            check_path(&quarantine)?;
            fs::create_dir_all(&quarantine)?;
            (quarantine.join(batch_name), Some(bytes))
        }
        UnmanagedAction::Delete => (
            bepinex.join(format!(".perfectsync-delete-{batch_name}")),
            None,
        ),
    };
    check_path(&batch)?;
    fs::create_dir(&batch)?;
    let pending = batch.join(QUARANTINE_MANIFEST_PENDING);
    let verify_manifest = |digest: [u8; 32]| {
        check_path(&pending)?;
        if regular_file_digest(&pending)? != Some(digest) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "pending quarantine manifest changed",
            ));
        }
        Ok(())
    };
    let mut pending_digest = None;
    let mut directories = BTreeSet::new();
    let mut moved = Vec::with_capacity(plugins.len());
    let result = (|| {
        if let Some(bytes) = manifest {
            check_path(&pending)?;
            write_new_synced(&pending, &bytes)?;
            pending_digest = Some(Sha256::digest(&bytes).into());
        }
        let staged_root = batch.join("plugins");
        check_path(&staged_root)?;
        fs::create_dir(&staged_root)?;
        directories.insert(staged_root.clone());
        for plugin in &plugins {
            let source = source_root.join(&plugin.path);
            let mut destination = staged_root.clone();
            if let Some(parent) = Path::new(&plugin.path).parent() {
                for component in parent.components() {
                    destination.push(component);
                    if !directories.contains(&destination) {
                        check_path(&destination)?;
                        fs::create_dir(&destination)?;
                        directories.insert(destination.clone());
                    }
                }
            }
            destination.push(&plugin.name);
            verify_unmanaged_plugin(game_dir, plugin)?;
            require_vacant(&destination)?;
            rename(&source, &destination)?;
            moved.push((plugin, source, destination));
        }
        for (plugin, _, destination) in &moved {
            check_path(destination)?;
            verify_reviewed_bytes(destination, plugin)?;
        }
        for (_, source, _) in &moved {
            require_vacant(source)?;
        }
        if let Some(digest) = pending_digest {
            let published = batch.join(QUARANTINE_MANIFEST);
            verify_manifest(digest)?;
            require_vacant(&published)?;
            fs::rename(&pending, published)?;
        }
        Ok::<_, io::Error>(())
    })();

    let remove_staged = |path: &Path, plugin: &UnmanagedPlugin| {
        check_path(path)?;
        verify_reviewed_bytes(path, plugin)?;
        fs::remove_file(path)
    };
    let remove_empty_batch = || {
        for directory in directories.iter().rev() {
            check_path(directory)?;
            fs::remove_dir(directory)?;
        }
        check_path(&batch)?;
        fs::remove_dir(&batch)
    };
    if let Err(error) = result {
        let mut failure = None;
        for (plugin, source, destination) in moved.iter().rev() {
            let restore = (|| {
                check_path(destination)?;
                verify_reviewed_bytes(destination, plugin)?;
                check_path(source)?;
                fs::hard_link(destination, source)?;
                verify_unmanaged_plugin(game_dir, plugin)?;
                remove_staged(destination, plugin)
            })();
            if let Err(restore_error) = restore {
                failure.get_or_insert_with(|| {
                    io::Error::new(
                        restore_error.kind(),
                        format!(
                            "could not restore {} from {}: {restore_error}",
                            plugin.path,
                            destination.display()
                        ),
                    )
                });
            }
        }
        let rollback = (|| {
            if let Some(failure) = failure {
                return Err(failure);
            }
            if let Some(digest) = pending_digest {
                verify_manifest(digest)?;
                fs::remove_file(&pending)?;
            }
            remove_empty_batch()
        })();
        if let Err(rollback_error) = rollback {
            return Err(io::Error::new(
                error.kind(),
                format!(
                    "{error}; plugin rollback incomplete: {rollback_error}. Check recovery files in {}",
                    batch.display()
                ),
            ));
        }
        return Err(error);
    }

    if matches!(action, UnmanagedAction::Delete) {
        let cleanup = (|| {
            for (plugin, _, destination) in &moved {
                remove_staged(destination, plugin)?;
            }
            remove_empty_batch()
        })();
        if let Err(error) = cleanup {
            return Err(io::Error::new(
                error.kind(),
                format!(
                    "Selected plugins were removed from the game, but permanent deletion is incomplete: {error}. Check remaining files in {}",
                    batch.display()
                ),
            ));
        }
    }
    Ok(plugins)
}

fn copy_bounded_profile_dll(
    source: &Path,
    destination: &Path,
    expected_len: u64,
) -> io::Result<()> {
    let mut input = File::open(source)?;
    let opened = input.metadata()?;
    if !opened.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "profile DLL is not a regular file",
        ));
    }
    let mut output = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(destination)?;
    let copied = {
        let mut limited = Read::take(&mut input, MAX_MANAGED_PLUGIN_BYTES + 1);
        io::copy(&mut limited, &mut output)?
    };
    if copied != expected_len {
        drop(output);
        drop(input);
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "profile DLL changed while it was being copied",
        ));
    }
    output.sync_all()?;
    drop(output);
    drop(input);
    Ok(())
}

/// Synchronize only Perfect Sync-managed DLLs while preserving unmanaged plugins.
pub fn sync_profile_plugins(
    profiles_root: &Path,
    profile_id: &str,
    game_dir: &Path,
) -> io::Result<()> {
    sync_profile_plugins_shadowing(profiles_root, profile_id, game_dir, &[])
}

/// Synchronize profile DLLs while leaving package-owned versions of the named
/// plugins untouched. Shadowed profile files remain available for later use.
pub fn sync_profile_plugins_shadowing(
    profiles_root: &Path,
    profile_id: &str,
    game_dir: &Path,
    shadowed_names: &[String],
) -> io::Result<()> {
    let _guard = SYNC_LOCK
        .lock()
        .map_err(|_| io::Error::other("plugin sync lock is poisoned"))?;
    let source_bep = checked_profile_bepinex_dir(profiles_root, profile_id)?;
    let source = source_bep.join("plugins");
    crate::profile::reject_reparse(&source)?;
    if !fs::metadata(&source).is_ok_and(|metadata| metadata.is_dir()) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "profile plugins directory not found",
        ));
    }

    let destination = game_dir.join("BepInEx").join("plugins");
    crate::profile::reject_reparse(game_dir)?;
    crate::profile::reject_reparse(&game_dir.join("BepInEx"))?;
    crate::profile::reject_reparse(&destination)?;
    recover_interrupted_plugin_sync(&destination)?;
    let marker = destination.join(MANAGED_PLUGINS_MARKER);
    let profile = crate::profile::ProfileStore::new(profiles_root).load(profile_id)?;
    let mut previously_owned = read_managed_plugins(&marker, profile.is_none())?;
    let package = managed_tou_plugin_paths(game_dir)?;
    let shadowed = shadowed_profile_plugins(shadowed_names, &package)?;
    previously_owned.retain(|name| !shadowed.contains(name));
    let selected = selected_profile_plugins(&source, profile.as_ref(), &shadowed)?;

    let mut owned_targets = HashMap::new();
    if destination.is_dir() {
        for entry in fs::read_dir(&destination)? {
            let entry = entry?;
            let name = entry.file_name().into_string().map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "non-Unicode game plugin filename",
                )
            })?;
            if name == MANAGED_PLUGINS_MARKER {
                continue;
            }
            let file_type = entry.file_type()?;
            if file_type.is_symlink() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "game plugins contain a symlink",
                ));
            }
            let key = name.to_ascii_lowercase();
            if !previously_owned.contains(&key) {
                if let Some(source) = selected.get(&key) {
                    let same_file = file_type.is_file() && source.matches(&entry.path())?;
                    if same_file {
                        previously_owned.insert(key.clone());
                    } else {
                        return Err(io::Error::new(
                            io::ErrorKind::AlreadyExists,
                            format!(
                                "{name} already exists outside Perfect Sync and differs from the selected profile version. Remove it from the game's BepInEx/plugins folder, or exclude that dependency in Review selection."
                            ),
                        ));
                    }
                }
            }
            if previously_owned.contains(&key) {
                if !file_type.is_file() {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "managed plugin target is not a regular file",
                    ));
                }
                if owned_targets.insert(key, name).is_some() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "managed game plugins collide case-insensitively",
                    ));
                }
            } else if !file_type.is_file() && !file_type.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "game plugins contain a special file",
                ));
            }
        }
    }

    let transaction = plugin_sync_transaction(&destination)?;
    let transaction_parent = transaction.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "plugin sync transaction has no parent",
        )
    })?;
    fs::create_dir_all(transaction_parent)?;
    crate::profile::reject_reparse(transaction_parent)?;
    fs::create_dir(&transaction)?;
    let stage = transaction.join(PLUGIN_SYNC_STAGE);
    let backup = transaction.join(PLUGIN_SYNC_BACKUP);
    let journal_path = transaction.join(PLUGIN_SYNC_JOURNAL);
    let result = (|| {
        fs::create_dir(&stage)?;
        let mut target_set: HashSet<PathBuf> = owned_targets.values().map(PathBuf::from).collect();
        for (key, plugin) in &selected {
            let name = owned_targets.get(key).unwrap_or(&plugin.name);
            copy_bounded_profile_dll(&plugin.path, &stage.join(name), plugin.size)?;
            target_set.insert(PathBuf::from(name));
        }
        let mut targets: Vec<_> = target_set.into_iter().collect();
        targets.sort();
        let mut journal = PluginSyncJournal {
            targets: Vec::with_capacity(targets.len() + 1),
        };
        let mut names = Vec::with_capacity(selected.len());
        let mut hashes = Vec::with_capacity(selected.len());
        for relative in &targets {
            let name = relative.to_str().unwrap().to_string();
            let new_sha256 = regular_file_digest(&stage.join(relative))?;
            if let Some(plugin) = selected.get(&name.to_ascii_lowercase()) {
                let hash = new_sha256.ok_or_else(|| {
                    io::Error::new(io::ErrorKind::NotFound, "staged plugin disappeared")
                })?;
                plugin.verify_digest(&hash)?;
                names.push(name.clone());
                hashes.push(digest_hex(hash));
            }
            journal.targets.push(PluginSyncTarget {
                old_sha256: regular_file_digest(&destination.join(relative))?,
                new_sha256,
                name,
            });
        }
        let marker_json = serde_json::to_vec(&ManagedPlugins {
            names,
            sha256: Some(hashes),
        })
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        if marker_json.len() as u64 > MAX_MANAGED_MARKER_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "managed plugin marker would be too large",
            ));
        }
        let mut marker_file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(stage.join(MANAGED_PLUGINS_MARKER))?;
        marker_file.write_all(&marker_json)?;
        marker_file.sync_all()?;
        drop(marker_file);

        targets.push(PathBuf::from(MANAGED_PLUGINS_MARKER));
        journal.targets.push(PluginSyncTarget {
            old_sha256: regular_file_digest(&marker)?,
            new_sha256: Some(Sha256::digest(&marker_json).into()),
            name: MANAGED_PLUGINS_MARKER.to_string(),
        });
        let journal_json = serde_json::to_vec(&journal)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        if journal_json.len() as u64 > MAX_PLUGIN_SYNC_JOURNAL_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "plugin sync journal would be too large",
            ));
        }
        write_sync_record(
            &transaction,
            PLUGIN_SYNC_JOURNAL_PENDING,
            PLUGIN_SYNC_JOURNAL,
            &journal_json,
        )?;
        commit_staged_files_retaining_backup(
            &stage,
            &destination,
            &backup,
            &targets,
            &[PathBuf::new()],
        )?;
        write_sync_record(
            &transaction,
            PLUGIN_SYNC_COMMITTED_PENDING,
            PLUGIN_SYNC_COMMITTED,
            b"committed",
        )
    })();
    if (result.is_ok() || matches!(journal_path.try_exists(), Ok(false)))
        && validate_sync_transaction_tree(&transaction).is_ok()
    {
        let _ = remove_any(&transaction);
    }
    result
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManagedLevelImposterMaps {
    names: Vec<String>,
}

fn valid_levelimposter_map_name(name: &str) -> bool {
    let Some(id) = name.strip_suffix(".lim2") else {
        return false;
    };
    id.len() == 36
        && id.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

fn read_managed_levelimposter_maps(marker: &Path) -> io::Result<HashSet<String>> {
    let metadata = match fs::symlink_metadata(marker) {
        Ok(metadata) if crate::profile::is_reparse(&metadata) || !metadata.is_file() => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "managed LevelImposter map marker is not a regular file",
            ));
        }
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(HashSet::new()),
        Err(error) => return Err(error),
    };
    if metadata.len() > MAX_MANAGED_MARKER_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "managed LevelImposter map marker is too large",
        ));
    }
    let managed: ManagedLevelImposterMaps = serde_json::from_slice(&fs::read(marker)?)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if managed.names.len() > MAX_MANAGED_LEVELIMPOSTER_MAPS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "managed LevelImposter map marker has too many names",
        ));
    }
    let mut names = HashSet::with_capacity(managed.names.len());
    for name in managed.names {
        if !valid_levelimposter_map_name(&name) || !names.insert(name.to_ascii_lowercase()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "managed LevelImposter map marker has invalid names",
            ));
        }
    }
    Ok(names)
}

pub fn levelimposter_maps_are_current(game_dir: &Path, map_ids: &[String]) -> io::Result<bool> {
    let relative = Path::new("BepInEx/plugins").join(LEVELIMPOSTER_MAP_DIRECTORY);
    reject_relative_reparse(game_dir, &relative)?;
    let directory = game_dir.join(relative);
    let managed =
        read_managed_levelimposter_maps(&directory.join(MANAGED_LEVELIMPOSTER_MAPS_MARKER))?;
    let mut expected = HashSet::with_capacity(map_ids.len());
    for id in map_ids {
        let name = format!("{id}.lim2");
        if !valid_levelimposter_map_name(&name)
            || !expected.insert(name.to_ascii_lowercase())
            || !regular_nonempty(&directory.join(name))
        {
            return Ok(false);
        }
    }
    Ok(managed == expected)
}

fn copy_bounded_levelimposter_map(
    source: &Path,
    destination: &Path,
    expected_len: u64,
) -> io::Result<()> {
    let mut input = File::open(source)?;
    if !input.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "profile LevelImposter map is not a regular file",
        ));
    }
    let mut output = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(destination)?;
    let copied = {
        let mut limited = Read::take(&mut input, MAX_MANAGED_LEVELIMPOSTER_MAP_BYTES + 1);
        io::copy(&mut limited, &mut output)?
    };
    if copied != expected_len {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "profile LevelImposter map changed while it was copied",
        ));
    }
    output.sync_all()
}

/// Synchronize profile-owned LevelImposter `.lim2` maps while preserving maps
/// added outside Perfect Sync. The caller includes this in the game artifact
/// transaction so any filesystem failure restores the prior map set.
pub fn sync_levelimposter_maps(
    profiles_root: &Path,
    profile_id: &str,
    game_dir: &Path,
) -> io::Result<()> {
    let _guard = SYNC_LOCK
        .lock()
        .map_err(|_| io::Error::other("map sync lock is poisoned"))?;
    let source_plugins = checked_profile_bepinex_dir(profiles_root, profile_id)?.join("plugins");
    crate::profile::reject_reparse(&source_plugins)?;
    let source = source_plugins.join(LEVELIMPOSTER_MAP_DIRECTORY);
    crate::profile::reject_reparse(&source)?;
    let destination = game_dir
        .join("BepInEx")
        .join("plugins")
        .join(LEVELIMPOSTER_MAP_DIRECTORY);
    crate::profile::reject_reparse(game_dir)?;
    crate::profile::reject_reparse(&game_dir.join("BepInEx"))?;
    crate::profile::reject_reparse(&game_dir.join("BepInEx").join("plugins"))?;
    crate::profile::reject_reparse(&destination)?;

    let mut selected = HashMap::<String, (String, PathBuf, u64)>::new();
    let mut total_bytes = 0_u64;
    match fs::read_dir(&source) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry?;
                let file_type = entry.file_type()?;
                if file_type.is_symlink() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "profile LevelImposter maps contain a symlink",
                    ));
                }
                if !file_type.is_file() {
                    continue;
                }
                let name = entry.file_name().into_string().map_err(|_| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        "profile LevelImposter map name is not Unicode",
                    )
                })?;
                if !valid_levelimposter_map_name(&name) {
                    continue;
                }
                if selected.len() >= MAX_MANAGED_LEVELIMPOSTER_MAPS {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "profile has too many LevelImposter maps",
                    ));
                }
                let metadata = fs::symlink_metadata(entry.path())?;
                if crate::profile::is_reparse(&metadata)
                    || !metadata.is_file()
                    || metadata.len() == 0
                    || metadata.len() > MAX_MANAGED_LEVELIMPOSTER_MAP_BYTES
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "profile LevelImposter map has an invalid size",
                    ));
                }
                total_bytes = total_bytes.checked_add(metadata.len()).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        "LevelImposter map size overflow",
                    )
                })?;
                if total_bytes > MAX_MANAGED_LEVELIMPOSTER_MAP_TOTAL_BYTES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "profile LevelImposter maps exceed the aggregate size limit",
                    ));
                }
                let key = name.to_ascii_lowercase();
                if selected
                    .insert(key, (name, entry.path(), metadata.len()))
                    .is_some()
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "profile LevelImposter maps collide case-insensitively",
                    ));
                }
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }

    let marker = destination.join(MANAGED_LEVELIMPOSTER_MAPS_MARKER);
    let previously_owned = read_managed_levelimposter_maps(&marker)?;
    if !destination.try_exists()? && selected.is_empty() && previously_owned.is_empty() {
        return Ok(());
    }
    let mut existing = HashMap::new();
    if destination.try_exists()? {
        let metadata = fs::symlink_metadata(&destination)?;
        if crate::profile::is_reparse(&metadata) || !metadata.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "game LevelImposter map path is not a regular directory",
            ));
        }
        for entry in fs::read_dir(&destination)? {
            let entry = entry?;
            let name = entry.file_name().into_string().map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "game LevelImposter map name is not Unicode",
                )
            })?;
            if name == MANAGED_LEVELIMPOSTER_MAPS_MARKER {
                continue;
            }
            let file_type = entry.file_type()?;
            if file_type.is_symlink() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "game LevelImposter maps contain a symlink",
                ));
            }
            let key = name.to_ascii_lowercase();
            if selected.contains_key(&key) && !previously_owned.contains(&key) {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("managed LevelImposter map would overwrite unmanaged file {name}"),
                ));
            }
            if previously_owned.contains(&key)
                && (!file_type.is_file() || existing.insert(key, name).is_some())
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "ambiguous managed LevelImposter map target",
                ));
            }
        }
    } else {
        fs::create_dir_all(&destination)?;
    }

    let stage = crate::profile::unique_sibling(&destination, "map-stage")?;
    let backup = crate::profile::unique_sibling(&destination, "map-backup")?;
    fs::create_dir(&stage)?;
    let result = (|| {
        let mut managed_names = Vec::with_capacity(selected.len());
        for (key, (name, source, expected_len)) in &selected {
            let name = existing.entry(key.clone()).or_insert_with(|| name.clone());
            copy_bounded_levelimposter_map(source, &stage.join(&*name), *expected_len)?;
            managed_names.push(name.clone());
        }
        managed_names.sort_by_key(|name| name.to_ascii_lowercase());
        let marker_json = serde_json::to_vec(&ManagedLevelImposterMaps {
            names: managed_names,
        })
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        if marker_json.len() as u64 > MAX_MANAGED_MARKER_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "managed LevelImposter map marker would be too large",
            ));
        }
        let marker = Path::new(MANAGED_LEVELIMPOSTER_MAPS_MARKER);
        write_new_synced(&stage.join(marker), &marker_json)?;
        let mut targets: Vec<_> = existing.into_values().map(PathBuf::from).collect();
        targets.push(marker.to_path_buf());
        commit_staged_files_with_sentinel(
            &stage,
            &destination,
            &backup,
            &targets,
            &[],
            Some(marker),
            |source, destination| fs::rename(source, destination),
        )
    })();
    let _ = fs::remove_dir_all(stage);
    result
}
#[cfg(test)]
mod tests {
    use super::*;

    fn make_pack(pack: &Path) {
        fs::create_dir_all(pack.join("dotnet")).unwrap();
        fs::create_dir_all(pack.join("BepInEx").join("core")).unwrap();
        fs::create_dir_all(pack.join("BepInEx").join("config")).unwrap();
        fs::write(pack.join("winhttp.dll"), b"proxy").unwrap();
        fs::write(pack.join("doorstop_config.ini"), b"[General]").unwrap();
        fs::write(pack.join("dotnet").join("coreclr.dll"), b"clr").unwrap();
        fs::write(
            pack.join("BepInEx").join("core").join(IL2CPP_PRELOADER),
            b"pre",
        )
        .unwrap();
        fs::write(
            pack.join("BepInEx").join("config").join("BepInEx.cfg"),
            b"cfg",
        )
        .unwrap();
    }

    #[test]
    fn loader_cache_accepts_semver_build_metadata_safely() {
        let temp = tempfile::tempdir().unwrap();
        assert_eq!(
            loader_cache_dir(temp.path(), "be.753+0d275a4", "x86").unwrap(),
            temp.path()
                .join("bepinex")
                .join("be.753+0d275a4")
                .join("x86")
        );
        for unsafe_key in ["../be.753", "be.753/x86", "CON", "be.753:bad"] {
            assert!(loader_cache_dir(temp.path(), unsafe_key, "x86").is_err());
        }
    }
    fn make_pack_zip(body: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut writer = zip::ZipWriter::new(std::io::Cursor::new(&mut bytes));
            let options: zip::write::FileOptions<()> = zip::write::FileOptions::default();
            for path in [
                "Pack/winhttp.dll",
                "Pack/doorstop_config.ini",
                "Pack/dotnet/coreclr.dll",
                "Pack/BepInEx/core/BepInEx.Unity.IL2CPP.dll",
            ] {
                writer.start_file(path, options).unwrap();
                writer.write_all(body).unwrap();
            }
            writer.finish().unwrap();
        }
        bytes
    }

    fn make_tou_package_zip(identity: u8, include_legacy: bool) -> Vec<u8> {
        tou_zip_with_variant(
            identity,
            include_legacy,
            crate::tou_cosmetics::LEGACY_PACKAGE_FILES,
        )
    }

    fn tou_zip_with_variant(identity: u8, include_legacy: bool, variant: &[&str]) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut writer = zip::ZipWriter::new(std::io::Cursor::new(&mut bytes));
            let options: zip::write::FileOptions<()> = zip::write::FileOptions::default();
            for path in [
                "Tou/.doorstop_version",
                "Tou/winhttp.dll",
                "Tou/doorstop_config.ini",
                "Tou/steam_appid.txt",
                "Tou/changelog.txt",
                "Tou/dotnet/coreclr.dll",
                "Tou/BepInEx/core/BepInEx.Unity.IL2CPP.dll",
                "Tou/BepInEx/unity-libs/System.dll",
                "Tou/BepInEx/patchers/BepInEx.SplashScreen/BepInEx.SplashScreen.GUI.exe",
            ] {
                writer.start_file(path, options).unwrap();
                writer.write_all(&[identity]).unwrap();
            }
            for required in crate::profile::TOU_REQUIRED_FILES.iter().chain(variant) {
                writer
                    .start_file(format!("Tou/BepInEx/{required}"), options)
                    .unwrap();
                writer.write_all(&[identity]).unwrap();
            }
            if variant == crate::tou_cosmetics::MODERN_PACKAGE_FILES {
                writer
                    .start_file(
                        "Tou/CorsacCosmetics/Bundles/Bundles/TownOfUs.Tori.ccb",
                        options,
                    )
                    .unwrap();
                writer.write_all(&[identity]).unwrap();
            }
            if include_legacy {
                writer
                    .start_file("Tou/BepInEx/plugins/Legacy.dll", options)
                    .unwrap();
                writer.write_all(&[identity]).unwrap();
            }
            writer.finish().unwrap();
        }
        bytes
    }

    fn current_tou_zip(omit: &str, extra: &str) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for dir in [
            "",
            "CorsacCosmetics/NamePlates/",
            "CorsacCosmetics/Nameplates/",
        ] {
            writer
                .add_directory(format!("TouMira-x64-Release /{dir}"), options)
                .unwrap();
        }
        for path in [
            "winhttp.dll",
            "doorstop_config.ini",
            "dotnet/coreclr.dll",
            "BepInEx/core/BepInEx.Unity.IL2CPP.dll",
            "BepInEx/patchers/Il2CppInteropGcFix.dll",
            "BepInEx/patchers/ThetaHalo.SplashScreen/SplashScreen.PatcherPlugin.dll",
            "BepInEx/patchers/ThetaHalo.SplashScreen/ThetaHalo.BepInExSplash.exe",
            "BepInEx/patchers/ThetaHalo.SplashScreen/raylib.dll",
            "BepInEx/patchers/ThetaHalo.SplashScreen/splash.log",
            "BepInEx/config/at.duikbo.regioninstall.cfg",
            "BepInEx/config/BepInEx.cfg",
            "BepInEx/plugins/Mini.RegionInstall.dll",
            "BepInEx/plugins/Reactor.dll",
            "BepInEx/plugins/MiraAPI.dll",
            "BepInEx/plugins/TownOfUsMira.dll",
            "BepInEx/plugins/AchievementsAPI.dll",
            "BepInEx/plugins/CorsacCosmetics.dll",
            "CorsacCosmetics/Bundles/TownOfUs.Tori.ccb",
        ] {
            if path != omit {
                writer
                    .start_file(format!("TouMira-x64-Release /{path}"), options)
                    .unwrap();
                writer.write_all(b"release").unwrap();
            }
        }
        if !extra.is_empty() {
            writer.start_file(extra, options).unwrap();
            writer.write_all(b"unapproved").unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn current_tou_package_owns_cosmetics_and_suppresses_only_the_crossover_splash_patcher() {
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path().join("game");
        fs::create_dir(&game).unwrap();
        let zip = current_tou_zip("", "");
        assert!(extract_all(&zip, &game).is_err());
        crate::profile::install_tou_bundle_zip_bytes(tmp.path(), "p1", &zip).unwrap();
        assert_eq!(
            fs::read(tmp.path().join("p1/BepInEx/plugins/TownOfUsMira.dll")).unwrap(),
            b"release"
        );
        assert!(!tmp
            .path()
            .join("p1/BepInEx/plugins/CorsacCosmetics.dll")
            .exists());
        let splash =
            game.join("BepInEx/patchers/ThetaHalo.SplashScreen/SplashScreen.PatcherPlugin.dll");
        let gc = game.join("BepInEx/patchers/Il2CppInteropGcFix.dll");
        let bundle = game.join("CorsacCosmetics/Bundles/TownOfUs.Tori.ccb");
        install_tou_package(&zip, &game, "a1", "be.999", Runtime::Native).unwrap();
        assert!(has_loader(&game));
        assert!(splash.is_file());
        assert!(!game
            .join("BepInEx/patchers/ThetaHalo.SplashScreen/splash.log")
            .exists());
        assert!(tou_package_is_current(&game, "a1").unwrap());
        assert_eq!(fs::read(&bundle).unwrap(), b"release");
        assert!(game.join("CorsacCosmetics/NamePlates").is_dir());
        assert!(!game.join("TouMira-x64-Release").exists());
        let log = game.join("BepInEx/patchers/ThetaHalo.SplashScreen/splash.log");
        fs::write(&log, b"local log").unwrap();
        install_tou_package(&zip, &game, "a2", "be.999", Runtime::Crossover).unwrap();
        assert!(!splash.exists());
        assert!(gc.is_file());
        assert!(tou_package_is_current(&game, "a2").unwrap());
        fs::write(&bundle, b"personal").unwrap();
        assert!(!tou_package_is_current(&game, "a2").unwrap());
        assert!(remove_tou_package(&game).is_err());
        assert_eq!(fs::read(&bundle).unwrap(), b"personal");
        fs::write(&bundle, b"release").unwrap();
        remove_tou_package(&game).unwrap();
        assert!(!bundle.exists());
        assert!(!gc.exists());
        assert_eq!(fs::read(log).unwrap(), b"local log");
    }

    #[test]
    fn current_tou_release_metadata_does_not_claim_a_game_changelog() {
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path().join("game");
        fs::create_dir(&game).unwrap();
        let changelog = game.join("changelog.txt");
        fs::write(&changelog, b"original game notes").unwrap();
        let zip = current_tou_zip("", "TouMira-x64-Release /changelog.txt");
        crate::profile::install_tou_bundle_zip_bytes(tmp.path(), "crew", &zip).unwrap();
        assert!(crate::profile::tou_bundle_matches_archive(tmp.path(), "crew", &zip).unwrap());
        install_tou_package(&zip, &game, "a1", "be.999", Runtime::Native).unwrap();
        assert!(tou_package_is_current(&game, "a1").unwrap());
        assert_eq!(fs::read(&changelog).unwrap(), b"original game notes");
        remove_tou_package(&game).unwrap();
        assert_eq!(fs::read(changelog).unwrap(), b"original game notes");
    }

    #[test]
    fn legacy_tou_marker_cannot_claim_untracked_corsac_bundles() {
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path();
        fs::create_dir(game.join("BepInEx")).unwrap();
        let bundle = game.join("CorsacCosmetics/Bundles/TownOfUs.Tori.ccb");
        fs::create_dir_all(bundle.parent().unwrap()).unwrap();
        fs::write(&bundle, b"personal").unwrap();
        fs::write(
            game.join("BepInEx").join(MANAGED_TOU_PACKAGE_MARKER),
            br#"{"key":"a1","files":["CorsacCosmetics/Bundles/TownOfUs.Tori.ccb"]}"#,
        )
        .unwrap();
        assert!(!tou_package_is_current(game, "a1").unwrap());
        assert!(remove_tou_package(game).is_err());
        assert_eq!(fs::read(bundle).unwrap(), b"personal");
    }

    #[test]
    fn current_tou_package_rejects_unsafe_roots_paths_and_undisclosed_plugins() {
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path().join("game");
        fs::create_dir(&game).unwrap();
        let reject = |zip: Vec<u8>| {
            assert!(crate::profile::install_tou_bundle_zip_bytes(tmp.path(), "p1", &zip).is_err());
            assert!(install_tou_package(&zip, &game, "ab", "be.999", Runtime::Native).is_err());
            assert!(!tmp.path().join("p1").exists());
            assert!(!game.join("BepInEx").exists());
        };
        for path in [
            "BepInEx/plugins/TownOfUsMira.dll",
            "TouMira-x64-Release/BepInEx/plugins/Reactor.dll",
            "TouMira-x64-Release /../escape.dll",
            "TouMira-x64-Release /other.txt",
            "TouMira-x64-Release /changelog.txt.dll",
            "TouMira-x64-Release /BepInEx/config/CON.cfg",
            "TouMira-x64-Release /BepInEx/config /test.cfg",
            "TouMira-x64-Release /BepInEx/plugins/Other.dll",
            "TouMira-x64-Release /BepInEx/plugins/sub/Other.dll",
            "TouMira-x64-Release /BepInEx/plugins/REACTOR.dll",
            "TouMira-x64-Release /BepInEx/patchers/Other.dll",
            "TouMira-x64-Release /CorsacCosmetics/Nameplates/Other.dll",
            "TouMira-x64-Release /CorsacCosmetics/Bundles/TownOfUs.Evil.dll",
            "TouMira-x64-Release /CorsacCosmetics/Bundles/TownOfUs.Tori.ccb:mod",
        ] {
            reject(current_tou_zip("", path));
        }
        let collision = current_tou_zip(
            "",
            "TouMira-x64-Release /CorsacCosmetics/Bundles/TownOfUs.TORI.ccb",
        );
        assert!(install_tou_package(&collision, &game, "ab", "be.999", Runtime::Native).is_err());
        assert!(!game.join("CorsacCosmetics").exists());
        for missing in [
            "BepInEx/core/BepInEx.Unity.IL2CPP.dll",
            "BepInEx/plugins/AchievementsAPI.dll",
            "BepInEx/patchers/Il2CppInteropGcFix.dll",
            "CorsacCosmetics/Bundles/TownOfUs.Tori.ccb",
        ] {
            reject(current_tou_zip(missing, ""));
        }
    }

    #[test]
    fn modern_package_supplies_both_providers_only_while_enabled() {
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path().join("game");
        fs::create_dir(&game).unwrap();
        let profiles = tmp.path().join("profiles");
        let plugins = profile_plugins_dir(&profiles, "p1");
        let store = crate::profile::ProfileStore::new(&profiles);
        let mut profile: crate::profile::ProfileRecord = serde_json::from_str(
            r#"{"id":"p1","name":"Mira","crewColor":"blue","mods":[{"packageId":"AU-Avengers/TOU-Mira","name":"Mira","version":"1.7.9-beta1","source":"github","enabled":true,"tags":[],"file":"TownOfUsMira.dll"}]}"#,
        ).unwrap();
        store.save(&profile).unwrap();
        let modern = crate::tou_cosmetics::MODERN_PACKAGE_FILES;
        let zip = tou_zip_with_variant(b'2', true, modern);
        crate::profile::install_tou_bundle_zip_bytes(&profiles, "p1", &zip).unwrap();
        install_tou_package(&zip, &game, "ab", "be.999", Runtime::Native).unwrap();
        let shadows = vec![
            "Reactor.dll".into(),
            "MiraAPI.dll".into(),
            "Mini.RegionInstall.dll".into(),
        ];
        sync_profile_plugins_shadowing(&profiles, "p1", &game, &shadows).unwrap();
        assert!(profile_plugins_are_current(&profiles, "p1", &game, &shadows).unwrap());
        assert!(unmanaged_plugins(&profiles, "p1", &game)
            .unwrap()
            .is_empty());
        for provider in ["CorsacCosmetics.dll", "AchievementsAPI.dll"] {
            assert!(game.join("BepInEx/plugins").join(provider).is_file());
            assert!(!plugins.join(provider).exists());
        }
        assert_eq!(
            fs::read(game.join("CorsacCosmetics/Bundles/Bundles/TownOfUs.Tori.ccb")).unwrap(),
            b"2"
        );
        let partial = tou_zip_with_variant(b'3', false, &modern[..1]);
        assert!(install_tou_package(&partial, &game, "cd", "be.999", Runtime::Native).is_err());
        assert!(crate::profile::install_tou_bundle_zip_bytes(&profiles, "p1", &partial).is_err());
        assert_eq!(fs::read(plugins.join("TownOfUsMira.dll")).unwrap(), b"2");
        assert!(tou_package_is_current(&game, "ab").unwrap());

        profile.mods[0].enabled = false;
        store.save(&profile).unwrap();
        crate::profile::set_plugin_enabled(&profiles, "p1", "TownOfUsMira.dll", false).unwrap();
        let next_game = tmp.path().join("next");
        sync_profile_plugins(&profiles, "p1", &next_game).unwrap();
        assert!(profile_plugins_are_current(&profiles, "p1", &next_game, &[]).unwrap());
        assert!(!next_game.join("BepInEx/plugins/Legacy.dll").exists());
        assert!(plugins.join("Legacy.dll").is_file());
    }

    #[test]
    fn installs_updates_and_removes_complete_tou_package() {
        let temp = tempfile::tempdir().unwrap();
        let game = temp.path().join("game");
        fs::create_dir(&game).unwrap();
        fs::write(game.join("Among Us.exe"), b"game").unwrap();
        fs::create_dir_all(game.join("BepInEx/plugins")).unwrap();
        fs::write(game.join("BepInEx/plugins/ExistingMod.dll"), b"existing").unwrap();
        let first_key = "a".repeat(64);
        let second_key = "b".repeat(64);

        install_tou_package(
            &make_tou_package_zip(b'1', true),
            &game,
            &first_key,
            "be.753+0d275a4",
            Runtime::Native,
        )
        .unwrap();
        assert!(tou_package_is_current(&game, &first_key).unwrap());
        assert!(game.join("BepInEx/plugins/TownOfUsMira.dll").is_file());
        assert!(game
            .join("BepInEx/config/at.duikbo.regioninstall.cfg")
            .is_file());
        assert!(game.join("BepInEx/unity-libs/System.dll").is_file());
        assert!(game.join("steam_appid.txt").is_file());
        assert!(game.join("BepInEx/plugins/Legacy.dll").is_file());
        assert!(install_tou_package(
            &make_tou_package_zip(b'2', false),
            &game,
            &second_key,
            "../bad",
            Runtime::Native
        )
        .is_err());
        assert!(tou_package_is_current(&game, &first_key).unwrap());
        let conflict = game.join("BepInEx/plugins/CorsacCosmetics.dll");
        fs::write(&conflict, b"personal").unwrap();
        let modern = tou_zip_with_variant(b'2', false, crate::tou_cosmetics::MODERN_PACKAGE_FILES);
        assert!(
            install_tou_package(&modern, &game, &second_key, "be.753", Runtime::Native).is_err()
        );
        assert_eq!(fs::read(&conflict).unwrap(), b"personal");
        assert!(tou_package_is_current(&game, &first_key).unwrap());
        let splash_original = game.join(SPLASH_SCREEN_ORIGINAL);
        let splash_runtime = game.join(SPLASH_SCREEN_RUNTIME_NAME);
        fs::rename(&splash_original, &splash_runtime).unwrap();
        assert!(tou_package_is_current(&game, &first_key).unwrap());
        fs::rename(&splash_runtime, &splash_original).unwrap();
        assert_eq!(
            fs::read(game.join("BepInEx/plugins/ExistingMod.dll")).unwrap(),
            b"existing"
        );

        install_tou_package(
            &make_tou_package_zip(b'2', false),
            &game,
            &second_key,
            "be.753+0d275a4",
            Runtime::Native,
        )
        .unwrap();
        assert!(!tou_package_is_current(&game, &first_key).unwrap());
        assert!(tou_package_is_current(&game, &second_key).unwrap());
        assert_eq!(
            fs::read(game.join("BepInEx/plugins/TownOfUsMira.dll")).unwrap(),
            b"2"
        );
        assert!(!game.join("BepInEx/plugins/Legacy.dll").exists());

        remove_tou_package(&game).unwrap();
        assert!(!tou_package_is_current(&game, &second_key).unwrap());
        assert!(!game.join("BepInEx/plugins/TownOfUsMira.dll").exists());
        assert!(!game.join("steam_appid.txt").exists());
        assert_eq!(
            fs::read(game.join("BepInEx/plugins/ExistingMod.dll")).unwrap(),
            b"existing"
        );
        assert!(!game
            .join("BepInEx")
            .join(MANAGED_TOU_PACKAGE_MARKER)
            .exists());
    }

    fn pe_proxy(machine: u16, identity: u8) -> Vec<u8> {
        let mut bytes = vec![identity; 72];
        bytes[0..2].copy_from_slice(b"MZ");
        bytes[0x3c..0x40].copy_from_slice(&(64_u32).to_le_bytes());
        bytes[64..68].copy_from_slice(b"PE\0\0");
        bytes[68..70].copy_from_slice(&machine.to_le_bytes());
        bytes
    }

    fn make_doorstop_zip(config: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut writer = zip::ZipWriter::new(std::io::Cursor::new(&mut bytes));
            let options: zip::write::FileOptions<()> = zip::write::FileOptions::default();
            for (path, body) in [
                ("x86/winhttp.dll", pe_proxy(0x014c, b'3')),
                ("x64/winhttp.dll", pe_proxy(0x8664, b'6')),
                ("x86/doorstop_config.ini", config.to_vec()),
                ("x64/doorstop_config.ini", config.to_vec()),
                ("x86/.doorstop_version", b"4.5.1".to_vec()),
                ("x64/.doorstop_version", b"4.5.1".to_vec()),
            ] {
                writer.start_file(path, options).unwrap();
                writer.write_all(&body).unwrap();
            }
            writer.finish().unwrap();
        }
        bytes
    }

    #[test]
    fn configures_patch_without_replacing_bepinex_target() {
        let configured = configured_doorstop_ini(
            b"[General]\r\nenabled=true\r\ntarget_assembly=BepInEx\\core\\BepInEx.Unity.IL2CPP.dll\r\n\r\n[Environment]\r\nOTHER=value\r\n",
        )
        .unwrap();
        let configured = String::from_utf8(configured).unwrap();

        assert!(configured.contains("target_assembly=BepInEx\\core\\BepInEx.Unity.IL2CPP.dll\r\n"));
        assert!(configured.contains("OTHER=value\r\n"));
        assert!(configured.contains("GC_DISABLE_INCREMENTAL=1\r\n"));
        assert_eq!(configured.matches("GC_DISABLE_INCREMENTAL").count(), 1);
    }

    #[test]
    fn rejects_config_that_does_not_target_bepinex() {
        let error = configured_doorstop_ini(
            b"[General]\nenabled=true\ntarget_assembly=Another.Loader.dll\n",
        )
        .unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn installs_matching_patch_proxy_for_each_game_architecture() {
        let archive = make_doorstop_zip(
            b"[General]\nenabled=true\ntarget_assembly=BepInEx\\core\\BepInEx.Unity.IL2CPP.dll\n\n[Environment]\n",
        );
        for (arch, machine, identity) in [("x86", 0x014c_u16, b'3'), ("x64", 0x8664, b'6')] {
            let tmp = tempfile::tempdir().unwrap();
            let pack = tmp.path().join("pack");
            let game = tmp.path().join("game");
            make_pack(&pack);
            fs::create_dir_all(&game).unwrap();
            install_pack(&pack, &game, "be.999").unwrap();
            fs::write(
                game.join("doorstop_config.ini"),
                b"[General]\nenabled=true\ntarget_assembly=BepInEx\\core\\BepInEx.Unity.IL2CPP.dll\n",
            )
            .unwrap();

            install_windows_doorstop_patch(&archive, &game, "4.5.1", arch).unwrap();

            let proxy = fs::read(game.join("winhttp.dll")).unwrap();
            assert_eq!(u16::from_le_bytes([proxy[68], proxy[69]]), machine);
            assert_eq!(proxy[2], identity);
            assert!(has_doorstop_patch(&game, "4.5.1", arch));
            assert!(fs::read_to_string(game.join("doorstop_config.ini"))
                .unwrap()
                .contains("GC_DISABLE_INCREMENTAL=1"));
            assert!(!game.join(DOORSTOP_PATCH_TRANSACTION).exists());
        }
    }

    #[test]
    fn failed_patch_validation_preserves_loader_and_cleans_transaction() {
        let archive = make_doorstop_zip(
            b"[General]\nenabled=true\ntarget_assembly=BepInEx\\core\\BepInEx.Unity.IL2CPP.dll\n",
        );
        let tmp = tempfile::tempdir().unwrap();
        let pack = tmp.path().join("pack");
        let game = tmp.path().join("game");
        make_pack(&pack);
        fs::create_dir_all(&game).unwrap();
        install_pack(&pack, &game, "be.999").unwrap();
        let proxy_before = fs::read(game.join("winhttp.dll")).unwrap();
        let config_before = fs::read(game.join("doorstop_config.ini")).unwrap();

        let error = install_windows_doorstop_patch(&archive, &game, "4.5.1", "x64").unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read(game.join("winhttp.dll")).unwrap(), proxy_before);
        assert_eq!(
            fs::read(game.join("doorstop_config.ini")).unwrap(),
            config_before
        );
        assert!(!game.join(DOORSTOP_PATCH_TRANSACTION).exists());
        assert!(!game.join("BepInEx").join(DOORSTOP_PATCH_MARKER).exists());
    }

    #[test]
    fn patch_retry_preserves_unresolved_backup() {
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path().join("game");
        let pack = tmp.path().join("pack");
        make_pack(&pack);
        fs::create_dir(&game).unwrap();
        install_pack(&pack, &game, "be.999").unwrap();
        let old = game.join(DOORSTOP_PATCH_TRANSACTION).join("old");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("winhttp.dll"), b"saved").unwrap();
        assert!(install_windows_doorstop_patch(b"invalid", &game, "4.5.1", "x86").is_err());
        assert_eq!(fs::read(old.join("winhttp.dll")).unwrap(), b"saved");
    }

    #[test]
    fn installs_pack_into_game_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let pack = tmp.path().join("pack");
        let game = tmp.path().join("game");
        make_pack(&pack);
        fs::create_dir_all(&game).unwrap();

        install_pack(&pack, &game, "be.999").unwrap();

        assert!(game.join("winhttp.dll").exists());
        assert!(game.join("dotnet").join("coreclr.dll").exists());
        assert!(game
            .join("BepInEx")
            .join("core")
            .join(IL2CPP_PRELOADER)
            .exists());
        assert!(game
            .join("BepInEx")
            .join("config")
            .join("BepInEx.cfg")
            .exists());
        assert!(game.join("BepInEx").join("plugins").is_dir());
        assert!(game.join("steam_appid.txt").exists());
        assert!(is_installed(&game));
        assert!(
            has_loader(&game),
            "marker written so our loader is detected"
        );
        assert_eq!(installed_version(&game).as_deref(), Some("be.999"));
    }

    #[test]
    fn loader_repair_restores_missing_runtime_and_keeps_user_configuration() {
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path().join("game");
        let pack = tmp.path().join("pack");
        make_pack(&pack);
        fs::create_dir(&game).unwrap();
        install_pack(&pack, &game, "be.999").unwrap();
        fs::remove_file(game.join("dotnet/coreclr.dll")).unwrap();
        assert!(!has_loader(&game));
        let config = game.join("BepInEx/config/BepInEx.cfg");
        fs::write(&config, "[Personal]\nColor = green\n").unwrap();
        install_pack(&pack, &game, "be.1000").unwrap();
        assert!(has_loader(&game));
        assert!(fs::read_to_string(config)
            .unwrap()
            .contains("Color = green"));
    }

    #[cfg(unix)]
    #[test]
    fn linked_pack_core_and_loader_marker_are_not_trusted() {
        let tmp = tempfile::tempdir().unwrap();
        let pack = tmp.path().join("pack");
        let game = tmp.path().join("game");
        make_pack(&pack);
        fs::create_dir(&game).unwrap();
        install_pack(&pack, &game, "be.999").unwrap();
        let external = tmp.path().join("external");
        fs::rename(pack.join("BepInEx/core"), &external).unwrap();
        std::os::unix::fs::symlink(&external, pack.join("BepInEx/core")).unwrap();
        assert!(locate_pack_root(&pack).is_none());
        assert!(install_pack(&pack, &game, "be.1000").is_err());
        assert_eq!(installed_version(&game).as_deref(), Some("be.999"));
        let marker = game.join("BepInEx").join(LOADER_MARKER);
        fs::remove_file(&marker).unwrap();
        std::os::unix::fs::symlink(external.join(IL2CPP_PRELOADER), marker).unwrap();
        assert!(!has_loader(&game));
    }

    #[test]
    fn parses_latest_build_from_listing_html() {
        let html = r#"
          <a href="projects/bepinex_be/762/BepInEx-Unity.IL2CPP-win-x86-6.0.0-be.762%2Bbd467c9.zip">x</a>
          <a href="projects/bepinex_be/764/BepInEx-Unity.IL2CPP-win-x86-6.0.0-be.764%2B5f39645.zip">x</a>
          <a href="projects/bepinex_be/763/BepInEx-Unity.IL2CPP-win-x64-6.0.0-be.763%2Bda64b22.zip">x</a>
        "#;
        let (id, url) = parse_latest_build(html, "x86").unwrap();
        assert_eq!(id, "be.764");
        assert_eq!(
            url,
            "https://builds.bepinex.dev/projects/bepinex_be/764/BepInEx-Unity.IL2CPP-win-x86-6.0.0-be.764%2B5f39645.zip"
        );
        // x64 picks the x64 asset
        assert_eq!(parse_latest_build(html, "x64").unwrap().0, "be.763");
    }

    #[test]
    fn console_disabled_in_config() {
        let tmp = tempfile::tempdir().unwrap();
        write_console_off(tmp.path()).unwrap();
        let cfg = fs::read_to_string(
            tmp.path()
                .join("BepInEx")
                .join("config")
                .join("BepInEx.cfg"),
        )
        .unwrap();
        assert!(cfg.contains("[Logging.Console]"));
        assert!(cfg.contains("Enabled = false"));
    }

    #[test]
    fn applying_console_policy_twice_preserves_unrelated_profile_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let config = tmp.path().join("BepInEx/config/BepInEx.cfg");
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(
            &config,
            "\u{feff}[Other]\r\nEnabled = true\r\n# keep\r\n[Logging.Console]\r\nEnabled = true\r\n[Logging.Disk]\r\nEnabled = false\r\nLogLevels = Info\r\n",
        )
        .unwrap();
        write_console_off(tmp.path()).unwrap();
        let first = fs::read_to_string(&config).unwrap();
        assert!(first.starts_with("\u{feff}[Other]\r\nEnabled = true\r\n# keep\r\n"));
        assert!(first.contains("[Logging.Console]\r\nEnabled = false"));
        assert!(first.contains("WriteUnityLog = false"));
        assert!(first.contains("Enabled = true\r\nLogLevels = Info"));
        write_console_off(tmp.path()).unwrap();
        assert_eq!(fs::read_to_string(config).unwrap(), first);
    }

    #[test]
    fn disables_splash_without_replacing_other_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let config_dir = tmp.path().join("BepInEx").join("config");
        fs::create_dir_all(&config_dir).unwrap();
        let path = config_dir.join(SPLASH_SCREEN_CONFIG);
        let original = b"\xef\xbb\xbf[General]\r\n\r\n# Display splash\r\nEnabled = true\r\n\r\nOnlyNoConsole = true\r\nRenameExe = true\r\n";
        fs::write(&path, original).unwrap();

        disable_splash_screen(tmp.path()).unwrap();
        let configured = fs::read(&path).unwrap();
        assert_eq!(
            configured,
            b"\xef\xbb\xbf[General]\r\n\r\n# Display splash\r\nEnabled = false\r\n\r\nOnlyNoConsole = true\r\nRenameExe = true\r\n"
        );

        disable_splash_screen(tmp.path()).unwrap();
        assert_eq!(fs::read(path).unwrap(), configured);
    }

    #[test]
    fn writes_case_sensitive_splash_setting() {
        let tmp = tempfile::tempdir().unwrap();
        let config_dir = tmp.path().join("BepInEx").join("config");
        fs::create_dir_all(&config_dir).unwrap();
        let path = config_dir.join(SPLASH_SCREEN_CONFIG);
        fs::write(&path, b"[general]\nenabled = false\n").unwrap();

        disable_splash_screen(tmp.path()).unwrap();
        assert_eq!(
            fs::read(path).unwrap(),
            b"[general]\nenabled = false\n\n[General]\n\nEnabled = false\n"
        );
    }

    #[test]
    fn absent_splash_config_without_helper_is_not_created() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp
            .path()
            .join("BepInEx")
            .join("config")
            .join(SPLASH_SCREEN_CONFIG);

        disable_splash_screen(tmp.path()).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn absent_splash_config_with_helper_is_created_disabled() {
        for helper_name in [SPLASH_SCREEN_ORIGINAL, SPLASH_SCREEN_RUNTIME_NAME] {
            let tmp = tempfile::tempdir().unwrap();
            let helper = tmp.path().join(helper_name);
            fs::create_dir_all(helper.parent().unwrap()).unwrap();
            fs::write(helper, b"splash").unwrap();
            let path = tmp
                .path()
                .join("BepInEx")
                .join("config")
                .join(SPLASH_SCREEN_CONFIG);

            disable_splash_screen(tmp.path()).unwrap();
            assert_eq!(fs::read(&path).unwrap(), b"[General]\n\nEnabled = false\n");

            disable_splash_screen(tmp.path()).unwrap();
            assert_eq!(fs::read(path).unwrap(), b"[General]\n\nEnabled = false\n");
        }
    }

    #[test]
    fn writes_steam_appid_file() {
        let tmp = tempfile::tempdir().unwrap();
        ensure_steam_appid(tmp.path()).unwrap();
        assert_eq!(
            fs::read_to_string(tmp.path().join("steam_appid.txt")).unwrap(),
            "945360"
        );
    }

    #[test]
    fn install_from_zip_then_sync_plugins() {
        let mut buf = Vec::new();
        {
            use std::io::Write;
            let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
            let opts: zip::write::FileOptions<()> = zip::write::FileOptions::default();
            for (path, body) in [
                ("BepInExPack/winhttp.dll", "proxy"),
                ("BepInExPack/doorstop_config.ini", "[General]"),
                ("BepInExPack/dotnet/coreclr.dll", "clr"),
                ("BepInExPack/BepInEx/core/BepInEx.Unity.IL2CPP.dll", "pre"),
            ] {
                zw.start_file(path, opts).unwrap();
                zw.write_all(body.as_bytes()).unwrap();
            }
            zw.finish().unwrap();
        }
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path().join("game");
        let cache = tmp.path().join("cache");
        let profiles = tmp.path().join("profiles");
        fs::create_dir_all(&game).unwrap();
        install_pack_from_zip(&buf, &game, &cache, "be.test").unwrap();
        assert!(has_loader(&game));

        // profile has a mod + a disabled mod
        let plugins = profile_plugins_dir(&profiles, "p1");
        fs::create_dir_all(&plugins).unwrap();
        fs::write(plugins.join("TheOtherRoles.dll"), b"mod").unwrap();
        fs::write(plugins.join("Off.dll.disabled"), b"off").unwrap();

        sync_profile_plugins(&profiles, "p1", &game).unwrap();
        let game_plugins = game.join("BepInEx").join("plugins");
        assert!(game_plugins.join("TheOtherRoles.dll").exists());
        assert!(!game_plugins.join("Off.dll.disabled").exists()); // disabled not copied

        // switching to an empty profile clears the old plugin
        let empty = profile_plugins_dir(&profiles, "p2");
        fs::create_dir_all(&empty).unwrap();
        sync_profile_plugins(&profiles, "p2", &game).unwrap();
        assert!(!game_plugins.join("TheOtherRoles.dll").exists());
    }

    #[test]
    fn sync_levelimposter_maps_creates_exact_plugin_subdirectory() {
        let temp = tempfile::tempdir().unwrap();
        let profiles = temp.path().join("profiles");
        let game = temp.path().join("game");
        let map = "0ed1f569-eaf5-4ef6-b91c-f41ad78d4018.lim2";
        let source = profile_plugins_dir(&profiles, "p1").join(LEVELIMPOSTER_MAP_DIRECTORY);
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join(map), b"selected").unwrap();

        sync_levelimposter_maps(&profiles, "p1", &game).unwrap();

        let destination = game.join("BepInEx").join("plugins").join("LevelImposter");
        assert_eq!(fs::read(destination.join(map)).unwrap(), b"selected");
        assert!(destination
            .join(MANAGED_LEVELIMPOSTER_MAPS_MARKER)
            .is_file());
    }

    #[test]
    fn sync_levelimposter_maps_replaces_owned_maps_and_preserves_unmanaged_maps() {
        let temp = tempfile::tempdir().unwrap();
        let profiles = temp.path().join("profiles");
        let game = temp.path().join("game");
        let destination = game
            .join("BepInEx")
            .join("plugins")
            .join(LEVELIMPOSTER_MAP_DIRECTORY);
        let first = "0ed1f569-eaf5-4ef6-b91c-f41ad78d4018.lim2";
        let stale = "ef1d13ec-64ce-4c2c-a45d-816fc4ff46da.lim2";
        let unmanaged = "33eaaab4-b5fb-90f7-fb39-a41291409f93.lim2";
        fs::create_dir_all(&destination).unwrap();
        fs::write(destination.join(stale), b"stale").unwrap();
        fs::write(destination.join(unmanaged), b"user map").unwrap();
        fs::write(
            destination.join(MANAGED_LEVELIMPOSTER_MAPS_MARKER),
            serde_json::to_vec(&ManagedLevelImposterMaps {
                names: vec![stale.into()],
            })
            .unwrap(),
        )
        .unwrap();

        let source = profile_plugins_dir(&profiles, "p1").join(LEVELIMPOSTER_MAP_DIRECTORY);
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join(first), b"selected").unwrap();

        sync_levelimposter_maps(&profiles, "p1", &game).unwrap();
        assert_eq!(fs::read(destination.join(first)).unwrap(), b"selected");
        assert!(!destination.join(stale).exists());
        assert_eq!(fs::read(destination.join(unmanaged)).unwrap(), b"user map");

        sync_levelimposter_maps(&profiles, "empty", &game).unwrap();
        assert!(!destination.join(first).exists());
        assert_eq!(fs::read(destination.join(unmanaged)).unwrap(), b"user map");
    }

    #[test]
    fn missing_or_empty_managed_map_needs_repair() {
        let tmp = tempfile::tempdir().unwrap();
        let profiles = tmp.path().join("profiles");
        let game = tmp.path().join("game");
        let ids = ["0ed1f569-eaf5-4ef6-b91c-f41ad78d4018".to_string()];
        let file = format!("{}.lim2", ids[0]);
        let source = profile_plugins_dir(&profiles, "p1").join(LEVELIMPOSTER_MAP_DIRECTORY);
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join(&file), b"map").unwrap();
        sync_levelimposter_maps(&profiles, "p1", &game).unwrap();
        assert!(levelimposter_maps_are_current(&game, &ids).unwrap());
        let published = game.join("BepInEx/plugins/LevelImposter").join(file);
        fs::write(&published, b"").unwrap();
        assert!(!levelimposter_maps_are_current(&game, &ids).unwrap());
        fs::remove_file(published).unwrap();
        assert!(!levelimposter_maps_are_current(&game, &ids).unwrap());
    }

    #[test]
    fn extraction_rejects_portability_aliases_before_publishing() {
        for bad in ["NUL.txt", "bad./file", "AUX /child", "a/../bad", "pack/two"] {
            let tmp = tempfile::tempdir().unwrap();
            let dest = tmp.path().join("dest");
            fs::create_dir_all(dest.join("Pack")).unwrap();
            fs::write(dest.join("Pack/one"), b"old").unwrap();
            let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            let options = zip::write::SimpleFileOptions::default();
            writer.start_file("Pack/one", options).unwrap();
            writer.write_all(b"new").unwrap();
            writer.start_file(bad, options).unwrap();
            writer.write_all(b"other").unwrap();
            let bytes = writer.finish().unwrap().into_inner();
            assert!(extract_all(&bytes, &dest).is_err(), "{bad}");
            assert_eq!(fs::read(dest.join("Pack/one")).unwrap(), b"old");
        }
    }

    #[test]
    fn extract_all_rejects_absolute_entry() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("dest");
        fs::create_dir_all(&dest).unwrap();
        let escape = tmp.path().join("escaped.txt");
        let abs_name = escape.to_string_lossy().replace('\\', "/");

        let mut buf = Vec::new();
        {
            use std::io::Write;
            let mut writer = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
            let options: zip::write::FileOptions<()> = zip::write::FileOptions::default();
            writer.start_file(abs_name.as_str(), options).unwrap();
            writer.write_all(b"EVIL").unwrap();
            writer.start_file("ok.txt", options).unwrap();
            writer.write_all(b"good").unwrap();
            writer.finish().unwrap();
        }

        assert!(extract_all(&buf, &dest).is_err());
        assert!(!dest.join("ok.txt").exists());
        assert!(!escape.exists(), "absolute zip entry escaped dest");
    }

    #[test]
    fn sync_preserves_unmanaged_plugins() {
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path().join("game");
        let profiles = tmp.path().join("profiles");
        let game_plugins = game.join("BepInEx").join("plugins");
        fs::create_dir_all(&game_plugins).unwrap();
        fs::write(game_plugins.join("UserMod.dll"), b"user").unwrap();

        let profile_plugins = profile_plugins_dir(&profiles, "p1");
        fs::create_dir_all(&profile_plugins).unwrap();
        fs::write(profile_plugins.join("AppMod.DLL"), b"app").unwrap();

        sync_profile_plugins(&profiles, "p1", &game).unwrap();
        assert_eq!(fs::read(game_plugins.join("AppMod.DLL")).unwrap(), b"app");
        assert_eq!(fs::read(game_plugins.join("UserMod.dll")).unwrap(), b"user");
    }

    fn reviewed(path: &str, bytes: &[u8]) -> UnmanagedPluginSelection {
        UnmanagedPluginSelection {
            path: path.into(),
            sha256: digest_hex(Sha256::digest(bytes).into()),
        }
    }

    #[test]
    fn missing_or_changed_profile_bytes_do_not_block_unmanaged_review() {
        let tmp = tempfile::tempdir().unwrap();
        let profiles = tmp.path().join("profiles");
        let game = tmp.path().join("game");
        let store = crate::profile::ProfileStore::new(&profiles);
        let mut profile: crate::profile::ProfileRecord = serde_json::from_str(
            r#"{"id":"p1","name":"crew","crewColor":"blue","mods":[{"packageId":"local/mod.dll","name":"Local","version":"local","source":"file","enabled":true,"tags":[],"file":"Mod.dll"}]}"#,
        ).unwrap();
        let source =
            crate::profile::install_plugin_bytes(&profiles, "p1", "Mod.dll", b"good").unwrap();
        profile.mods[0].plugin_sha256 =
            Some(crate::profile::plugin_sha256(&profiles, "p1", "Mod.dll").unwrap());
        store.save(&profile).unwrap();
        sync_profile_plugins(&profiles, "p1", &game).unwrap();
        let active = game.join("BepInEx/plugins");
        fs::write(active.join("Extra.dll"), b"extra").unwrap();
        fs::remove_file(&source).unwrap();
        for replacement in [None, Some(b"".as_slice()), Some(b"diff".as_slice())] {
            if let Some(bytes) = replacement {
                fs::write(&source, bytes).unwrap();
            }
            let plugins = unmanaged_plugins(&profiles, "p1", &game).unwrap();
            assert_eq!(plugins.len(), 1);
            assert_eq!(plugins[0].path, "Extra.dll");
            assert!(sync_profile_plugins(&profiles, "p1", &game).is_err());
            assert_eq!(fs::read(active.join("Mod.dll")).unwrap(), b"good");
            assert!(delete_unmanaged_plugins(
                &profiles,
                "p1",
                &game,
                &[reviewed("Mod.dll", b"good")]
            )
            .is_err());
        }
        fs::write(active.join("Mod.dll"), b"diff").unwrap();
        let plugins = unmanaged_plugins(&profiles, "p1", &game).unwrap();
        assert_eq!(plugins.len(), 2);
        assert_eq!(plugins[1].path, "Mod.dll");
    }

    #[test]
    fn reviewed_plugins_cannot_be_swapped_before_import_quarantine_or_delete() {
        let tmp = tempfile::tempdir().unwrap();
        let profiles = tmp.path().join("profiles");
        let game = tmp.path().join("game");
        ensure_profile_layout(&profiles, "p1").unwrap();
        let plugins = game.join("BepInEx/plugins");
        fs::create_dir_all(&plugins).unwrap();
        fs::write(plugins.join("A.dll"), b"keep").unwrap();
        fs::write(plugins.join("B.dll"), b"old").unwrap();
        let listed = unmanaged_plugins(&profiles, "p1", &game).unwrap();
        let confirmed: Vec<_> = listed
            .iter()
            .map(|plugin| UnmanagedPluginSelection {
                path: plugin.path.clone(),
                sha256: plugin.sha256.clone(),
            })
            .collect();
        assert_eq!(confirmed[1], reviewed("B.dll", b"old"));
        let selected = selected_unmanaged_plugins(&profiles, "p1", &game, &confirmed).unwrap();
        fs::write(plugins.join("B.dll"), b"new").unwrap();
        fs::write(plugins.join("Added.dll"), b"added").unwrap();
        assert!(verify_unmanaged_plugin(&game, &selected[1]).is_err());
        assert!(selected_unmanaged_plugins(&profiles, "p1", &game, &confirmed).is_err());
        assert!(quarantine_unmanaged_plugins(&profiles, "p1", &game, &confirmed).is_err());
        assert!(delete_unmanaged_plugins(&profiles, "p1", &game, &confirmed).is_err());
        assert_eq!(fs::read(plugins.join("A.dll")).unwrap(), b"keep");
        assert_eq!(fs::read(plugins.join("B.dll")).unwrap(), b"new");
        assert_eq!(fs::read(plugins.join("Added.dll")).unwrap(), b"added");
        assert!(!game.join("BepInEx").join(UNMANAGED_QUARANTINE_DIR).exists());
    }

    fn unmanaged_test_paths(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
        let profiles = root.join("profiles");
        let game = root.join("game");
        ensure_profile_layout(&profiles, "p1").unwrap();
        let active = game.join("BepInEx/plugins");
        fs::create_dir_all(&active).unwrap();
        (profiles, game, active)
    }

    #[test]
    fn unmanaged_batches_recheck_later_selections_and_preserve_new_dlls() {
        for action in [UnmanagedAction::Quarantine, UnmanagedAction::Delete] {
            let tmp = tempfile::tempdir().unwrap();
            let (profiles, game, active) = unmanaged_test_paths(tmp.path());
            fs::write(active.join("A.dll"), b"first").unwrap();
            fs::write(active.join("B.dll"), b"old").unwrap();

            let error = move_unmanaged_plugins_with(
                &profiles,
                "p1",
                &game,
                &[reviewed("A.dll", b"first"), reviewed("B.dll", b"old")],
                action,
                |source, destination| {
                    fs::rename(source, destination)?;
                    fs::write(active.join("B.dll"), b"new")?;
                    fs::write(active.join("Added.dll"), b"added")
                },
            )
            .unwrap_err();

            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert_eq!(fs::read(active.join("A.dll")).unwrap(), b"first");
            assert_eq!(fs::read(active.join("B.dll")).unwrap(), b"new");
            assert_eq!(fs::read(active.join("Added.dll")).unwrap(), b"added");
        }
    }

    #[test]
    fn unmanaged_batches_roll_back_when_the_second_move_fails() {
        for action in [UnmanagedAction::Quarantine, UnmanagedAction::Delete] {
            let tmp = tempfile::tempdir().unwrap();
            let (profiles, game, active) = unmanaged_test_paths(tmp.path());
            fs::create_dir(active.join("Nested")).unwrap();
            fs::write(active.join("Nested/A.dll"), b"first").unwrap();
            let second = active.join("Nested/B.dll");
            fs::write(&second, b"second").unwrap();
            let mut staged = PathBuf::new();

            let error = move_unmanaged_plugins_with(
                &profiles,
                "p1",
                &game,
                &[
                    reviewed("Nested/A.dll", b"first"),
                    reviewed("Nested/B.dll", b"second"),
                ],
                action,
                |source, destination| {
                    if source == second.as_path() {
                        return Err(io::ErrorKind::PermissionDenied.into());
                    }
                    staged = destination.to_path_buf();
                    fs::rename(source, destination)
                },
            )
            .unwrap_err();

            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
            assert_eq!(fs::read(active.join("Nested/A.dll")).unwrap(), b"first");
            assert_eq!(fs::read(second).unwrap(), b"second");
            assert!(!staged.parent().unwrap().exists());
        }
    }

    #[test]
    fn blocked_unmanaged_rollback_retains_recovery_and_restores_other_moves() {
        for action in [UnmanagedAction::Quarantine, UnmanagedAction::Delete] {
            let tmp = tempfile::tempdir().unwrap();
            let (profiles, game, active) = unmanaged_test_paths(tmp.path());
            let blocked = active.join("B.dll");
            let third = active.join("C.dll");
            fs::write(active.join("A.dll"), b"first").unwrap();
            fs::write(&blocked, b"original").unwrap();
            fs::write(&third, b"third").unwrap();
            let mut recovery = PathBuf::new();

            let error = move_unmanaged_plugins_with(
                &profiles,
                "p1",
                &game,
                &[
                    reviewed("A.dll", b"first"),
                    reviewed("B.dll", b"original"),
                    reviewed("C.dll", b"third"),
                ],
                action,
                |source, destination| {
                    if source == third.as_path() {
                        fs::write(&blocked, b"replacement")?;
                        return Err(io::ErrorKind::PermissionDenied.into());
                    }
                    if source == blocked.as_path() {
                        recovery = destination.to_path_buf();
                    }
                    fs::rename(source, destination)
                },
            )
            .unwrap_err();

            assert_eq!(fs::read(active.join("A.dll")).unwrap(), b"first");
            assert_eq!(fs::read(blocked).unwrap(), b"replacement");
            assert_eq!(fs::read(third).unwrap(), b"third");
            assert_eq!(fs::read(&recovery).unwrap(), b"original");
            assert!(error.to_string().contains(recovery.to_str().unwrap()));
        }
    }

    #[cfg(unix)]
    #[test]
    fn unmanaged_rollback_refuses_redirected_plugin_parents() {
        let tmp = tempfile::tempdir().unwrap();
        let (profiles, game, active) = unmanaged_test_paths(tmp.path());
        let nested = active.join("Nested");
        let external = tmp.path().join("external");
        fs::create_dir(&nested).unwrap();
        fs::create_dir(&external).unwrap();
        fs::write(nested.join("A.dll"), b"first").unwrap();
        let mut recovery = PathBuf::new();

        let error = move_unmanaged_plugins_with(
            &profiles,
            "p1",
            &game,
            &[reviewed("Nested/A.dll", b"first")],
            UnmanagedAction::Delete,
            |source, destination| {
                recovery = destination.to_path_buf();
                fs::rename(source, destination)?;
                fs::remove_dir(&nested)?;
                std::os::unix::fs::symlink(&external, &nested)
            },
        )
        .unwrap_err();

        assert!(fs::read_dir(external).unwrap().next().is_none());
        assert_eq!(fs::read(&recovery).unwrap(), b"first");
        assert!(error.to_string().contains(recovery.to_str().unwrap()));
    }

    #[test]
    fn unmanaged_batches_never_restore_or_delete_unreviewed_staged_bytes() {
        for action in [UnmanagedAction::Quarantine, UnmanagedAction::Delete] {
            let tmp = tempfile::tempdir().unwrap();
            let (profiles, game, active) = unmanaged_test_paths(tmp.path());
            fs::write(active.join("A.dll"), b"first").unwrap();
            fs::write(active.join("B.dll"), b"old").unwrap();
            let mut changed = PathBuf::new();

            let error = move_unmanaged_plugins_with(
                &profiles,
                "p1",
                &game,
                &[reviewed("A.dll", b"first"), reviewed("B.dll", b"old")],
                action,
                |source, destination| {
                    fs::rename(source, destination)?;
                    if source.ends_with("B.dll") {
                        changed = destination.to_path_buf();
                        fs::write(destination, b"new")?;
                    }
                    Ok(())
                },
            )
            .unwrap_err();

            assert_eq!(fs::read(active.join("A.dll")).unwrap(), b"first");
            assert!(!active.join("B.dll").exists());
            assert_eq!(fs::read(&changed).unwrap(), b"new");
            assert!(error.to_string().contains(changed.to_str().unwrap()));
        }
    }

    #[test]
    fn permanent_deletion_reports_unexpected_files_without_erasing_them() {
        let tmp = tempfile::tempdir().unwrap();
        let (profiles, game, active) = unmanaged_test_paths(tmp.path());
        fs::write(active.join("A.dll"), b"first").unwrap();
        let mut added = PathBuf::new();

        let error = move_unmanaged_plugins_with(
            &profiles,
            "p1",
            &game,
            &[reviewed("A.dll", b"first")],
            UnmanagedAction::Delete,
            |source, destination| {
                added = destination.with_file_name("Added.dll");
                fs::write(&added, b"other")?;
                fs::rename(source, destination)
            },
        )
        .unwrap_err();

        assert_eq!(fs::read(&added).unwrap(), b"other");
        let batch = added.parent().unwrap().parent().unwrap();
        assert!(error.to_string().contains(batch.to_str().unwrap()));
    }

    #[test]
    fn inventories_nested_unmanaged_plugins_without_flagging_owned_files() {
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path().join("game");
        let profiles = tmp.path().join("profiles");
        let game_plugins = game.join("BepInEx/plugins");
        let profile_plugins = profile_plugins_dir(&profiles, "p1");
        fs::create_dir_all(game_plugins.join("Nested")).unwrap();
        fs::create_dir_all(&profile_plugins).unwrap();
        fs::write(game_plugins.join("Managed.dll"), b"managed").unwrap();
        fs::write(game_plugins.join("Same.dll"), b"same").unwrap();
        fs::write(game_plugins.join("User.dll"), b"user").unwrap();
        fs::write(game_plugins.join("Nested/Deep.dll"), b"deep").unwrap();
        fs::write(profile_plugins.join("Same.dll"), b"same").unwrap();
        fs::write(
            game_plugins.join(MANAGED_PLUGINS_MARKER),
            br#"{"names":["Managed.dll"]}"#,
        )
        .unwrap();

        let plugins = unmanaged_plugins(&profiles, "p1", &game).unwrap();

        assert_eq!(
            plugins
                .iter()
                .map(|plugin| (plugin.path.as_str(), plugin.importable))
                .collect::<Vec<_>>(),
            vec![("Nested/Deep.dll", false), ("User.dll", true)]
        );
        let selected =
            selected_unmanaged_plugins(&profiles, "p1", &game, &[reviewed("User.dll", b"user")])
                .unwrap();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].path, "User.dll");
        assert!(selected[0].importable);
        assert!(selected_unmanaged_plugins(
            &profiles,
            "p1",
            &game,
            &[reviewed("Missing.dll", b"user")]
        )
        .is_err());
    }

    #[test]
    fn legacy_markers_do_not_hide_replacements_and_import_adopts_identical_dlls() {
        let tmp = tempfile::tempdir().unwrap();
        let profiles = tmp.path().join("profiles");
        let game = tmp.path().join("game");
        let plugins = game.join("BepInEx/plugins");
        let store = crate::profile::ProfileStore::new(&profiles);
        let profile: crate::profile::ProfileRecord = serde_json::from_str(
            r#"{"id":"p1","name":"crew","crewColor":"blue","mods":[{"packageId":"local/mod.dll","name":"Local","version":"local","source":"file","enabled":true,"tags":[],"file":"Mod.dll"}]}"#,
        ).unwrap();
        store.save(&profile).unwrap();
        crate::profile::install_plugin_bytes(&profiles, "p1", "Mod.dll", b"old").unwrap();
        fs::create_dir_all(&plugins).unwrap();
        fs::write(plugins.join("Mod.dll"), b"new").unwrap();
        fs::write(
            plugins.join(MANAGED_PLUGINS_MARKER),
            br#"{"names":["Mod.dll"]}"#,
        )
        .unwrap();
        assert_eq!(
            unmanaged_plugins(&profiles, "p1", &game).unwrap()[0].path,
            "Mod.dll"
        );
        assert!(sync_profile_plugins(&profiles, "p1", &game).is_err());
        crate::profile::install_plugin_dll(&profiles, "p1", &plugins.join("Mod.dll")).unwrap();
        assert!(unmanaged_plugins(&profiles, "p1", &game)
            .unwrap()
            .is_empty());
        assert!(profile_plugins_are_current(&profiles, "p1", &game, &[]).unwrap());
    }

    #[test]
    fn changed_managed_dll_is_unmanaged_and_survives_resync() {
        let tmp = tempfile::tempdir().unwrap();
        let profiles = tmp.path().join("profiles");
        let game = tmp.path().join("game");
        crate::profile::install_plugin_bytes(&profiles, "p1", "Mod.dll", b"first").unwrap();
        sync_profile_plugins(&profiles, "p1", &game).unwrap();
        let target = game.join("BepInEx/plugins/Mod.dll");
        fs::write(&target, b"other").unwrap();
        let plugins = unmanaged_plugins(&profiles, "p1", &game).unwrap();
        assert_eq!(plugins[0].path, "Mod.dll");
        assert!(sync_profile_plugins(&profiles, "p1", &game).is_err());
        assert_eq!(fs::read(target).unwrap(), b"other");
    }

    #[test]
    fn changed_package_dll_is_not_hidden_by_package_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let profiles = tmp.path().join("profiles");
        let game = tmp.path().join("game");
        ensure_profile_layout(&profiles, "p1").unwrap();
        fs::create_dir(&game).unwrap();
        install_tou_package(
            &make_tou_package_zip(b'1', false),
            &game,
            "ab",
            "be.999",
            Runtime::Native,
        )
        .unwrap();
        assert!(unmanaged_plugins(&profiles, "p1", &game)
            .unwrap()
            .is_empty());
        let reactor = game.join("BepInEx/plugins/Reactor.dll");
        fs::write(&reactor, b"x").unwrap();
        assert!(!tou_package_is_current(&game, "ab").unwrap());
        assert_eq!(
            unmanaged_plugins(&profiles, "p1", &game).unwrap()[0].path,
            "Reactor.dll"
        );
        assert!(remove_tou_package(&game).is_err());
        assert_eq!(fs::read(reactor).unwrap(), b"x");
    }

    #[test]
    fn inventory_and_retry_keep_unjournaled_plugin_evidence() {
        let tmp = tempfile::tempdir().unwrap();
        let profiles = tmp.path().join("profiles");
        let game = tmp.path().join("game");
        ensure_profile_layout(&profiles, "p1").unwrap();
        fs::create_dir_all(game.join("BepInEx/plugins")).unwrap();
        let stage = game
            .join("BepInEx")
            .join(PLUGIN_SYNC_TRANSACTION)
            .join(PLUGIN_SYNC_STAGE);
        fs::create_dir_all(&stage).unwrap();
        let evidence = stage.join("Mod.dll");
        fs::write(&evidence, b"interrupted").unwrap();
        let _ = unmanaged_plugins(&profiles, "p1", &game);
        assert_eq!(fs::read(&evidence).unwrap(), b"interrupted");
        assert!(sync_profile_plugins(&profiles, "p1", &game).is_err());
        assert_eq!(fs::read(&evidence).unwrap(), b"interrupted");
    }

    #[cfg(unix)]
    #[test]
    fn unmanaged_selection_never_reinterprets_a_unix_filename_as_a_path() {
        let tmp = tempfile::tempdir().unwrap();
        let profiles = tmp.path().join("profiles");
        let game = tmp.path().join("game");
        ensure_profile_layout(&profiles, "p1").unwrap();
        let plugins = game.join("BepInEx/plugins");
        fs::create_dir_all(&plugins).unwrap();
        fs::write(plugins.join("..\\Outside.dll"), b"alias").unwrap();
        let outside = game.join("BepInEx/Outside.dll");
        fs::write(&outside, b"saved").unwrap();
        assert!(delete_unmanaged_plugins(
            &profiles,
            "p1",
            &game,
            &[reviewed("../Outside.dll", b"saved")]
        )
        .is_err());
        assert_eq!(fs::read(outside).unwrap(), b"saved");
    }

    #[cfg(unix)]
    #[test]
    fn quarantine_and_map_sync_refuse_redirected_roots() {
        let tmp = tempfile::tempdir().unwrap();
        let profiles = tmp.path().join("profiles");
        let game = tmp.path().join("game");
        ensure_profile_layout(&profiles, "p1").unwrap();
        let plugins = game.join("BepInEx/plugins");
        fs::create_dir_all(&plugins).unwrap();
        fs::write(plugins.join("Mod.dll"), b"keep").unwrap();
        let external = tmp.path().join("other");
        fs::create_dir(&external).unwrap();
        std::os::unix::fs::symlink(
            &external,
            game.join("BepInEx").join(UNMANAGED_QUARANTINE_DIR),
        )
        .unwrap();
        assert!(quarantine_unmanaged_plugins(
            &profiles,
            "p1",
            &game,
            &[reviewed("Mod.dll", b"keep")]
        )
        .is_err());
        assert_eq!(fs::read(plugins.join("Mod.dll")).unwrap(), b"keep");
        assert!(fs::read_dir(&external).unwrap().next().is_none());
        std::os::unix::fs::symlink(
            &external,
            profile_plugins_dir(&profiles, "p1").join(LEVELIMPOSTER_MAP_DIRECTORY),
        )
        .unwrap();
        assert!(sync_levelimposter_maps(&profiles, "p1", &game).is_err());
    }

    #[test]
    fn quarantines_only_selected_plugins_with_a_recovery_manifest() {
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path().join("game");
        let profiles = tmp.path().join("profiles");
        let game_plugins = game.join("BepInEx/plugins");
        fs::create_dir_all(game_plugins.join("Nested")).unwrap();
        fs::create_dir_all(profile_plugins_dir(&profiles, "p1")).unwrap();
        fs::write(game_plugins.join("User.dll"), b"user").unwrap();
        fs::write(game_plugins.join("Nested/Deep.dll"), b"deep").unwrap();

        let moved = quarantine_unmanaged_plugins(
            &profiles,
            "p1",
            &game,
            &[reviewed("Nested/Deep.dll", b"deep")],
        )
        .unwrap();

        assert_eq!(moved.len(), 1);
        assert_eq!(fs::read(game_plugins.join("User.dll")).unwrap(), b"user");
        assert!(!game_plugins.join("Nested/Deep.dll").exists());
        assert_eq!(
            unmanaged_plugins(&profiles, "p1", &game)
                .unwrap()
                .iter()
                .map(|plugin| plugin.path.as_str())
                .collect::<Vec<_>>(),
            vec!["User.dll"]
        );
        let quarantine = game.join("BepInEx").join(UNMANAGED_QUARANTINE_DIR);
        let batches = fs::read_dir(&quarantine)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect::<Vec<_>>();
        assert_eq!(batches.len(), 1);
        let batch = &batches[0];
        assert_eq!(
            fs::read(batch.join("plugins/Nested/Deep.dll")).unwrap(),
            b"deep"
        );
        assert!(!batch.join("plugins/User.dll").exists());
        let manifest: PluginQuarantineManifest =
            serde_json::from_slice(&fs::read(batch.join(QUARANTINE_MANIFEST)).unwrap()).unwrap();
        assert_eq!(manifest.files.len(), 1);
        assert_eq!(manifest.files[0].original_path, "Nested/Deep.dll");
        assert_eq!(manifest.files[0].sha256.len(), 64);
    }

    #[test]
    fn deletes_only_selected_unmanaged_plugins() {
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path().join("game");
        let profiles = tmp.path().join("profiles");
        let game_plugins = game.join("BepInEx/plugins");
        fs::create_dir_all(&game_plugins).unwrap();
        fs::create_dir_all(profile_plugins_dir(&profiles, "p1")).unwrap();
        fs::write(game_plugins.join("Delete.dll"), b"delete").unwrap();
        fs::write(game_plugins.join("Keep.dll"), b"keep").unwrap();

        let deleted =
            delete_unmanaged_plugins(&profiles, "p1", &game, &[reviewed("Delete.dll", b"delete")])
                .unwrap();

        assert_eq!(
            deleted
                .iter()
                .map(|plugin| plugin.path.as_str())
                .collect::<Vec<_>>(),
            vec!["Delete.dll"]
        );
        assert!(!game_plugins.join("Delete.dll").exists());
        assert_eq!(fs::read(game_plugins.join("Keep.dll")).unwrap(), b"keep");
    }

    #[test]
    fn interrupted_plugin_publication_recovers_before_ownership_classification() {
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path().join("game");
        let profiles = tmp.path().join("profiles");
        let destination = game.join("BepInEx").join("plugins");
        let profile_plugins = profile_plugins_dir(&profiles, "p1");
        fs::create_dir_all(&destination).unwrap();
        fs::create_dir_all(&profile_plugins).unwrap();
        fs::write(profile_plugins.join("New.dll"), b"new managed").unwrap();
        fs::write(destination.join("Old.dll"), b"old managed").unwrap();
        fs::write(destination.join("User.dll"), b"unmanaged").unwrap();
        fs::write(
            destination.join(MANAGED_PLUGINS_MARKER),
            br#"{"names":["Old.dll"]}"#,
        )
        .unwrap();

        let transaction = plugin_sync_transaction(&destination).unwrap();
        let stage = transaction.join(PLUGIN_SYNC_STAGE);
        fs::create_dir_all(&stage).unwrap();
        fs::write(stage.join("New.dll"), b"new managed").unwrap();
        fs::write(
            stage.join(MANAGED_PLUGINS_MARKER),
            br#"{"names":["New.dll"]}"#,
        )
        .unwrap();
        let journal = PluginSyncJournal {
            targets: vec![
                PluginSyncTarget {
                    name: "New.dll".into(),
                    old_sha256: None,
                    new_sha256: regular_file_digest(&stage.join("New.dll")).unwrap(),
                },
                PluginSyncTarget {
                    name: "Old.dll".into(),
                    old_sha256: regular_file_digest(&destination.join("Old.dll")).unwrap(),
                    new_sha256: None,
                },
                PluginSyncTarget {
                    name: MANAGED_PLUGINS_MARKER.into(),
                    old_sha256: regular_file_digest(&destination.join(MANAGED_PLUGINS_MARKER))
                        .unwrap(),
                    new_sha256: regular_file_digest(&stage.join(MANAGED_PLUGINS_MARKER)).unwrap(),
                },
            ],
        };
        write_sync_record(
            &transaction,
            PLUGIN_SYNC_JOURNAL_PENDING,
            PLUGIN_SYNC_JOURNAL,
            &serde_json::to_vec(&journal).unwrap(),
        )
        .unwrap();

        fs::rename(stage.join("New.dll"), destination.join("New.dll")).unwrap();
        assert_eq!(
            read_managed_plugins(&destination.join(MANAGED_PLUGINS_MARKER), true).unwrap(),
            HashSet::from(["old.dll".to_string()])
        );

        sync_profile_plugins(&profiles, "p1", &game).unwrap();

        assert_eq!(
            fs::read(destination.join("New.dll")).unwrap(),
            b"new managed"
        );
        assert!(!destination.join("Old.dll").exists());
        assert_eq!(
            fs::read(destination.join("User.dll")).unwrap(),
            b"unmanaged"
        );
        assert_eq!(
            read_managed_plugins(&destination.join(MANAGED_PLUGINS_MARKER), true).unwrap(),
            HashSet::from(["new.dll".to_string()])
        );
        assert!(!transaction.exists());
    }

    #[test]
    fn failed_plugin_commit_keeps_retryable_journal_state() {
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path().join("game");
        let profiles = tmp.path().join("profiles");
        let destination = game.join("BepInEx").join("plugins");
        let profile_plugins = profile_plugins_dir(&profiles, "p1");
        fs::create_dir_all(&destination).unwrap();
        fs::create_dir_all(&profile_plugins).unwrap();
        fs::write(profile_plugins.join("Managed.dll"), b"new managed").unwrap();
        fs::write(destination.join("Managed.dll"), b"old managed").unwrap();
        fs::write(destination.join("User.dll"), b"unmanaged").unwrap();
        fs::write(
            destination.join(MANAGED_PLUGINS_MARKER),
            br#"{"names":["Managed.dll"]}"#,
        )
        .unwrap();

        let transaction = plugin_sync_transaction(&destination).unwrap();
        let stage = transaction.join(PLUGIN_SYNC_STAGE);
        let backup = transaction.join(PLUGIN_SYNC_BACKUP);
        fs::create_dir_all(&stage).unwrap();
        fs::write(stage.join("Managed.dll"), b"new managed").unwrap();
        fs::write(
            stage.join(MANAGED_PLUGINS_MARKER),
            br#"{"names":["Managed.dll"]}"#,
        )
        .unwrap();
        let journal = PluginSyncJournal {
            targets: vec![
                PluginSyncTarget {
                    name: "Managed.dll".into(),
                    old_sha256: regular_file_digest(&destination.join("Managed.dll")).unwrap(),
                    new_sha256: regular_file_digest(&stage.join("Managed.dll")).unwrap(),
                },
                PluginSyncTarget {
                    name: MANAGED_PLUGINS_MARKER.into(),
                    old_sha256: regular_file_digest(&destination.join(MANAGED_PLUGINS_MARKER))
                        .unwrap(),
                    new_sha256: regular_file_digest(&stage.join(MANAGED_PLUGINS_MARKER)).unwrap(),
                },
            ],
        };
        write_sync_record(
            &transaction,
            PLUGIN_SYNC_JOURNAL_PENDING,
            PLUGIN_SYNC_JOURNAL,
            &serde_json::to_vec(&journal).unwrap(),
        )
        .unwrap();
        let targets = [
            PathBuf::from("Managed.dll"),
            PathBuf::from(MANAGED_PLUGINS_MARKER),
        ];
        let mut rename_count = 0;

        let error = commit_staged_files_with_sentinel_impl(
            &stage,
            &destination,
            &backup,
            &targets,
            &[PathBuf::new()],
            CommitPolicy {
                sentinel: None,
                cleanup_backup: false,
            },
            |source, target| {
                rename_count += 1;
                if rename_count == 4 {
                    Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "injected marker rename failure",
                    ))
                } else {
                    fs::rename(source, target)
                }
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);

        assert!(transaction.join(PLUGIN_SYNC_JOURNAL).is_file());
        assert!(!backup.exists());
        for target in &journal.targets {
            assert_eq!(
                regular_file_digest(&destination.join(&target.name)).unwrap(),
                target.old_sha256,
                "rollback must restore the journal's old destination state for {}",
                target.name
            );
            assert_eq!(
                regular_file_digest(&stage.join(&target.name)).unwrap(),
                target.new_sha256,
                "rollback must return the journal's new bytes to stage for {}",
                target.name
            );
        }
        assert_eq!(
            fs::read(destination.join("User.dll")).unwrap(),
            b"unmanaged"
        );

        sync_profile_plugins(&profiles, "p1", &game).unwrap();

        assert_eq!(
            fs::read(destination.join("Managed.dll")).unwrap(),
            b"new managed"
        );
        assert_eq!(
            fs::read(destination.join("User.dll")).unwrap(),
            b"unmanaged"
        );
        assert_eq!(
            read_managed_plugins(&destination.join(MANAGED_PLUGINS_MARKER), true).unwrap(),
            HashSet::from(["managed.dll".to_string()])
        );
        assert!(!transaction.exists());
    }

    #[test]
    fn interrupted_plugin_recovery_refuses_ambiguous_new_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let destination = tmp.path().join("game").join("BepInEx").join("plugins");
        fs::create_dir_all(&destination).unwrap();
        fs::write(destination.join("User.dll"), b"unmanaged").unwrap();
        fs::write(destination.join(MANAGED_PLUGINS_MARKER), br#"{"names":[]}"#).unwrap();

        let transaction = plugin_sync_transaction(&destination).unwrap();
        let stage = transaction.join(PLUGIN_SYNC_STAGE);
        fs::create_dir_all(&stage).unwrap();
        fs::write(stage.join("New.dll"), b"expected new").unwrap();
        fs::write(
            stage.join(MANAGED_PLUGINS_MARKER),
            br#"{"names":["New.dll"]}"#,
        )
        .unwrap();
        let journal = PluginSyncJournal {
            targets: vec![
                PluginSyncTarget {
                    name: "New.dll".into(),
                    old_sha256: None,
                    new_sha256: regular_file_digest(&stage.join("New.dll")).unwrap(),
                },
                PluginSyncTarget {
                    name: MANAGED_PLUGINS_MARKER.into(),
                    old_sha256: regular_file_digest(&destination.join(MANAGED_PLUGINS_MARKER))
                        .unwrap(),
                    new_sha256: regular_file_digest(&stage.join(MANAGED_PLUGINS_MARKER)).unwrap(),
                },
            ],
        };
        write_sync_record(
            &transaction,
            PLUGIN_SYNC_JOURNAL_PENDING,
            PLUGIN_SYNC_JOURNAL,
            &serde_json::to_vec(&journal).unwrap(),
        )
        .unwrap();
        fs::rename(stage.join("New.dll"), destination.join("New.dll")).unwrap();
        fs::write(destination.join("New.dll"), b"externally changed").unwrap();

        let error = recover_interrupted_plugin_sync(&destination).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(
            fs::read(destination.join("New.dll")).unwrap(),
            b"externally changed"
        );
        assert_eq!(
            fs::read(destination.join("User.dll")).unwrap(),
            b"unmanaged"
        );
        assert!(transaction.exists());
    }

    #[test]
    fn partial_pack_cache_is_not_accepted() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path().join("cache");
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("winhttp.dll"), b"partial").unwrap();
        assert!(locate_pack_root(&cache).is_none());
    }
    #[test]
    fn failed_whole_cache_publication_restores_the_old_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path().join("cache");
        publish_pack_cache(&make_pack_zip(b"old"), &cache).unwrap();
        let mut rename_count = 0;

        let error = publish_pack_cache_with(&make_pack_zip(b"new"), &cache, |source, target| {
            rename_count += 1;
            if rename_count == 2 {
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "injected cache publication failure",
                ))
            } else {
                fs::rename(source, target)
            }
        })
        .unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        let root = locate_pack_root(&cache).unwrap();
        for relative in [
            "winhttp.dll",
            "doorstop_config.ini",
            "dotnet/coreclr.dll",
            "BepInEx/core/BepInEx.Unity.IL2CPP.dll",
        ] {
            assert_eq!(fs::read(root.join(relative)).unwrap(), b"old");
        }
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    #[test]
    fn concurrent_cache_publishers_are_serialized() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use std::thread;
        use std::time::Duration;

        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path().join("cache");
        publish_pack_cache(&make_pack_zip(b"old"), &cache).unwrap();
        let active_renames = Arc::new(AtomicUsize::new(0));
        let max_active_renames = Arc::new(AtomicUsize::new(0));
        let mut publishers = Vec::new();
        for generation in [&b"first"[..], &b"second"[..]] {
            let cache = cache.clone();
            let bytes = make_pack_zip(generation);
            let active = Arc::clone(&active_renames);
            let maximum = Arc::clone(&max_active_renames);
            publishers.push(thread::spawn(move || {
                publish_pack_cache_with(&bytes, &cache, |source, target| {
                    let concurrent = active.fetch_add(1, Ordering::SeqCst) + 1;
                    maximum.fetch_max(concurrent, Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(5));
                    let result = fs::rename(source, target);
                    active.fetch_sub(1, Ordering::SeqCst);
                    result
                })
                .unwrap();
            }));
        }
        for publisher in publishers {
            publisher.join().unwrap();
        }

        assert_eq!(max_active_renames.load(Ordering::SeqCst), 1);
        let root = locate_pack_root(&cache).unwrap();
        let proxy = fs::read(root.join("winhttp.dll")).unwrap();
        assert!(proxy.as_slice() == b"first" || proxy.as_slice() == b"second");
        for relative in [
            "doorstop_config.ini",
            "dotnet/coreclr.dll",
            "BepInEx/core/BepInEx.Unity.IL2CPP.dll",
        ] {
            assert_eq!(fs::read(root.join(relative)).unwrap(), proxy);
        }
    }

    #[test]
    fn sync_adopts_an_identical_unmanaged_plugin() {
        let tmp = tempfile::tempdir().unwrap();
        let game_plugins = tmp.path().join("game/BepInEx/plugins");
        let profile_plugins = tmp.path().join("profiles/p1/BepInEx/plugins");
        fs::create_dir_all(&game_plugins).unwrap();
        fs::create_dir_all(&profile_plugins).unwrap();
        fs::write(game_plugins.join("Reactor.dll"), b"same reactor").unwrap();
        fs::write(profile_plugins.join("Reactor.dll"), b"same reactor").unwrap();

        sync_profile_plugins(&tmp.path().join("profiles"), "p1", &tmp.path().join("game")).unwrap();

        assert_eq!(
            read_managed_plugins(&game_plugins.join(MANAGED_PLUGINS_MARKER), true).unwrap(),
            HashSet::from(["reactor.dll".to_string()])
        );
        assert_eq!(
            fs::read(game_plugins.join("Reactor.dll")).unwrap(),
            b"same reactor"
        );
    }

    #[test]
    fn package_shadowed_dependencies_resume_after_package_removal() {
        let tmp = tempfile::tempdir().unwrap();
        let profiles = tmp.path().join("profiles");
        let game = tmp.path().join("game");
        let game_plugins = game.join("BepInEx/plugins");
        let profile_plugins = profiles.join("p1/BepInEx/plugins");
        fs::create_dir_all(&game_plugins).unwrap();
        fs::create_dir_all(&profile_plugins).unwrap();
        fs::write(game_plugins.join("MiraAPI.dll"), b"town of us mira").unwrap();
        fs::write(profile_plugins.join("MiraAPI.dll"), b"standalone mira").unwrap();
        fs::write(profile_plugins.join("Other.dll"), b"other").unwrap();
        fs::write(
            game_plugins.join(MANAGED_PLUGINS_MARKER),
            serde_json::to_vec(&ManagedPlugins {
                names: vec!["MiraAPI.dll".into()],
                sha256: None,
            })
            .unwrap(),
        )
        .unwrap();

        sync_profile_plugins_shadowing(&profiles, "p1", &game, &["MiraAPI.dll".to_string()])
            .unwrap();

        assert_eq!(
            fs::read(game_plugins.join("MiraAPI.dll")).unwrap(),
            b"town of us mira"
        );
        assert_eq!(fs::read(game_plugins.join("Other.dll")).unwrap(), b"other");
        assert_eq!(
            read_managed_plugins(&game_plugins.join(MANAGED_PLUGINS_MARKER), true).unwrap(),
            HashSet::from(["other.dll".to_string()])
        );

        fs::remove_file(game_plugins.join("MiraAPI.dll")).unwrap();
        sync_profile_plugins(&profiles, "p1", &game).unwrap();
        assert_eq!(
            fs::read(game_plugins.join("MiraAPI.dll")).unwrap(),
            b"standalone mira"
        );
    }

    #[test]
    fn failed_sync_collision_preserves_game_plugins() {
        let tmp = tempfile::tempdir().unwrap();
        let game_plugins = tmp.path().join("game/BepInEx/plugins");
        let profile_plugins = tmp.path().join("profiles/p1/BepInEx/plugins");
        fs::create_dir_all(&game_plugins).unwrap();
        fs::create_dir_all(&profile_plugins).unwrap();
        fs::write(game_plugins.join("Same.dll"), b"unmanaged").unwrap();
        fs::write(profile_plugins.join("Same.dll"), b"managed").unwrap();

        assert!(
            sync_profile_plugins(&tmp.path().join("profiles"), "p1", &tmp.path().join("game"),)
                .is_err()
        );
        assert_eq!(
            fs::read(game_plugins.join("Same.dll")).unwrap(),
            b"unmanaged"
        );
    }

    #[test]
    fn disappearing_staged_replacement_is_not_a_successful_removal() {
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path().join("game");
        let stage = tmp.path().join("stage");
        let backup = tmp.path().join("backup");
        fs::create_dir(&game).unwrap();
        fs::create_dir(&stage).unwrap();
        let live = game.join("Mod.dll");
        let staged = stage.join("Mod.dll");
        fs::write(&live, b"good").unwrap();
        fs::write(&staged, b"new").unwrap();
        let result = commit_staged_files_with(
            &stage,
            &game,
            &backup,
            &[PathBuf::from("Mod.dll")],
            &[],
            |from, to| {
                fs::rename(from, to)?;
                if from == live {
                    fs::remove_file(&staged)?;
                }
                Ok(())
            },
        );
        assert!(result.is_err());
        assert_eq!(fs::read(live).unwrap(), b"good");
    }

    #[test]
    fn loader_commit_hides_and_restores_the_old_completion_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let destination = tmp.path().join("game");
        let stage = tmp.path().join("loader-stage");
        let backup = tmp.path().join("loader-old");
        make_pack(&destination);
        fs::create_dir_all(stage.join("BepInEx")).unwrap();
        fs::write(destination.join("winhttp.dll"), b"old proxy").unwrap();
        fs::write(
            destination
                .join("BepInEx")
                .join("core")
                .join(IL2CPP_PRELOADER),
            b"old preloader",
        )
        .unwrap();
        fs::write(
            destination.join("BepInEx").join(LOADER_MARKER),
            b"old version",
        )
        .unwrap();
        fs::write(stage.join("winhttp.dll"), b"new proxy").unwrap();
        fs::write(stage.join("BepInEx").join(LOADER_MARKER), b"new version").unwrap();
        assert!(has_loader(&destination));
        let marker_relative = PathBuf::from("BepInEx").join(LOADER_MARKER);
        let targets = [PathBuf::from("winhttp.dll"), marker_relative.clone()];
        let mut rename_count = 0;

        let error = commit_staged_files_with_sentinel(
            &stage,
            &destination,
            &backup,
            &targets,
            &[PathBuf::new(), PathBuf::from("BepInEx")],
            Some(&marker_relative),
            |source, target| {
                rename_count += 1;
                if rename_count > 1 {
                    assert!(
                        !has_loader(&destination),
                        "the completion marker must stay absent during commit"
                    );
                }
                if rename_count == 4 {
                    Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "injected loader commit failure",
                    ))
                } else {
                    fs::rename(source, target)
                }
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        fs::remove_dir_all(&stage).unwrap();

        assert_eq!(
            fs::read(destination.join("winhttp.dll")).unwrap(),
            b"old proxy"
        );
        assert_eq!(
            fs::read(destination.join("BepInEx").join(LOADER_MARKER)).unwrap(),
            b"old version"
        );
        assert!(has_loader(&destination));
        assert!(!backup.exists());
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    #[test]
    fn incomplete_plugin_rollback_preserves_all_file_evidence() {
        let tmp = tempfile::tempdir().unwrap();
        let destination = tmp.path().join("plugins");
        let stage = tmp.path().join("sync-stage");
        let backup = tmp.path().join("sync-old");
        fs::create_dir_all(&destination).unwrap();
        fs::create_dir_all(&stage).unwrap();
        fs::create_dir_all(&backup).unwrap();
        fs::write(destination.join("Managed.dll"), b"installed new").unwrap();
        fs::write(stage.join("Managed.dll"), b"ambiguous staged bytes").unwrap();
        fs::write(backup.join("Managed.dll"), b"old managed").unwrap();
        let targets = [PathBuf::from("Managed.dll")];

        let error =
            rollback_targets(&stage, &destination, &backup, &targets, &targets, &[]).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(
            fs::read(destination.join("Managed.dll")).unwrap(),
            b"installed new"
        );
        assert_eq!(
            fs::read(stage.join("Managed.dll")).unwrap(),
            b"ambiguous staged bytes"
        );
        assert_eq!(
            fs::read(backup.join("Managed.dll")).unwrap(),
            b"old managed"
        );
    }

    #[test]
    fn failed_plugin_commit_restores_managed_and_marker_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let destination = tmp.path().join("plugins");
        let stage = tmp.path().join("sync-stage");
        let backup = tmp.path().join("sync-old");
        fs::create_dir_all(&destination).unwrap();
        fs::create_dir_all(&stage).unwrap();
        fs::write(destination.join("Managed.dll"), b"old managed").unwrap();
        fs::write(destination.join("User.dll"), b"unmanaged").unwrap();
        fs::write(
            destination.join(MANAGED_PLUGINS_MARKER),
            br#"{"names":["Managed.dll"]}"#,
        )
        .unwrap();
        fs::write(stage.join("Managed.dll"), b"new managed").unwrap();
        fs::write(
            stage.join(MANAGED_PLUGINS_MARKER),
            br#"{"names":["Managed.dll"]}"#,
        )
        .unwrap();
        let targets = [
            PathBuf::from("Managed.dll"),
            PathBuf::from(MANAGED_PLUGINS_MARKER),
        ];
        let mut rename_count = 0;

        let error = commit_staged_files_with(
            &stage,
            &destination,
            &backup,
            &targets,
            &[PathBuf::new()],
            |source, target| {
                rename_count += 1;
                if rename_count == 4 {
                    Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "injected plugin commit failure",
                    ))
                } else {
                    fs::rename(source, target)
                }
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        fs::remove_dir_all(&stage).unwrap();

        assert_eq!(
            fs::read(destination.join("Managed.dll")).unwrap(),
            b"old managed"
        );
        assert_eq!(
            fs::read(destination.join(MANAGED_PLUGINS_MARKER)).unwrap(),
            br#"{"names":["Managed.dll"]}"#
        );
        assert_eq!(
            fs::read(destination.join("User.dll")).unwrap(),
            b"unmanaged"
        );
        assert!(!backup.exists());
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }
    #[test]
    fn sync_rejects_too_many_plugins_before_creating_a_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let profiles = tmp.path().join("profiles");
        let game = tmp.path().join("game");
        let plugins = profile_plugins_dir(&profiles, "p1");
        fs::create_dir_all(&plugins).unwrap();
        for index in 0..=MAX_MANAGED_PLUGINS {
            fs::write(plugins.join(format!("Plugin{index:04}.dll")), b"x").unwrap();
        }

        let error = sync_profile_plugins(&profiles, "p1", &game).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(!game
            .join("BepInEx")
            .join("plugins")
            .join(MANAGED_PLUGINS_MARKER)
            .exists());
    }

    #[test]
    fn sync_rejects_per_file_and_aggregate_plugin_size_limits_before_staging() {
        for aggregate in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let profiles = tmp.path().join("profiles");
            let game = tmp.path().join("game");
            let plugins = profile_plugins_dir(&profiles, "p1");
            fs::create_dir_all(&plugins).unwrap();
            if aggregate {
                for index in 0..3 {
                    let file = File::create(plugins.join(format!("Large{index}.dll"))).unwrap();
                    file.set_len(MAX_MANAGED_PLUGIN_BYTES).unwrap();
                }
            } else {
                let file = File::create(plugins.join("TooLarge.dll")).unwrap();
                file.set_len(MAX_MANAGED_PLUGIN_BYTES + 1).unwrap();
            }

            let error = sync_profile_plugins(&profiles, "p1", &game).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert!(!game.join("BepInEx").join("plugins").exists());
        }
    }

    #[test]
    fn bounded_plugin_copy_rejects_a_changed_source_length() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("Source.dll");
        let destination = tmp.path().join("Staged.dll");
        fs::write(&source, b"grew").unwrap();

        let error = copy_bounded_profile_dll(&source, &destination, 3).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn invalid_loader_pack_keeps_existing_loader_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path().join("game");
        let pack = tmp.path().join("bad-pack");
        fs::create_dir_all(&game).unwrap();
        fs::create_dir_all(&pack).unwrap();
        fs::write(game.join("winhttp.dll"), b"old").unwrap();
        fs::write(pack.join("winhttp.dll"), b"new").unwrap();

        assert!(install_pack(&pack, &game, "be.bad").is_err());
        assert_eq!(fs::read(game.join("winhttp.dll")).unwrap(), b"old");
    }

    #[test]
    fn is_outdated_compares_build_ids_and_replaces_incomparable_sources() {
        assert!(is_outdated(Some("be.764"), "be.770"));
        assert!(!is_outdated(Some("be.770"), "be.764"));
        assert!(!is_outdated(Some("be.764"), "be.764"));
        assert!(is_outdated(Some("1.2.3"), "1.3.0"));
        assert!(!is_outdated(Some("1.3.0"), "1.2.3"));
        assert!(!is_outdated(Some("pinned"), "pinned"));
        assert!(is_outdated(Some("pinned-old"), "pinned-new"));
        assert!(is_outdated(Some("pinned"), "au-2026-07"));
        assert!(is_outdated(Some("au-2026-06"), "au-2026-07"));
        assert!(is_outdated(Some("be.770"), "au-2026-07"));
        assert!(is_outdated(Some("1.3.0"), "be.770"));
        assert!(is_outdated(None, "be.764"));
    }
}
