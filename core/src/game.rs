//! GameLocator: detect Among Us installs across stores and map store -> architecture.
//!
//! The pure parsers (`parse_libraryfolders`, `parse_acf_installdir`,
//! `parse_epic_manifest`) are unit-tested against fixture strings. The
//! filesystem locators take explicit roots so they can be tested with temp dirs.

use crate::types::{Arch, Runtime, Store};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) mod metalsharp;

/// Steam application id for Among Us.
pub const STEAM_APP_ID: &str = "945360";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SteamClient {
    Native,
    Flatpak,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SteamRoot {
    pub path: PathBuf,
    pub client: SteamClient,
}

pub(crate) struct SteamRegistration<'a> {
    pub root: &'a SteamRoot,
    pub libraries: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameInstall {
    pub path: PathBuf,
    pub store: Store,
    pub arch: Arch,
    pub runtime: Runtime,
    pub build: Option<String>,
    pub writable: bool,
}

/// Architecture used by current store builds (Steam/itch = x86, Epic/MS Store = x64).
pub fn arch_for_store(store: Store) -> Arch {
    match store {
        Store::Epic | Store::Msstore => Arch::X64,
        _ => Arch::X86,
    }
}

pub fn exe_arch(exe: &Path) -> Option<Arch> {
    use std::io::{Read, Seek, SeekFrom};
    crate::profile::reject_reparse(exe).ok()?;
    if !exe.is_file() {
        return None;
    }
    let mut file = fs::File::open(exe).ok()?;
    let mut dos = [0; 64];
    file.read_exact(&mut dos).ok()?;
    let offset = u32::from_le_bytes(dos[60..64].try_into().ok()?);
    if &dos[..2] != b"MZ" || offset < 64 {
        return None;
    }
    file.seek(SeekFrom::Start(u64::from(offset))).ok()?;
    let mut header = [0; 6];
    file.read_exact(&mut header).ok()?;
    if &header[..4] != b"PE\0\0" {
        return None;
    }
    match u16::from_le_bytes([header[4], header[5]]) {
        0x014c => Some(Arch::X86),
        0x8664 => Some(Arch::X64),
        _ => None,
    }
}

/// Read the Unity player version embedded in `globalgamemanagers`. Among Us
/// publishes calendar-style versions (for example `2026.3.31`), while the same
/// file also contains the older Unity engine version. Selecting the greatest
/// valid date tuple reliably distinguishes the game build without launching it.
pub fn detect_build(game_dir: &Path) -> Option<String> {
    use std::io::Read;

    const MAX_METADATA_BYTES: u64 = 16 * 1024 * 1024;
    let path = game_dir.join("Among Us_Data").join("globalgamemanagers");
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(MAX_METADATA_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let pattern = regex::Regex::new(r"\b(20\d{2})\.(\d{1,2})\.(\d{1,2})(?:\.[0-9A-Za-z-]+)?\b")
        .expect("static build regex");
    pattern
        .captures_iter(&text)
        .filter_map(|capture| {
            let year = capture[1].parse::<u16>().ok()?;
            let month = capture[2].parse::<u8>().ok()?;
            let day = capture[3].parse::<u8>().ok()?;
            if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
                return None;
            }
            Some(((year, month, day), capture[0].to_string()))
        })
        .max_by_key(|(date, _)| *date)
        .map(|(_, version)| version)
}

pub fn is_writable_game_dir(game_dir: &Path) -> bool {
    fs::symlink_metadata(game_dir)
        .is_ok_and(|metadata| metadata.is_dir() && !metadata.permissions().readonly())
}

pub fn probe_managed_workspace(game_dir: &Path) -> bool {
    if crate::profile::reject_reparse(game_dir).is_err() {
        return false;
    }
    let probe = game_dir.join(format!(".perfectsync-write-test-{}", std::process::id()));
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(file) => {
            drop(file);
            fs::remove_file(probe).is_ok()
        }
        Err(_) => false,
    }
}

fn make_install(path: PathBuf, store: Store, runtime: Runtime) -> Option<GameInstall> {
    path.to_str()?;
    crate::profile::reject_reparse(&path).ok()?;
    let arch = exe_arch(&path.join(crate::process::GAME_EXE))?;
    let build = detect_build(&path);
    let writable = is_writable_game_dir(&path);
    Some(GameInstall {
        path,
        store,
        arch,
        runtime,
        build,
        writable,
    })
}

/// Native on Windows, Proton on Linux, and Wine on other hosts.
fn steam_runtime() -> Runtime {
    if cfg!(target_os = "windows") {
        Runtime::Native
    } else if cfg!(target_os = "linux") {
        Runtime::Proton
    } else {
        Runtime::Wine
    }
}

fn unescape_vdf(s: &str) -> String {
    s.replace("\\\\", "\\")
}

/// Extract every library `path` from a Steam `libraryfolders.vdf`.
pub fn parse_libraryfolders(vdf: &str) -> Vec<PathBuf> {
    static PATH: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r#"(?i)"path"\s*"([^"]*)""#).unwrap());
    PATH.captures_iter(vdf)
        .map(|c| PathBuf::from(unescape_vdf(&c[1])))
        .collect()
}

