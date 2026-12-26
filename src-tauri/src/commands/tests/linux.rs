use super::*;
use compat::HostPlatform::Linux;
use std::ffi::OsStr;

fn write(path: &Path, bytes: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn launcher(path: &Path) {
    write(path, b"fixture, not a program");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn libraries(client: &Path, paths: &[&Path]) {
    let mut vdf = String::from("\"libraryfolders\" {\n");
    for (index, path) in paths.iter().enumerate() {
        let path = path.to_str().unwrap().replace('\\', "\\\\");
        vdf.push_str(&format!("\"{index}\" {{ \"path\" \"{path}\" }}\n"));
    }
    vdf.push('}');
    write(&client.join("steamapps/libraryfolders.vdf"), vdf);
}

fn manifest(library: &Path, app: u32, directory: &str) {
    write(
        &library.join(format!("steamapps/appmanifest_{app}.acf")),
        format!(r#""AppState" {{ "appid" "{app}" "installdir" "{directory}" }}"#),
    );
}

fn prefix(library: &Path, tool: &Path, client: &Path) -> PathBuf {
    let data = library.join("steamapps/compatdata/945360");
    let pfx = data.join("pfx");
    fs::create_dir_all(pfx.join("drive_c")).unwrap();
    write(&pfx.join("user.reg"), b"WINE REGISTRY Version 2\n");
    write(
        &data.join("config_info"),
        format!(
            "10.0-1\nfonts\n{}\n{}\n",
            tool.join("files/lib").display(),
            client.display()
        ),
    );
    pfx
}

fn set_tool(client: &Path, name: &str) {
    write(
        &client.join("config/config.vdf"),
        format!(
            r#""InstallConfigStore" {{ "Software" {{ "Valve" {{ "Steam" {{
        "CompatToolMapping" {{ "0" {{ "name" "proton_11" }} "945360" {{ "name" "{name}" }} }}
    }} }} }} }}"#
        ),
    );
}

fn environment<'a>(spec: &'a process::LaunchSpec, key: &str) -> &'a OsStr {
    let mut values = spec.env.iter().filter(|(k, _)| k == key);
    let value = &values.next().unwrap_or_else(|| panic!("missing {key}")).1;
    assert!(values.next().is_none());
    value
}

