use super::{GameInstall, Runtime, Store};
use crate::profile::{is_reparse, is_windows_device_name, reject_reparse};
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

const EPIC_MANIFESTS: &str = "drive_c/ProgramData/Epic/EpicGamesLauncher/Data/Manifests";
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_LIBRARIES: usize = 64;
const MAX_EPIC_ENTRIES: usize = 1024;

fn real_directory(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let mut current = PathBuf::new();
    for part in path.components() {
        if part == Component::ParentDir {
            return false;
        }
        current.push(part);
        if matches!(part, Component::Normal(_))
            && !fs::symlink_metadata(&current).is_ok_and(|m| m.is_dir() && !is_reparse(&m))
        {
            return false;
        }
    }
    true
}

fn manifest(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || is_reparse(&meta) || meta.len() > MAX_MANIFEST_BYTES {
        return None;
    }
    let mut text = String::with_capacity(meta.len() as usize);
    fs::File::open(path)
        .ok()?
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() as u64 <= MAX_MANIFEST_BYTES).then_some(text)
}

fn windows_name(name: &str) -> bool {
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name.contains(['<', '>', ':', '"', '|', '?', '*'])
        && !name.chars().any(char::is_control)
        && !is_windows_device_name(name)
}

fn wine_path(prefix: &Path, location: &Path) -> Option<PathBuf> {
    let value = location.to_str()?;
    let [drive, b':', b'/' | b'\\', ..] = value.as_bytes() else {
        return None;
    };
    if !drive.is_ascii_alphabetic() || value.len() > 4096 {
        return None;
    }
    let letter = char::from(drive.to_ascii_lowercase());
    let mut root = if letter == 'c' {
        prefix.join("drive_c")
    } else {
        let devices = prefix.join("dosdevices");
        if !cfg!(unix) || !real_directory(&devices) {
            return None;
        }
        let target = fs::read_link(devices.join(format!("{letter}:"))).ok()?;
        devices.join(target)
    };
    let relative = &value[3..];
    if !relative.is_empty() {
        let relative = relative.strip_suffix(['/', '\\']).unwrap_or(relative);
        for (depth, name) in relative.split(['/', '\\']).enumerate() {
            if depth >= 64 || !windows_name(name) {
                return None;
            }
            root.push(name);
        }
    }
    Some(root)
}

fn steam_games(prefix: &Path, games: &mut Vec<(Store, PathBuf)>) {
    let mut libraries = Vec::new();
    for folder in ["Program Files (x86)", "Program Files"] {
        let apps = prefix.join("drive_c").join(folder).join("Steam/steamapps");
        if !real_directory(&apps) {
            continue;
        }
        let vdf = manifest(&apps.join("libraryfolders.vdf"));
        super::push_unique_path(&mut libraries, apps);
        if let Some(vdf) = vdf {
            for location in super::parse_libraryfolders(&vdf).iter().take(MAX_LIBRARIES) {
                if let Some(root) = wine_path(prefix, location) {
                    let apps = root.join("steamapps");
                    if real_directory(&apps) {
                        super::push_unique_path(&mut libraries, apps);
                    }
                }
            }
        }
    }
    let filename = format!("appmanifest_{}.acf", super::STEAM_APP_ID);
    for apps in libraries {
        let acf = apps.join(&filename);
        if let Some(text) = manifest(&acf) {
            if let Some(name) = super::parse_acf_installdir(&text).filter(|s| windows_name(s)) {
                games.push((Store::Steam, apps.join("common").join(name)));
            }
        } else if apps.starts_with(prefix.join("drive_c"))
            && fs::symlink_metadata(&acf).is_err_and(|err| err.kind() == io::ErrorKind::NotFound)
        {
            games.push((Store::Steam, apps.join("common/Among Us")));
        }
    }
}

fn epic_games(prefix: &Path, games: &mut Vec<(Store, PathBuf)>) {
    let default = prefix.join("drive_c/Program Files/Epic Games");
    for name in ["AmongUs", "Among Us"] {
        games.push((Store::Epic, default.join(name)));
    }
    let manifests = prefix.join(EPIC_MANIFESTS);
    if !real_directory(&manifests) {
        return;
    }
    let Ok(entries) = fs::read_dir(manifests) else {
        return;
    };
    for entry in entries.take(MAX_EPIC_ENTRIES).flatten() {
        let path = entry.path();
        if !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("item"))
        {
            continue;
        }
        let Some(text) = manifest(&path) else {
            continue;
        };
        let Some(location) = super::parse_epic_manifest(text.trim_start_matches('\u{feff}')) else {
            continue;
        };
        if let Some(game) = wine_path(prefix, &location) {
            games.push((Store::Epic, game));
        }
    }
}

fn registrations(prefix: &Path, store: Store) -> Vec<(Store, PathBuf)> {
    let mut games = Vec::new();
    if matches!(store, Store::Steam | Store::Manual) {
        steam_games(prefix, &mut games);
    }
    if matches!(store, Store::Epic | Store::Manual) {
        epic_games(prefix, &mut games);
    }
    games
}