/// Extract the `installdir` from a Steam `appmanifest_*.acf`.
pub fn parse_acf_installdir(acf: &str) -> Option<String> {
    static INSTALL_DIR: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r#"(?i)"installdir"\s*"([^"]*)""#).unwrap());
    let mut names = INSTALL_DIR.captures_iter(acf);
    let name = unescape_vdf(&names.next()?[1]);
    if names.next().is_some()
        || name.is_empty()
        || name.ends_with(['.', ' '])
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
    {
        return None;
    }
    Some(name)
}

pub(crate) fn same_path(left: &Path, right: &Path) -> bool {
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ if cfg!(windows) => normalized_path(left) == normalized_path(right),
        _ => left == right,
    }
}

fn normalized_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").to_lowercase()
}

fn push_unique_path(paths: &mut Vec<PathBuf>, candidate: PathBuf) {
    if !paths.iter().any(|existing| same_path(existing, &candidate)) {
        paths.push(candidate);
    }
}

pub(crate) fn steamapps(library: &Path) -> PathBuf {
    let apps = library.join("steamapps");
    if !apps.is_dir() && library.join("SteamApps").is_dir() {
        library.join("SteamApps")
    } else {
        apps
    }
}

fn absolute_steam_path(path: &Path) -> bool {
    path.is_absolute()
        && !path
            .components()
            .any(|part| part == std::path::Component::ParentDir)
}

fn steam_library_roots(steam_root: &Path) -> Option<Vec<PathBuf>> {
    let root = if cfg!(unix)
        && (steam_root.ends_with(".steam/steam") || steam_root.ends_with(".steam/root"))
    {
        fs::canonicalize(steam_root).ok()?
    } else {
        steam_root.to_path_buf()
    };
    let apps = steamapps(&root);
    let folders = apps.join("libraryfolders.vdf");
    crate::profile::reject_reparse(&apps).ok()?;
    crate::profile::reject_reparse(&folders).ok()?;
    let vdf = fs::read_to_string(folders).ok()?;
    let mut libraries = vec![root];
    for library in parse_libraryfolders(&vdf) {
        if absolute_steam_path(&library)
            && crate::profile::reject_reparse(&library).is_ok()
            && crate::profile::reject_reparse(&steamapps(&library)).is_ok()
        {
            push_unique_path(&mut libraries, library);
        }
    }
    Some(libraries)
}

fn registered_game(library: &Path) -> Option<PathBuf> {
    let apps = steamapps(library);
    let common = apps.join("common");
    let acf = apps.join(format!("appmanifest_{STEAM_APP_ID}.acf"));
    for directory in [library, &apps, &common, &acf] {
        crate::profile::reject_reparse(directory).ok()?;
    }
    let game = common.join(parse_acf_installdir(&fs::read_to_string(acf).ok()?)?);
    crate::profile::reject_reparse(&game).ok()?;
    Some(game)
}

/// Locate every registered Among Us install reachable from one Steam root.
pub fn locate_steam_all(steam_root: &Path) -> Vec<GameInstall> {
    let Some(libraries) = steam_library_roots(steam_root) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for game in libraries
        .iter()
        .filter_map(|library| registered_game(library))
    {
        if game.join(crate::process::GAME_EXE).is_file()
            && !found
                .iter()
                .any(|install: &GameInstall| same_path(&install.path, &game))
        {
            if let Some(install) = make_install(game, Store::Steam, steam_runtime()) {
                found.push(install);
            }
        }
    }
    found
}

/// Locate the first registered install within one Steam root.
pub fn locate_steam(steam_root: &Path) -> Option<GameInstall> {
    locate_steam_all(steam_root).into_iter().next()
}

#[derive(serde::Deserialize)]
struct EpicManifest {
    #[serde(rename = "InstallLocation")]
    install_location: String,
    #[serde(rename = "DisplayName", default)]
    display_name: String,
}

/// Parse an Epic `.item` manifest, returning its install location if it is Among Us.
pub fn parse_epic_manifest(json: &str) -> Option<PathBuf> {
    let m: EpicManifest = serde_json::from_str(json).ok()?;
    if m.display_name.to_lowercase().contains("among us") {
        Some(PathBuf::from(m.install_location))
    } else {
        None
    }
}

/// Scan an Epic manifests directory (`.item` files) for an Among Us install.
pub fn locate_epic(manifests_dir: &Path) -> Option<GameInstall> {
    let entries = fs::read_dir(manifests_dir).ok()?;
    for entry in entries.flatten() {
        if entry.path().extension().and_then(|e| e.to_str()) != Some("item") {
            continue;
        }
        if let Ok(text) = fs::read_to_string(entry.path()) {
            if let Some(loc) = parse_epic_manifest(&text) {
                if loc.is_absolute() {
                    if let Some(install) = make_install(loc, Store::Epic, Runtime::Native) {
                        return Some(install);
                    }
                }
            }
        }
    }
    None
}

/// Extract Gaming Services `InstallLocation` values from `reg query` output.
/// This parser is deliberately indifferent to localized key names and spacing.
pub fn parse_msstore_install_locations(output: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for line in output.lines() {
        let Some((_, value)) = line.split_once("REG_SZ") else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        push_unique_path(&mut paths, PathBuf::from(value));
    }
    paths
}