#[test]
fn saved_linux_sources_launch_only_their_managed_copy() {
    const PHASE: &str = "PERFECT_SYNC_LINUX_PROFILE_FIXTURE";
    const TEST: &str = "commands::tests::linux::saved_linux_sources_launch_only_their_managed_copy";
    let Ok(phase) = std::env::var(PHASE) else {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap().join("Deck Home 雪");
        fs::create_dir(&home).unwrap();
        for phase in ["setup", "restart"] {
            let output = process::command(std::env::current_exe().unwrap())
                .args(["--exact", TEST, "--nocapture"])
                .env(PHASE, phase)
                .env("HOME", &home)
                .env("PATH", home.join("bin"))
                .env_remove("STEAM_COMPAT_CLIENT_INSTALL_PATH")
                .env_remove("STEAM_COMPAT_TOOL_PATHS")
                .env("WINEPREFIX", home.join(phase))
                .env("WINEDLLOVERRIDES", "version=n;winhttp=b;dxgi=n,b")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{phase}: {}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        }
        return;
    };
    let home = fs::canonicalize(std::env::var_os("HOME").unwrap()).unwrap();
    assert!(home.ends_with("Deck Home 雪"));
    let client = home.join(".local/share/Steam");
    let external = home.join("External Library");
    let tools = home.join("Library C ツール");
    let prefixes = home.join("Library D");
    let runtimes = home.join("Library E");
    let source = external.join("steamapps/common/Among Us");
    let offline = home.join("offline library");
    let flatpak = home.join(".var/app/com.valvesoftware.Steam/data/Steam");
    let tool = tools.join("steamapps/common/Proton 10.0");
    let decoy = tools.join("steamapps/common/Proton 11.0");
    let runtime = runtimes.join("steamapps/common/SteamLinuxRuntime_sniper");
    let entry = runtime.join("_v2-entry-point");
    let pfx = prefixes.join("steamapps/compatdata/945360/pfx");
    let profile = "profile-1";
    let game = source.to_str().unwrap();
    let all: [&Path; 4] = [&external, &tools, &prefixes, &runtimes];
    let prepare = || prepare_profile_with_guard(game, profile, None, false, || Ok(())).unwrap();
    if phase == "setup" {
        let (standalone, fingerprint) = disposable_game(&home);
        libraries(&client, &all);
        manifest(&external, 945360, "Among Us");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::rename(&standalone, &source).unwrap();
        manifest(&tools, 3658110, "Proton 10.0");
        manifest(&tools, 4444111, "Proton 11.0");
        manifest(&runtimes, 1628350, "SteamLinuxRuntime_sniper");
        for directory in [&tool, &decoy] {
            launcher(&directory.join("proton"));
            write(
                &directory.join("toolmanifest.vdf"),
                r#""manifest" { "commandline" "/proton %verb%" "require_tool_appid" "1628350" }"#,
            );
        }
        launcher(&entry);
        write(
            &runtime.join("toolmanifest.vdf"),
            r#""manifest" { "commandline" "/_v2-entry-point --verb=%verb% --" }"#,
        );
        set_tool(&client, "proton_10");
        prefix(&external, &decoy, &client);
        prefix(&prefixes, &tool, &client);
        let mut saved = settings::load().unwrap();
        let instance = &mut saved.game_instances[0];
        instance.path = game.into();
        select_runtime(instance, Linux, None).unwrap();
        assert_eq!(instance.runtime, Runtime::Proton);
        assert_eq!(
            managed_instance::record_source(instance)
                .unwrap()
                .record
                .fingerprint,
            fingerprint
        );
        let mut wine = instance.clone();
        wine.id = "wine".into();
        wine.path = standalone.to_str().unwrap().into();
        wine.store = Store::Manual;
        wine.source_fingerprint = None;
        wine.source_file_count = None;
        wine.source_byte_count = None;
        fs::create_dir_all(&standalone).unwrap();
        fs::copy(
            source.join(process::GAME_EXE),
            standalone.join(process::GAME_EXE),
        )
        .unwrap();
        launcher(&home.join("bin/wine"));
        for shell in ["setup", "restart"] {
            let prefix = home.join(shell);
            fs::create_dir_all(prefix.join("drive_c")).unwrap();
            write(&prefix.join("user.reg"), "registry");
        }
        wine.linux = None;
        select_runtime(&mut wine, Linux, None).unwrap();
        saved.game_instances.push(wine);
        settings::save(&saved).unwrap();
        prepare();
        return;
    }
    assert_eq!(phase, "restart");
    settings::initialize_app_data_dir(home.join("app")).unwrap();
    settings::initialize_managed_data_dir(home.join("managed")).unwrap();
    let saved = settings::load().unwrap();
    let wine = &saved.game_instances[1];
    let workspace = managed_instance::workspace_game_dir(profile).unwrap();
    let wine_context = instance_runtime(wine, Linux).unwrap();
    let spec = compat::build_launch_spec(&workspace, &wine_context);
    assert_eq!(spec.error, None);
    assert_eq!(spec.program, home.join("bin/wine"));
    assert_eq!(environment(&spec, "WINEPREFIX"), home.join("setup"));
    let mut refresh = wine.clone();
    refresh.source_fingerprint = None;
    select_runtime(&mut refresh, Linux, Some(wine)).unwrap();
    assert_eq!(
        instance_runtime(&refresh, Linux).unwrap().prefix,
        Some(home.join("setup"))
    );
    refresh.linux = None;
    select_runtime(&mut refresh, Linux, Some(wine)).unwrap();
    assert_eq!(
        instance_runtime(&refresh, Linux).unwrap().prefix,
        Some(home.join("restart"))
    );
    assert!(select_runtime(&mut refresh, Linux, Some(wine)).is_err());
    let mut legacy = wine.clone();
    legacy.source_fingerprint = Some("a".repeat(64));
    legacy.linux = None;
    legacy.path = home
        .join("setup/drive_c/removed game")
        .to_str()
        .unwrap()
        .to_owned();
    assert!(migrate_linux_runtime(&mut legacy));
    assert_eq!(
        instance_runtime(&legacy, Linux).unwrap().prefix,
        Some(home.join("setup"))
    );
    assert!(!migrate_linux_runtime(&mut legacy));
    fs::remove_file(home.join("setup/user.reg")).unwrap();
    assert!(instance_runtime(wine, Linux).is_err());
    let profile_record = store().unwrap().load(profile).unwrap().unwrap();
    let selected = saved_profile_instance(game, &profile_record).unwrap();
    assert!(saved_profile_instance(wine.path.as_str(), &profile_record).is_err());
    assert!(prepared_runtime(&source, &selected, profile, Linux).is_err());
    assert!(prepared_runtime(&workspace, &selected, "other-profile", Linux).is_err());
    let resolve = || prepared_runtime(&workspace, &selected, profile, Linux);
    let reject = |expected: &str| {
        let error = resolve().unwrap_err();
        assert!(error.contains(expected), "{error}");
    };
    libraries(&flatpak, &[&external]);
    reject("More than one Steam client");
    libraries(&client, &[&tools, &prefixes, &runtimes]);
    reject("Steam client for this installation changed");
    assert!(compat::LinuxSource::capture(&source)
        .unwrap_err()
        .contains("Flatpak Steam"));
    libraries(&flatpak, &[]);
    libraries(&client, &all);
    fs::remove_file(client.join("config/config.vdf")).unwrap();
    reject("Multiple matching");
    set_tool(&client, "removed-custom-tool");
    reject("unavailable");
    write(
        &client.join("config/config.vdf"),
        r#""CompatToolMapping" { "0" { "name" "proton_11" } } "ToolMapping" { "945360" { "name" "proton_10" } }"#,
    );
    assert_eq!(resolve().unwrap().prefix, Some(pfx.clone()));
    set_tool(&client, "proton_10");
    let proton = tool.join("proton");
    fs::remove_file(&proton).unwrap();
    reject("Missing or unsafe Steam tool");
    launcher(&proton);
    fs::remove_file(&entry).unwrap();
    reject("Missing or unsafe Steam tool");
    launcher(&entry);
    libraries(&client, &[&tools, &prefixes]);
    fs::rename(&external, &offline).unwrap();
    reject("requires Steam Linux Runtime");
    libraries(&client, &[&tools, &prefixes, &runtimes]);
    manifest(&prefixes, 945360, "Another Game");
    reject("different Among Us installation");
    fs::remove_file(prefixes.join("steamapps/appmanifest_945360.acf")).unwrap();
    let config_info = pfx.parent().unwrap().join("config_info");
    write(&config_info, "truncated");
    reject("run the original game once");
    fs::remove_file(&config_info).unwrap();
    fs::remove_file(client.join("config/config.vdf")).unwrap();
    reject("ambiguous");
    prefix(&prefixes, &tool, &client);
    set_tool(&client, "proton_10");
    prepare();
    let context = resolve().unwrap();
    let spec = &compat::build_launch_spec(&workspace, &context);
    let exe = workspace.join(process::GAME_EXE);
    assert_eq!(context.runtime, Runtime::Proton);
    assert_eq!(context.prefix.as_ref(), Some(&pfx));
    assert_eq!(spec.cwd, workspace);
    assert_eq!(spec.program, entry);
    assert_eq!(
        spec.args,
        [
            OsString::from("--verb=run"),
            "--".into(),
            proton.clone().into_os_string(),
            "run".into(),
            exe.clone().into_os_string()
        ]
    );
    assert!(spec.error.is_none());
    assert_eq!(
        environment(spec, "STEAM_COMPAT_CLIENT_INSTALL_PATH"),
        client
    );
    assert_eq!(
        environment(spec, "STEAM_COMPAT_DATA_PATH"),
        pfx.parent().unwrap()
    );
    assert_eq!(environment(spec, "STEAM_COMPAT_INSTALL_PATH"), workspace);
    let paths = format!("{}:{}", tool.display(), runtime.display());
    for key in ["STEAM_COMPAT_TOOL_PATHS", "STEAM_COMPAT_MOUNTS"] {
        assert_eq!(environment(spec, key), OsStr::new(&paths));
    }
    for key in ["SteamAppId", "SteamGameId", "STEAM_COMPAT_APP_ID"] {
        assert_eq!(environment(spec, key), "945360");
    }
    assert_eq!(
        environment(spec, "WINEDLLOVERRIDES"),
        "version=n;dxgi=n,b;winhttp=n,b"
    );
    assert!(!spec.env.iter().any(|(key, _)| key == "WINEPREFIX"));
    fs::remove_file(&entry).unwrap();
    assert_eq!(
        process::launch(spec).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(
        fs::read(pfx.join("user.reg")).unwrap(),
        b"WINE REGISTRY Version 2\n"
    );
    assert_eq!(
        fs::read(&exe).unwrap(),
        fs::read(
            offline
                .join("steamapps/common/Among Us")
                .join(process::GAME_EXE)
        )
        .unwrap()
    );
    assert!(!offline
        .join("steamapps/common/Among Us/winhttp.dll")
        .exists());
    assert!(workspace.join("winhttp.dll").is_file());
    let custom = client.join("compatibilitytools.d/GE Example");
    write(
        &custom.join("compatibilitytool.vdf"),
        r#""compatibilitytools" { "compat_tools" { "GE-Example" { "install_path" "." } } }"#,
    );
    write(
        &custom.join("toolmanifest.vdf"),
        r#""manifest" { "commandline" "/proton %verb%" }"#,
    );
    launcher(&custom.join("proton"));
    set_tool(&client, "GE-Example");
    prefix(&prefixes, &custom, &client);
    let context = resolve().unwrap();
    assert_eq!(context.launcher.unwrap(), custom.join("proton"));
    assert_eq!(context.launcher_args, ["run"]);
    assert_eq!(
        settings::load().unwrap().game_instances,
        saved.game_instances
    );
}

#[cfg(unix)]
#[test]
fn bottles_launch_uses_registered_name_and_isolated_directory() {
    const TEST: &str =
        "commands::tests::linux::bottles_launch_uses_registered_name_and_isolated_directory";
    const CHILD: &str = "PERFECT_SYNC_BOTTLES_HOME";
    let Some(home) = std::env::var_os(CHILD).map(PathBuf::from) else {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let output = process::command(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture"])
            .env(CHILD, &home)
            .env("PATH", home.join("bin"))
            .env("HOME", &home)
            .env("WINEDLLOVERRIDES", "version=n;winhttp=b;dxgi=n,b")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        return;
    };
    let bin = home.join("bin");
    for name in ["bottles-cli", "flatpak"] {
        launcher(&bin.join(name));
        write(
            &bin.join(name),
            r#"#!/bin/sh
root="$HOME/.local/share/bottles/bottles"
if [ "$1" = run ]; then
    [ "$2" = --command=bottles-cli ] && [ "$3" = com.usebottles.bottles ] || exit 1
    shift 3
    root="$HOME/.var/app/com.usebottles.bottles/data/bottles/bottles"
fi
case "$*" in
    'info bottles-path') printf '%s' "$root" ;;
    '--json list bottles') printf '%s' '{"Crew 雪":{"Path":"Directory"}}' ;;
    *) exit 1 ;;
esac
"#,
        );
    }
    let game = home.join("outside storage/Managed 雪");
    let native = home.join(".local/share/bottles/bottles/Directory");
    let sandbox = home.join(".var/app/com.usebottles.bottles/data/bottles/bottles/Directory");
    for prefix in [&native, &sandbox] {
        let original = prefix.join("drive_c/Games/steamapps/common/Among Us");
        fs::create_dir_all(&original).unwrap();
        write(&prefix.join("user.reg"), b"original");
        write(&prefix.join("bottle.yml"), b"Name: Directory");
        let selection = compat::LinuxSource::capture(&original).unwrap();
        fs::remove_dir(&original).unwrap();
        let context = selection.resolve(&original).unwrap();
        let spec = compat::build_program_spec(&game.join("helper.exe"), &game, &context);
        assert_eq!(spec.error, None);
        assert_eq!(spec.cwd, game);
        assert_eq!(
            spec.args.last().unwrap(),
            game.join("helper.exe").as_os_str()
        );
        assert_eq!(
            &spec.args[spec.args.len() - 5..spec.args.len() - 1],
            ["run", "-b", "Crew 雪", "-e"]
        );
        assert!(!spec.env.iter().any(|(key, _)| key == "WINEPREFIX"));
        if prefix == &sandbox {
            assert_eq!(spec.program, bin.join("flatpak"));
            assert_eq!(
                &spec.args[..5],
                [
                    "run",
                    "--env=WINEDLLOVERRIDES=version=n;dxgi=n,b;winhttp=n,b",
                    &format!("--cwd={}", game.display()),
                    "--command=bottles-cli",
                    "com.usebottles.bottles"
                ]
            );
        } else {
            assert_eq!(spec.program, bin.join("bottles-cli"));
        }
        fs::remove_file(prefix.join("bottle.yml")).unwrap();
        assert!(selection.resolve(&original).is_err());
    }
}
