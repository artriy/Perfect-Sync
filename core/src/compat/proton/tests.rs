use crate::compat::LinuxSource;
use crate::process::{self, GAME_EXE};
use std::fs;
use std::path::{Path, PathBuf};

fn write(path: &Path, data: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

fn install_tool(tool: &Path) {
    write(
        &tool.join("toolmanifest.vdf"),
        r#""manifest" { "commandline" "/proton %verb%" }"#,
    );
    let launcher = tool.join("proton");
    write(&launcher, "fixture");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(launcher, fs::Permissions::from_mode(0o700)).unwrap();
    }
}

fn select(client: &Path, name: &str, tool: &Path) {
    write(
        &client.join("config/config.vdf"),
        format!(r#""CompatToolMapping" {{ "945360" {{ "name" "{name}" }} }}"#),
    );
    write(
        &client.join("steamapps/compatdata/945360/config_info"),
        format!(
            "10.0-1\nfonts\n{}\n{}\n",
            tool.join("files/lib").display(),
            client.display()
        ),
    );
}

fn after_restart(check: impl FnOnce(&LinuxSource, &Path, &Path)) {
    const ROOT: &str = "PERFECT_SYNC_STEAM_REGISTRATION_FIXTURE";
    let Some(home) = std::env::var_os(ROOT).map(PathBuf::from) else {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let client = home.join("Portable Steam");
        for phase in ["capture", "restart"] {
            let mut child = process::command(std::env::current_exe().unwrap());
            child
                .args([
                    "--exact",
                    std::thread::current().name().unwrap(),
                    "--nocapture",
                ])
                .env(ROOT, &home)
                .env("HOME", &home)
                .env(
                    "STEAM_COMPAT_TOOL_PATHS",
                    client.join("compatibilitytools.d/GE-Broken"),
                );
            if phase == "capture" {
                child.env("STEAM_COMPAT_CLIENT_INSTALL_PATH", &client);
            } else {
                child.env_remove("STEAM_COMPAT_CLIENT_INSTALL_PATH");
            }
            let output = child.output().unwrap();
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{phase}: {}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        return;
    };
    let client = home.join("Portable Steam");
    let library = home.join("Library A");
    let source = library.join("steamapps/common/Among Us");
    let tool = client.join("steamapps/common/Proton 10.0");
    let prefix = client.join("steamapps/compatdata/945360/pfx");
    let saved = home.join("selection.json");
    if std::env::var_os("STEAM_COMPAT_CLIENT_INSTALL_PATH").is_some() {
        let path = library.to_str().unwrap().replace('\\', "\\\\");
        write(
            &client.join("steamapps/libraryfolders.vdf"),
            format!(r#""path" "{path}""#),
        );
        write(
            &library.join("steamapps/appmanifest_945360.acf"),
            r#""installdir" "Among Us""#,
        );
        write(&source.join(GAME_EXE), "original");
        write(
            &client.join("steamapps/appmanifest_100.acf"),
            r#""installdir" "Proton 10.0""#,
        );
        install_tool(&tool);
        select(&client, "proton_10", &tool);
        fs::create_dir_all(prefix.join("drive_c")).unwrap();
        write(&prefix.join("user.reg"), "registry");
        let selection = LinuxSource::capture(&source).unwrap();
        write(&saved, serde_json::to_vec(&selection).unwrap());
        return;
    }
    let selection: LinuxSource = serde_json::from_slice(&fs::read(saved).unwrap()).unwrap();
    let context = selection.resolve(&source).unwrap();
    assert_eq!(context.prefix, Some(prefix));
    assert_eq!(context.launcher, Some(tool.join("proton")));
    assert_eq!(context.steam.unwrap().client, client);
    check(&selection, &source, &client);
}

#[test]
fn saved_client_must_still_uniquely_register_the_source() {
    after_restart(|selection, source, client| {
        let folders = client.join("steamapps/libraryfolders.vdf");
        let other = client
            .parent()
            .unwrap()
            .join(".local/share/Steam/steamapps/libraryfolders.vdf");
        write(&other, fs::read(&folders).unwrap());
        assert!(selection.resolve(source).is_err());
        fs::remove_file(other).unwrap();
        let apps = source.parent().unwrap().parent().unwrap();
        let wrong = apps.join("Wrong");
        write(&wrong.join(GAME_EXE), "other");
        assert!(selection.resolve(&wrong).is_err());
        let manifest = apps.join("appmanifest_945360.acf");
        write(&manifest, r#""installdir" "../Wrong""#);
        assert!(selection.resolve(&wrong).is_err());
        write(&manifest, r#""installdir" "Among Us""#);
        write(&folders, "");
        assert!(selection.resolve(source).is_err());
        fs::rename(source, apps.join("disconnected")).unwrap();
        assert!(selection.resolve(source).is_err());
    });
}

#[cfg(unix)]
#[test]
fn saved_client_cannot_be_redirected() {
    after_restart(|selection, source, client| {
        let moved = client.with_file_name("redirected");
        fs::rename(client, &moved).unwrap();
        std::os::unix::fs::symlink(moved, client).unwrap();
        assert!(selection.resolve(source).is_err());
    });
}

#[test]
fn active_prefix_cannot_cross_two_installed_games_on_one_client() {
    after_restart(|selection, source, client| {
        let other = client.join("steamapps/common/Among Us");
        write(
            &client.join("steamapps/appmanifest_945360.acf"),
            r#""installdir" "Among Us""#,
        );
        write(&other.join(GAME_EXE), "second install");
        assert!(selection.resolve(source).is_err());
        fs::remove_file(other.join(GAME_EXE)).unwrap();
        assert_eq!(
            selection.resolve(source).unwrap().prefix,
            Some(client.join("steamapps/compatdata/945360/pfx"))
        );
    });
}

#[test]
fn malformed_custom_tool_cannot_block_or_replace_official_proton() {
    after_restart(|selection, source, client| {
        let custom = client.join("compatibilitytools.d/GE-Broken");
        install_tool(&custom);
        let manifest = custom.join("compatibilitytool.vdf");
        write(
            &manifest,
            r#""compat_tools" { "GE-Broken" { "install_path" "." }"#,
        );
        assert_eq!(
            selection.resolve(source).unwrap().launcher,
            Some(client.join("steamapps/common/Proton 10.0/proton"))
        );
        write(
            &client.join("config/config.vdf"),
            r#""CompatToolMapping" { "0" { "name" "proton_10" } } "ToolMapping" { "945360" { "name" "GE-Broken" } }"#,
        );
        assert!(selection.resolve(source).is_err());
        select(client, "GE-Broken", &custom);
        assert!(selection.resolve(source).is_err());
        write(
            &manifest,
            r#""compat_tools" { "GE-Broken" { "install_path" "." } }""#,
        );
        assert!(selection.resolve(source).is_err());
        fs::remove_file(&manifest).unwrap();
        assert!(selection.resolve(source).is_err());
        write(
            &manifest,
            r#""compat_tools" { "GE-Broken" { "install_path" "." } }"#,
        );
        assert_eq!(
            selection.resolve(source).unwrap().launcher,
            Some(custom.join("proton"))
        );
    });
}