#[cfg(windows)]
fn locate_msstore_all() -> Vec<GameInstall> {
    const ROOT: &str = r"HKLM\SOFTWARE\Microsoft\GamingServices\PackageRepository\Root";
    let Ok(output) = crate::process::command("reg")
        .args(["query", ROOT, "/s", "/v", "InstallLocation"])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut found = Vec::new();
    for registered in parse_msstore_install_locations(&text) {
        let Some(game_dir) = find_exe_dir(&registered, 3) else {
            continue;
        };
        if let Some(install) = make_install(game_dir, Store::Msstore, Runtime::Native) {
            push_unique_install(&mut found, install);
        }
    }
    found
}

#[cfg(not(windows))]
fn locate_msstore_all() -> Vec<GameInstall> {
    Vec::new()
}

fn linux_steam_root(candidate: &Path) -> Option<SteamRoot> {
    if !absolute_steam_path(candidate) {
        return None;
    }
    let path = candidate.canonicalize().ok()?;
    let flatpak = |p: &Path| p.iter().any(|part| part == "com.valvesoftware.Steam");
    let client = if flatpak(candidate) || flatpak(&path) {
        SteamClient::Flatpak
    } else {
        SteamClient::Native
    };
    Some(SteamRoot { path, client })
}

pub(crate) fn linux_steam_roots() -> Vec<SteamRoot> {
    let explicit = std::env::var_os("STEAM_COMPAT_CLIENT_INSTALL_PATH").map(PathBuf::from);
    let installed = home_dir().into_iter().flat_map(|home| {
        [
            ".steam/steam",
            ".steam/root",
            ".local/share/Steam",
            ".var/app/com.valvesoftware.Steam/data/Steam",
        ]
        .into_iter()
        .map(move |directory| home.join(directory))
    });
    let mut roots = Vec::new();
    for candidate in explicit.into_iter().chain(installed) {
        let Some(root) = linux_steam_root(&candidate) else {
            continue;
        };
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    roots
}

/// Candidate Steam roots for the current host, retaining whether each belongs
/// to the native client or its Flatpak sandbox.
fn steam_roots() -> Vec<SteamRoot> {
    if cfg!(target_os = "linux") {
        return linux_steam_roots();
    }
    let mut roots = Vec::new();
    let mut push = |path: PathBuf, client: SteamClient| {
        if !roots
            .iter()
            .any(|root: &SteamRoot| root.client == client && same_path(&root.path, &path))
        {
            roots.push(SteamRoot { path, client });
        }
    };
    if cfg!(windows) {
        // Registry: HKCU\Software\Valve\Steam\SteamPath
        if let Ok(out) = crate::process::command("reg")
            .args(["query", r"HKCU\Software\Valve\Steam", "/v", "SteamPath"])
            .output()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(line) = text.lines().find(|line| line.contains("SteamPath")) {
                if let Some(path) = line.split("REG_SZ").nth(1) {
                    push(PathBuf::from(path.trim()), SteamClient::Native);
                }
            }
        }
        for path in [r"C:\Program Files (x86)\Steam", r"C:\Program Files\Steam"] {
            push(PathBuf::from(path), SteamClient::Native);
        }
    } else if cfg!(target_os = "macos") {
        if let Some(home) = home_dir() {
            push(
                home.join("Library/Application Support/Steam"),
                SteamClient::Native,
            );
        }
    }
    roots
}

fn steam_installs_from_roots(roots: &[SteamRoot]) -> Vec<(GameInstall, SteamClient)> {
    let mut found = Vec::new();
    for root in roots {
        for install in locate_steam_all(&root.path) {
            if !found
                .iter()
                .any(|(existing, client): &(GameInstall, SteamClient)| {
                    *client == root.client && same_path(&existing.path, &install.path)
                })
            {
                found.push((install, root.client));
            }
        }
    }
    found
}

fn steam_installs() -> Vec<(GameInstall, SteamClient)> {
    steam_installs_from_roots(&steam_roots())
}

#[cfg(test)]
fn steam_client_for_install_from(
    installs: &[(GameInstall, SteamClient)],
    game_dir: &Path,
) -> Option<SteamClient> {
    let mut client = None;
    for (install, candidate) in installs {
        if !same_path(&install.path, game_dir) {
            continue;
        }
        match client {
            None => client = Some(*candidate),
            Some(existing) if existing == *candidate => {}
            Some(_) => return None,
        }
    }
    client
}