fn safe_game_dir(game: &Path) -> bool {
    if game.to_str().is_none() || !real_directory(game) {
        return false;
    }
    let data = game.join("Among Us_Data");
    if reject_reparse(&data).is_err() || reject_reparse(&game.join(".egstore")).is_err() {
        return false;
    }
    match fs::symlink_metadata(data.join("globalgamemanagers")) {
        Ok(meta) => meta.is_file() && !is_reparse(&meta),
        Err(err) => err.kind() == io::ErrorKind::NotFound,
    }
}

pub(super) fn add_game(
    game_dir: &Path,
    store: Store,
    runtime: Runtime,
    found: &mut Vec<GameInstall>,
) {
    if found.iter().any(|game| game.path == game_dir)
        || !safe_game_dir(game_dir)
        || super::store_for_path(game_dir, store) != store
    {
        return;
    }
    if let Some(install) = super::make_install(game_dir.to_path_buf(), store, runtime) {
        super::push_unique_install(found, install);
    }
}

pub(crate) fn locate(prefix: &Path, store: Store, runtime: Runtime, found: &mut Vec<GameInstall>) {
    for (target, game) in registrations(prefix, store) {
        add_game(&game, target, runtime, found);
    }
}

pub(crate) fn registered(prefix: &Path, store: Store, game_dir: &Path) -> bool {
    safe_game_dir(game_dir)
        && registrations(prefix, store).iter().any(|(target, path)| {
            real_directory(path)
                && super::same_path(path, game_dir)
                && super::store_for_path(game_dir, *target) == *target
        })
        && super::exe_arch(&game_dir.join(crate::process::GAME_EXE)).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Arch;

    fn game(path: &Path, machine: u16) {
        let mut pe = [0; 70];
        pe[..2].copy_from_slice(b"MZ");
        pe[60] = 64;
        pe[64..68].copy_from_slice(b"PE\0\0");
        pe[68..].copy_from_slice(&machine.to_le_bytes());
        fs::create_dir_all(path).unwrap();
        fs::write(path.join(crate::process::GAME_EXE), pe).unwrap();
    }

    fn steam_game(apps: &Path, name: &str) -> PathBuf {
        let path = apps.join("common").join(name);
        game(&path, 0x014c);
        fs::write(
            apps.join("appmanifest_945360.acf"),
            format!(r#""AppState" {{ "appid" "945360" "installdir" "{name}" }}"#),
        )
        .unwrap();
        path
    }

    #[test]
    fn defaults_and_local_registrations_work_without_libraryfolders() {
        let tmp = tempfile::tempdir().unwrap();
        let prefix = tmp.path().canonicalize().unwrap();
        let drive = prefix.join("drive_c");
        let first = drive.join("Program Files (x86)/Steam/steamapps/common/Among Us");
        let second = steam_game(&drive.join("Program Files/Steam/steamapps"), "Relocated");
        let epic = drive.join("Program Files/Epic Games/AmongUs");
        game(&first, 0x014c);
        game(&epic, 0x8664);
        let mut found = Vec::new();
        locate(&prefix, Store::Manual, Runtime::MetalsharpFex, &mut found);
        assert_eq!(found.len(), 3);
        for (path, store) in [
            (&first, Store::Steam),
            (&second, Store::Steam),
            (&epic, Store::Epic),
        ] {
            assert!(registered(&prefix, store, path));
            assert!(found.iter().any(|g| g.path == *path
                && g.store == store
                && g.runtime == Runtime::MetalsharpFex));
        }
        let manifests = prefix.join(EPIC_MANIFESTS);
        fs::create_dir_all(&manifests).unwrap();
        fs::write(
            manifests.join("stale.item"),
            r#"{"DisplayName":"Among Us","InstallLocation":"C:/Program Files (x86)/Steam/steamapps/common/Among Us"}"#,
        )
        .unwrap();
        assert!(registered(&prefix, Store::Manual, &first));
        assert!(!registered(&prefix, Store::Epic, &first));
    }

    #[test]
    fn epic_accepts_only_safe_registered_games_with_supported_executables() {
        let tmp = tempfile::tempdir().unwrap();
        let prefix = tmp.path().canonicalize().unwrap();
        let manifests = prefix.join(EPIC_MANIFESTS);
        fs::create_dir_all(&manifests).unwrap();
        let external = prefix.join("Game");
        let local = prefix.join("drive_c/Games/Game");
        game(&external, 0x8664);
        game(&local, 0x8664);
        let item = manifests.join("game.ITEM");
        for location in [
            r"C:\..\Game",
            "C:/../Game",
            r"C:Games\Game",
            r"\\host\Game",
            "C:/Games/./Game",
            "C://Games/Game",
            "C:/Games/Game.",
            "X:/Games/Game",
        ] {
            let text = serde_json::json!({"DisplayName": "Among Us", "InstallLocation": location});
            fs::write(&item, text.to_string()).unwrap();
            let mut found = Vec::new();
            locate(&prefix, Store::Epic, Runtime::Metalsharp, &mut found);
            assert!(found.is_empty(), "{location}");
        }
        let valid = r#"{"DisplayName":"Among Us","InstallLocation":"c:\\Games/Game\\"}"#;
        let mut oversized = valid.as_bytes().to_vec();
        oversized.resize(MAX_MANIFEST_BYTES as usize + 1, b' ');
        fs::write(&item, oversized).unwrap();
        assert!(!registered(&prefix, Store::Epic, &local));
        fs::write(&item, format!("\u{feff}{valid}")).unwrap();
        let mut found = Vec::new();
        locate(&prefix, Store::Epic, Runtime::Metalsharp, &mut found);
        assert_eq!(found[0].path, local);
        assert_eq!(found[0].arch, Arch::X64);
        assert!(registered(&prefix, Store::Epic, &local));
        game(&local, 0xaa64);
        assert!(!registered(&prefix, Store::Epic, &local));
        found.clear();
        locate(&prefix, Store::Epic, Runtime::Metalsharp, &mut found);
        assert!(found.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn steam_follows_only_listed_drives_and_deduplicates_root_aliases() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let prefix = home.join("prefix-steam");
        let devices = prefix.join("dosdevices");
        let apps = prefix.join("drive_c/Program Files (x86)/Steam/steamapps");
        fs::create_dir_all(&devices).unwrap();
        fs::create_dir_all(&apps).unwrap();
        let library = home.join("External Library");
        let path = steam_game(&library.join("steamapps"), "Crewmates");
        let other = steam_game(&home.join("Other/steamapps"), "Among Us");
        symlink(&home, devices.join("d:")).unwrap();
        symlink(&library, devices.join("y:")).unwrap();
        symlink(home.join("Other"), devices.join("e:")).unwrap();
        let vdf = apps.join("libraryfolders.vdf");
        fs::write(
            &vdf,
            r#""libraryfolders" { "1" { "path" "D:\\External Library" } "2" { "path" "Y:\\" } }"#,
        )
        .unwrap();
        let mut found = Vec::new();
        locate(&prefix, Store::Steam, Runtime::Metalsharp, &mut found);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, path);
        assert_eq!(found[0].arch, Arch::X86);
        assert!(registered(&prefix, Store::Steam, &path));
        assert!(!registered(&prefix, Store::Steam, &other));
        fs::write(&vdf, r#""path" "D:\\External Library\\..\\Other""#).unwrap();
        assert!(!registered(&prefix, Store::Steam, &other));
        assert!(!registered(&prefix, Store::Steam, &path));
    }

    #[cfg(unix)]
    #[test]
    fn epic_resolves_y_and_z_and_rejects_redirects_beyond_the_drive() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let prefix = home.join("prefix-epiclauncher");
        let devices = prefix.join("dosdevices");
        let manifests = prefix.join(EPIC_MANIFESTS);
        fs::create_dir_all(&devices).unwrap();
        fs::create_dir_all(&manifests).unwrap();
        let library = home.join("Games");
        let path = library.join("Crew");
        game(&path, 0x8664);
        symlink(&library, devices.join("y:")).unwrap();
        symlink("/", devices.join("z:")).unwrap();
        let y = manifests.join("y.item");
        let z = manifests.join("z.item");
        let item = r#"{"DisplayName":"Among Us","InstallLocation":"Y:\\Crew"}"#;
        fs::write(&y, item).unwrap();
        assert!(registered(&prefix, Store::Epic, &path));
        let location = format!("Z:{}", path.display()).replace('/', "\\");
        let text = serde_json::json!({"DisplayName": "Among Us", "InstallLocation": location});
        fs::write(&z, text.to_string()).unwrap();
        let mut found = Vec::new();
        locate(&prefix, Store::Epic, Runtime::MetalsharpRosetta, &mut found);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, path);
        assert_eq!(found[0].runtime, Runtime::MetalsharpRosetta);
        fs::remove_file(&y).unwrap();
        assert!(registered(&prefix, Store::Epic, &path));
        fs::remove_file(&z).unwrap();
        let outside = home.join("outside.item");
        fs::write(&outside, item).unwrap();
        symlink(outside, y).unwrap();
        assert!(!registered(&prefix, Store::Epic, &path));
        symlink(&library, home.join("redirect")).unwrap();
        let alias = home.join("redirect/Crew");
        found.clear();
        add_game(&alias, Store::Epic, Runtime::Metalsharp, &mut found);
        assert!(found.is_empty());
        let data = path.join("Among Us_Data");
        fs::create_dir(&data).unwrap();
        symlink(path.join("Among Us.exe"), data.join("globalgamemanagers")).unwrap();
        add_game(&path, Store::Epic, Runtime::Metalsharp, &mut found);
        assert!(found.is_empty());
    }
}