pub(crate) fn steam_registration<'a>(
    roots: &'a [SteamRoot],
    game_dir: &Path,
    saved: Option<&'a SteamRoot>,
) -> Result<Option<SteamRegistration<'a>>, String> {
    if !absolute_steam_path(game_dir) {
        return Ok(None);
    }
    let restored = saved.filter(|root| {
        !roots.contains(root) && linux_steam_root(&root.path).as_ref() == Some(*root)
    });
    let mut registration: Option<SteamRegistration<'a>> = None;
    let mut offline = None;
    for root in roots.iter().chain(restored) {
        let Some(libraries) = steam_library_roots(&root.path) else {
            continue;
        };
        let mut registered = false;
        let mut other_registration = false;
        let mut other_install = false;
        for path in libraries
            .iter()
            .filter_map(|library| registered_game(library))
        {
            if same_path(&path, game_dir) {
                registered = true;
            } else {
                other_registration = true;
                other_install |= path.join(crate::process::GAME_EXE).is_file();
            }
        }
        if !registered {
            if saved == Some(root) && matches!(game_dir.try_exists(), Ok(false)) {
                if other_registration {
                    return Err("The saved Steam client now registers a different Among Us installation. Reconnect the original library or select the new installation.".into());
                }
                if restored.is_none() {
                    offline = Some(SteamRegistration { root, libraries });
                }
            }
            continue;
        }
        if other_install {
            return Err("This Steam client registers multiple Among Us installations. Keep only the intended installation in Steam before selecting its Proton prefix.".into());
        }
        if let Some(existing) = &registration {
            if existing.root.client == root.client && same_path(&existing.root.path, &root.path) {
                continue;
            }
            return Err("More than one Steam client registers this Among Us folder. Use a library registered with only the intended client, then select it again.".into());
        }
        registration = Some(SteamRegistration { root, libraries });
    }
    if let (Some(selected), Some(current)) = (saved, &registration) {
        if selected != current.root {
            return Err("The Steam client for this installation changed. Select the original Among Us folder again.".into());
        }
    }
    Ok(registration.or(offline))
}

#[cfg(test)]
fn native_steam_client_for_install_from(roots: &[SteamRoot], game_dir: &Path) -> Option<PathBuf> {
    let root = steam_registration(roots, game_dir, None).ok()??.root;
    if root.client != SteamClient::Native {
        return None;
    }
    let name = if cfg!(windows) { "steam.exe" } else { "steam" };
    let client = root.path.join(name);
    client.is_file().then_some(client)
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// Depth-limited search for the dir holding `Among Us.exe`, skipping noisy
/// system trees so scanning a Wine `drive_c` stays cheap.
fn find_exe_dir(root: &Path, depth: usize) -> Option<PathBuf> {
    crate::profile::reject_reparse(root).ok()?;
    if root.join(crate::process::GAME_EXE).is_file() {
        return Some(root.to_path_buf());
    }
    if depth == 0 {
        return None;
    }
    for e in fs::read_dir(root).ok()?.flatten() {
        let p = e.path();
        if !p.is_dir() {
            continue;
        }
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if matches!(name, "windows" | "Windows" | "ProgramData" | "$Recycle.Bin") {
            continue;
        }
        if let Some(found) = find_exe_dir(&p, depth - 1) {
            return Some(found);
        }
    }
    None
}

/// Infer a storefront from durable install markers and path components.
///
/// `fallback` is retained when the folder has no store-specific evidence. Epic
/// users often relocate a clean install without its hidden `.egstore` folder,
/// so an ancestor such as `Epic Games` or `Epic Games Games` is also evidence.
pub fn store_for_path(path: &Path, fallback: Store) -> Store {
    let normalized = path.to_string_lossy().replace('\\', "/").to_lowercase();
    let components = normalized
        .split('/')
        .filter(|component| !component.is_empty())
        .collect::<Vec<_>>();
    let ancestors = components
        .get(..components.len().saturating_sub(1))
        .unwrap_or_default();

    if components.contains(&"steamapps") {
        Store::Steam
    } else if path.join(".egstore").is_dir()
        || ancestors
            .iter()
            .any(|component| component.contains("epic games") || component.contains("epicgames"))
    {
        Store::Epic
    } else if components
        .iter()
        .any(|component| matches!(*component, "windowsapps" | "xboxgames"))
    {
        Store::Msstore
    } else if ancestors
        .iter()
        .any(|component| component.contains("itch.io") || *component == "itch")
    {
        Store::Itch
    } else {
        fallback
    }
}

/// Find Among Us inside a Wine/CrossOver prefix: known spots first, then a
/// bounded search of `drive_c`.
fn locate_in_prefix(prefix: &Path, fallback_store: Store, runtime: Runtime) -> Option<GameInstall> {
    let drive_c = prefix.join("drive_c");
    for c in [
        "Program Files (x86)/Steam/steamapps/common/Among Us",
        "Program Files/Steam/steamapps/common/Among Us",
        "Program Files (x86)/Among Us",
        "Program Files/Among Us",
    ] {
        let dir = drive_c.join(c);
        if dir.join(crate::process::GAME_EXE).is_file() {
            let store = store_for_path(&dir, fallback_store);
            if let Some(install) = make_install(dir, store, runtime) {
                return Some(install);
            }
        }
    }
    find_exe_dir(&drive_c, 5).and_then(|dir| {
        let store = store_for_path(&dir, fallback_store);
        make_install(dir, store, runtime)
    })
}

fn collect_plist_paths(value: &plist::Value, out: &mut Vec<PathBuf>) {
    match value {
        plist::Value::String(s) => {
            let path = if let Ok(url) = url::Url::parse(s) {
                if url.scheme() == "file" {
                    url.to_file_path().ok()
                } else {
                    None
                }
            } else {
                Some(PathBuf::from(s))
            };
            if let Some(path) = path {
                if path.join("drive_c").is_dir() && !out.contains(&path) {
                    out.push(path);
                }
            }
        }
        plist::Value::Array(values) => {
            for value in values {
                collect_plist_paths(value, out);
            }
        }
        plist::Value::Dictionary(values) => {
            for value in values.values() {
                collect_plist_paths(value, out);
            }
        }
        _ => {}
    }
}

/// Whisky's current default plus bottle URLs persisted in `BottleVM.plist`.
/// Legacy locations remain candidates for users upgrading older Whisky builds.
pub fn whisky_bottle_paths(home: &Path) -> Vec<PathBuf> {
    let container = home.join("Library/Containers/com.isaacmarovitz.Whisky");
    let mut paths = Vec::new();
    if let Ok(value) = plist::Value::from_file(container.join("BottleVM.plist")) {
        collect_plist_paths(&value, &mut paths);
    }
    for root in [
        container.join("Bottles"),
        container.join("Data/Documents/Bottles"),
        home.join("Library/Application Support/com.isaacmarovitz.Whisky/Bottles"),
        home.join("Library/Application Support/Whisky/Bottles"),
    ] {
        if root.is_dir() && !paths.contains(&root) {
            paths.push(root);
        }
    }
    paths
}

fn push_unique_install(found: &mut Vec<GameInstall>, install: GameInstall) {
    if !found
        .iter()
        .any(|existing| same_path(&existing.path, &install.path))
    {
        found.push(install);
    }
}

fn locate_bottles(found: &mut Vec<GameInstall>, root: &Path, store: Store, runtime: Runtime) {
    if root.join("drive_c").is_dir() {
        if let Some(game) = locate_in_prefix(root, store, runtime) {
            push_unique_install(found, game);
        }
        return;
    }
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            if let Some(game) = locate_in_prefix(&entry.path(), store, runtime) {
                push_unique_install(found, game);
            }
        }
    }
}

fn locate_wine_prefixes(found: &mut Vec<GameInstall>, home: &Path, explicit_prefix: Option<&Path>) {
    let mut prefixes = Vec::new();
    if let Some(prefix) = explicit_prefix {
        push_unique_path(&mut prefixes, prefix.to_path_buf());
    }
    push_unique_path(&mut prefixes, home.join(".wine"));
    for prefix in prefixes {
        locate_bottles(found, &prefix, Store::Manual, Runtime::Wine);
    }
}

fn locate_metalsharp(found: &mut Vec<GameInstall>) {
    for (prefix, store, runtime) in crate::compat::metalsharp::prefixes() {
        let before = found.len();
        metalsharp::locate(&prefix, store, runtime, found);
        if found.len() != before {
            continue;
        }
        if let Some(game_dir) = find_exe_dir(&prefix.join("drive_c"), 5) {
            let detected = store_for_path(&game_dir, store);
            if store == Store::Manual || store == detected {
                metalsharp::add_game(&game_dir, detected, runtime, found);
            }
        }
    }
}

/// Detection beyond Steam: Epic on Windows; Wine/CrossOver/Whisky/Bottles off it.
fn locate_other() -> Vec<GameInstall> {
    let mut found = Vec::new();
    if cfg!(windows) {
        if let Ok(program_data) = std::env::var("ProgramData") {
            let epic = PathBuf::from(program_data)
                .join("Epic")
                .join("EpicGamesLauncher")
                .join("Data")
                .join("Manifests");
            if let Some(game) = locate_epic(&epic) {
                push_unique_install(&mut found, game);
            }
        }
        for game in locate_msstore_all() {
            push_unique_install(&mut found, game);
        }
        return found;
    }
    let explicit_prefix = std::env::var_os("WINEPREFIX").map(PathBuf::from);
    let Some(home) = home_dir() else {
        if let Some(prefix) = explicit_prefix {
            locate_bottles(&mut found, &prefix, Store::Manual, Runtime::Wine);
        }
        return found;
    };
    if cfg!(target_os = "macos") {
        locate_metalsharp(&mut found);
    }
    locate_wine_prefixes(&mut found, &home, explicit_prefix.as_deref());
    if cfg!(target_os = "macos") {
        locate_bottles(
            &mut found,
            &home.join("Library/Application Support/CrossOver/Bottles"),
            Store::Manual,
            Runtime::Crossover,
        );
        for bottle in whisky_bottle_paths(&home) {
            locate_bottles(&mut found, &bottle, Store::Manual, Runtime::Whisky);
        }
    } else {
        for root in [
            home.join(".var/app/com.usebottles.bottles/data/bottles/bottles"),
            home.join(".local/share/bottles/bottles"),
        ] {
            locate_bottles(&mut found, &root, Store::Manual, Runtime::Bottles);
        }
    }
    found
}

/// Best-effort detection across stores + runtimes on the current machine.
pub fn locate_all() -> Vec<GameInstall> {
    let mut found = Vec::new();
    if cfg!(target_os = "macos") {
        found = locate_other();
    }
    for (install, _) in steam_installs() {
        push_unique_install(&mut found, install);
    }
    if !cfg!(target_os = "macos") {
        for install in locate_other() {
            push_unique_install(&mut found, install);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn pe(machine: u16, offset: usize) -> Vec<u8> {
        let mut bytes = vec![0; offset + 24];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[60..64].copy_from_slice(&(offset as u32).to_le_bytes());
        bytes[offset..offset + 4].copy_from_slice(b"PE\0\0");
        bytes[offset + 4..offset + 6].copy_from_slice(&machine.to_le_bytes());
        bytes
    }

    #[test]
    fn reads_late_pe_headers_and_rejects_invalid_offsets_and_machines() {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("Among Us.exe");
        fs::write(&exe, pe(0x8664, 8192)).unwrap();
        assert_eq!(exe_arch(&exe), Some(Arch::X64));
        fs::write(&exe, pe(0xaa64, 64)).unwrap();
        assert_eq!(exe_arch(&exe), None);
        let mut invalid = pe(0x014c, 64);
        invalid.copy_within(64..70, 8);
        for offset in [8_u32, 84, u32::MAX] {
            invalid[60..64].copy_from_slice(&offset.to_le_bytes());
            fs::write(&exe, &invalid).unwrap();
            assert_eq!(exe_arch(&exe), None);
        }
    }

    #[test]
    fn steam_discovery_rejects_escaping_install_names_and_unsupported_pe() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let game = write_steam_registration(root, root, "Among Us");
        fs::write(game.join(crate::process::GAME_EXE), pe(0xaa64, 64)).unwrap();
        assert!(locate_steam_all(root).is_empty());
        for name in ["", "..", "../game", "/game", r"..\game", "C:game", "game."] {
            assert_eq!(
                parse_acf_installdir(&format!(r#""installdir" "{name}""#)),
                None
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn known_steam_root_aliases_yield_one_real_game_path_without_following_game_links() {
        let tmp = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(tmp.path()).unwrap();
        let root = home.join(".local/share/Steam");
        let game = write_steam_registration(&root, &root, "Among Us");
        fs::create_dir(home.join(".steam")).unwrap();
        let mut roots = Vec::new();
        for relative in [".steam/steam", ".steam/root"] {
            let path = home.join(relative);
            std::os::unix::fs::symlink(&root, &path).unwrap();
            assert_eq!(locate_steam(&path).unwrap().path, game);
            roots.push(SteamRoot {
                path,
                client: SteamClient::Native,
            });
        }
        let installs = steam_installs_from_roots(&roots);
        assert_eq!(installs.len(), 1);
        assert_eq!(installs[0].0.path, game);
        let common = root.join("steamapps/common");
        let moved = home.join("other");
        fs::rename(&common, &moved).unwrap();
        std::os::unix::fs::symlink(moved, common).unwrap();
        assert!(steam_installs_from_roots(&roots).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn game_discovery_does_not_follow_redirected_install_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let game = write_steam_registration(tmp.path(), tmp.path(), "Among Us");
        let moved = tmp.path().join("outside");
        fs::rename(&game, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &game).unwrap();
        assert!(locate_steam_all(tmp.path()).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn non_unicode_install_is_not_rebound_to_a_lossy_lookalike() {
        use std::os::unix::ffi::OsStringExt;
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp
            .path()
            .join(std::ffi::OsString::from_vec(b"game-\xff".to_vec()));
        let lookalike = tmp.path().join("game-\u{fffd}");
        fs::create_dir(&lookalike).unwrap();
        fs::write(lookalike.join(crate::process::GAME_EXE), pe(0x8664, 64)).unwrap();
        assert_eq!(
            make_install(lookalike, Store::Manual, Runtime::Wine)
                .unwrap()
                .arch,
            Arch::X64
        );
        #[cfg(not(target_os = "macos"))]
        {
            fs::create_dir(&game).unwrap();
            fs::write(game.join(crate::process::GAME_EXE), pe(0x014c, 64)).unwrap();
        }
        assert!(make_install(game, Store::Manual, Runtime::Wine).is_none());
    }

    fn write_steam_registration(root: &Path, library: &Path, install_dir: &str) -> PathBuf {
        let root_steamapps = root.join("steamapps");
        fs::create_dir_all(&root_steamapps).unwrap();
        let vdf = format!(
            "\"libraryfolders\"\n{{\n\"0\"\n{{\n\"path\" \"{}\"\n}}\n}}\n",
            library.to_string_lossy().replace('\\', "\\\\")
        );
        fs::write(root_steamapps.join("libraryfolders.vdf"), vdf).unwrap();
        let steamapps = library.join("steamapps");
        let game = steamapps.join("common").join(install_dir);
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join(crate::process::GAME_EXE), pe(0x014c, 64)).unwrap();
        fs::write(
            steamapps.join(format!("appmanifest_{STEAM_APP_ID}.acf")),
            format!(r#""AppState" {{ "installdir" "{install_dir}" }}"#),
        )
        .unwrap();
        game
    }

    #[test]
    fn parses_library_paths_and_unescapes() {
        let vdf = r#"
"libraryfolders"
{
    "0"
    {
        "path"		"C:\\Program Files (x86)\\Steam"
    }
    "1"
    {
        "path"		"D:\\SteamLibrary"
    }
}
"#;
        let paths = parse_libraryfolders(vdf);
        assert_eq!(paths.len(), 2);
        assert_eq!(paths[0], PathBuf::from(r"C:\Program Files (x86)\Steam"));
        assert_eq!(paths[1], PathBuf::from(r"D:\SteamLibrary"));
    }

    #[test]
    fn parses_acf_installdir() {
        let acf = r#""AppState" { "appid" "945360" "installdir" "Among Us" }"#;
        assert_eq!(parse_acf_installdir(acf), Some("Among Us".to_string()));
    }

    #[test]
    fn parses_epic_manifest_only_for_among_us() {
        let yes = r#"{"InstallLocation":"C:\\Games\\AmongUs","DisplayName":"Among Us"}"#;
        let no = r#"{"InstallLocation":"C:\\Games\\Fortnite","DisplayName":"Fortnite"}"#;
        assert_eq!(
            parse_epic_manifest(yes),
            Some(PathBuf::from(r"C:\Games\AmongUs"))
        );
        assert_eq!(parse_epic_manifest(no), None);
    }

    #[test]
    fn infers_relocated_epic_install_from_ancestor_name() {
        assert_eq!(
            store_for_path(Path::new(r"D:\Epic Games Games\AmongUs"), Store::Manual),
            Store::Epic
        );
        assert_eq!(
            store_for_path(Path::new(r"D:\Games\Among Us Epic Games"), Store::Manual),
            Store::Manual
        );
    }

    #[test]
    fn parses_msstore_registry_locations() {
        let output = r#"
HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\GamingServices\PackageRepository\Root\one
    InstallLocation    REG_SZ    D:\XboxGames\Among Us\Content

HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\GamingServices\PackageRepository\Root\two
    InstallLocation    REG_SZ    C:\Program Files\WindowsApps\Innersloth.AmongUs
"#;
        assert_eq!(
            parse_msstore_install_locations(output),
            vec![
                PathBuf::from(r"D:\XboxGames\Among Us\Content"),
                PathBuf::from(r"C:\Program Files\WindowsApps\Innersloth.AmongUs"),
            ]
        );
    }

    #[test]
    fn detects_calendar_game_build_over_unity_version() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("Among Us_Data");
        fs::create_dir_all(&data).unwrap();
        fs::write(
            data.join("globalgamemanagers"),
            b"\0Unity 2022.3.44\0Among Us 2026.3.31\0fallback 2022.3.44",
        )
        .unwrap();
        assert_eq!(detect_build(temp.path()).as_deref(), Some("2026.3.31"));
    }

    #[test]
    fn source_inspection_does_not_probe_and_managed_probe_cleans_up() {
        let temp = tempfile::tempdir().unwrap();
        let probe = temp
            .path()
            .join(format!(".perfectsync-write-test-{}", std::process::id()));
        fs::write(&probe, b"unrelated").unwrap();
        assert!(is_writable_game_dir(temp.path()));
        assert!(!probe_managed_workspace(temp.path()));
        assert_eq!(fs::read(&probe).unwrap(), b"unrelated");
        fs::remove_file(&probe).unwrap();
        assert!(probe_managed_workspace(temp.path()));
        assert!(!probe.exists());
    }

    #[test]
    fn locates_steam_install_from_fixture_tree() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let steamapps = root.join("steamapps");
        fs::create_dir_all(steamapps.join("common").join("Among Us")).unwrap();
        fs::write(
            steamapps
                .join("common")
                .join("Among Us")
                .join(crate::process::GAME_EXE),
            pe(0x014c, 64),
        )
        .unwrap();
        // libraryfolders.vdf points at this same root as library "0"
        let vdf = format!(
            "\"libraryfolders\"\n{{\n\"0\"\n{{\n\"path\" \"{}\"\n}}\n}}\n",
            root.to_string_lossy().replace('\\', "\\\\")
        );
        fs::write(steamapps.join("libraryfolders.vdf"), vdf).unwrap();
        fs::write(
            steamapps.join("appmanifest_945360.acf"),
            r#""AppState" { "installdir" "Among Us" }"#,
        )
        .unwrap();

        let found = locate_steam(root).unwrap();
        assert_eq!(found.store, Store::Steam);
        assert_eq!(found.arch, Arch::X86);
        assert!(found.path.ends_with("Among Us"));
    }

    #[test]
    fn enumerates_and_deduplicates_native_flatpak_and_external_libraries() {
        let tmp = tempfile::tempdir().unwrap();
        let native_root = tmp.path().join("native Steam");
        let flatpak_root = tmp.path().join("flatpak Steam");
        let external = tmp.path().join("External Library");
        let native_game = write_steam_registration(&native_root, &native_root, "Among Us Native");
        let flatpak_game = write_steam_registration(&flatpak_root, &external, "Among Us Flatpak");
        let client_name = if cfg!(windows) { "steam.exe" } else { "steam" };
        let native_client = native_root.join(client_name);
        fs::write(&native_client, b"native client").unwrap();
        fs::write(flatpak_root.join(client_name), b"not a native client").unwrap();
        let roots = vec![
            SteamRoot {
                path: native_root.clone(),
                client: SteamClient::Native,
            },
            SteamRoot {
                path: native_root,
                client: SteamClient::Native,
            },
            SteamRoot {
                path: flatpak_root,
                client: SteamClient::Flatpak,
            },
        ];

        let found = steam_installs_from_roots(&roots);
        assert_eq!(found.len(), 2);
        assert!(found
            .iter()
            .any(|(install, client)| same_path(&install.path, &native_game)
                && *client == SteamClient::Native));
        assert!(found
            .iter()
            .any(|(install, client)| same_path(&install.path, &flatpak_game)
                && *client == SteamClient::Flatpak));
        assert_eq!(
            steam_client_for_install_from(&found, &native_game),
            Some(SteamClient::Native)
        );
        assert_eq!(
            steam_client_for_install_from(&found, &flatpak_game),
            Some(SteamClient::Flatpak)
        );
        assert_eq!(
            native_steam_client_for_install_from(&roots, &native_game),
            Some(native_client)
        );
        assert_eq!(
            native_steam_client_for_install_from(&roots, &flatpak_game),
            None
        );
    }

    #[test]
    fn ambiguous_native_and_flatpak_registration_has_no_native_client() {
        let tmp = tempfile::tempdir().unwrap();
        let native_root = tmp.path().join("native");
        let flatpak_root = tmp.path().join("flatpak");
        let shared_library = tmp.path().join("shared");
        let game = write_steam_registration(&native_root, &shared_library, "Shared Among Us");
        write_steam_registration(&flatpak_root, &shared_library, "Shared Among Us");
        let client_name = if cfg!(windows) { "steam.exe" } else { "steam" };
        fs::write(native_root.join(client_name), b"native client").unwrap();
        let roots = vec![
            SteamRoot {
                path: native_root,
                client: SteamClient::Native,
            },
            SteamRoot {
                path: flatpak_root,
                client: SteamClient::Flatpak,
            },
        ];

        assert!(steam_registration(&roots, &game, None).is_err());
        assert!(native_steam_client_for_install_from(&roots, &game).is_none());
        assert!(steam_client_for_install_from(&steam_installs_from_roots(&roots), &game).is_none());
    }

    #[test]
    fn returns_none_when_game_absent() {
        let tmp = tempfile::tempdir().unwrap();
        // libraryfolders present but no appmanifest
        let steamapps = tmp.path().join("steamapps");
        fs::create_dir_all(&steamapps).unwrap();
        fs::write(steamapps.join("libraryfolders.vdf"), "\"libraryfolders\"{}").unwrap();
        assert!(locate_steam(tmp.path()).is_none());
    }

    #[test]
    fn arch_mapping() {
        assert_eq!(arch_for_store(Store::Steam), Arch::X86);
        assert_eq!(arch_for_store(Store::Epic), Arch::X64);
        assert_eq!(arch_for_store(Store::Msstore), Arch::X64);
    }

    #[test]
    fn exe_arch_reads_pe_machine() {
        let tmp = tempfile::tempdir().unwrap();
        let mk = |machine: [u8; 2]| {
            let mut b = vec![0u8; 0x100];
            b[0] = b'M';
            b[1] = b'Z';
            b[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
            b[0x80] = b'P';
            b[0x81] = b'E';
            b[0x84] = machine[0];
            b[0x85] = machine[1];
            b
        };
        let x86 = tmp.path().join("x86.exe");
        fs::write(&x86, mk([0x4c, 0x01])).unwrap();
        assert_eq!(exe_arch(&x86), Some(Arch::X86));
        let x64 = tmp.path().join("x64.exe");
        fs::write(&x64, mk([0x64, 0x86])).unwrap();
        assert_eq!(exe_arch(&x64), Some(Arch::X64));
        assert_eq!(exe_arch(&tmp.path().join("missing.exe")), None);
    }
    #[test]
    fn reads_whisky_persisted_bottle_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let bottle = tmp.path().join("Custom Whisky Bottle");
        fs::create_dir_all(bottle.join("drive_c")).unwrap();
        let container = home.join("Library/Containers/com.isaacmarovitz.Whisky");
        fs::create_dir_all(&container).unwrap();
        let url = url::Url::from_directory_path(&bottle).unwrap().to_string();
        plist::to_file_xml(container.join("BottleVM.plist"), &vec![url]).unwrap();

        assert_eq!(whisky_bottle_paths(&home), vec![bottle]);
    }

    #[test]
    fn discovers_explicit_and_default_wine_prefixes_on_any_unix_host() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let default_prefix = home.join(".wine");
        let custom_prefix = tmp.path().join("Custom macOS Wine Prefix");
        for (prefix, name) in [
            (&default_prefix, "Default Among Us"),
            (&custom_prefix, "Custom Among Us"),
        ] {
            let game = prefix.join("drive_c/Games").join(name);
            fs::create_dir_all(&game).unwrap();
            fs::write(game.join(crate::process::GAME_EXE), pe(0x014c, 64)).unwrap();
        }

        let mut found = Vec::new();
        locate_wine_prefixes(&mut found, &home, Some(&custom_prefix));
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|install| install.runtime == Runtime::Wine));
    }
}
