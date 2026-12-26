use perfect_sync_core::compat;
use perfect_sync_core::loader;
use perfect_sync_core::process::{self, GAME_EXE};
use perfect_sync_core::types::Runtime;
use std::fs;
use std::path::PathBuf;

#[test]
fn current_platform_synchronizes_a_selected_game_folder() {
    let temp = tempfile::tempdir().unwrap();
    let game = platform_game_path(temp.path());
    fs::create_dir_all(game.join("BepInEx/plugins")).unwrap();
    fs::write(game.join(GAME_EXE), b"MZ").unwrap();
    fs::write(game.join("BepInEx/plugins/unmanaged.dll"), b"unmanaged").unwrap();
    fs::write(game.join("BepInEx/plugins/managed-stale.dll"), b"managed").unwrap();
    fs::write(
        game.join("BepInEx/plugins/.perfectsync-managed.json"),
        br#"{"names":["managed-stale.dll"]}"#,
    )
    .unwrap();

    let profiles = temp.path().join("profiles");
    let profile_plugins = loader::profile_plugins_dir(&profiles, "crew");
    fs::create_dir_all(&profile_plugins).unwrap();
    fs::write(profile_plugins.join("Current.dll"), b"current").unwrap();

    loader::sync_profile_plugins(&profiles, "crew", &game).unwrap();
    assert_eq!(
        fs::read(game.join("BepInEx/plugins/Current.dll")).unwrap(),
        b"current"
    );
    assert_eq!(
        fs::read(game.join("BepInEx/plugins/unmanaged.dll")).unwrap(),
        b"unmanaged"
    );
    assert!(!game.join("BepInEx/plugins/managed-stale.dll").exists());

    let ctx = compat::resolve_with_hint(&game, platform_runtime_hint());
    assert_eq!(ctx.runtime, expected_runtime());

    if let Some(prefix) = &ctx.prefix {
        fs::create_dir_all(prefix).unwrap();
        fs::write(prefix.join("user.reg"), "WINE REGISTRY Version 2\n").unwrap();
        compat::register_winhttp_override(prefix).unwrap();
        assert!(compat::has_winhttp_override(prefix));
    }

    let spec = compat::build_launch_spec(&game, &ctx);
    assert_eq!(spec.cwd, game);
    assert!(!spec.program.as_os_str().is_empty());
}

fn platform_game_path(root: &std::path::Path) -> PathBuf {
    if cfg!(target_os = "windows") {
        root.join("Among Us")
    } else if cfg!(target_os = "linux") {
        root.join("steamapps/common/Among Us")
    } else {
        root.join("Library/Application Support/CrossOver/Bottles/AU/drive_c/Games/Among Us")
    }
}

fn platform_runtime_hint() -> Option<Runtime> {
    if cfg!(target_os = "macos") {
        Some(Runtime::Crossover)
    } else {
        None
    }
}

fn expected_runtime() -> Runtime {
    if cfg!(target_os = "windows") {
        Runtime::Native
    } else if cfg!(target_os = "linux") {
        Runtime::Proton
    } else {
        Runtime::Crossover
    }
}

#[test]
fn unavailable_runtime_or_prefix_stops_before_starting_game_or_helper() {
    let game = PathBuf::from("/managed/current");
    for runtime in [
        Runtime::Wine,
        Runtime::Whisky,
        Runtime::Crossover,
        Runtime::Bottles,
        Runtime::Proton,
        Runtime::Metalsharp,
        Runtime::MetalsharpFex,
        Runtime::MetalsharpRosetta,
    ] {
        let mut ctx = compat::RuntimeContext {
            host: compat::HostPlatform::Other,
            runtime,
            prefix: Some(PathBuf::from("/selected/bottle")),
            launcher: None,
            launcher_args: Vec::new(),
            steam: None,
        };
        let spec = compat::build_launch_spec(&game, &ctx);
        assert!(spec.error.is_some(), "{runtime:?}");
        assert_eq!(
            process::launch(&spec).unwrap_err().kind(),
            std::io::ErrorKind::InvalidInput
        );
        ctx.launcher = Some(PathBuf::from("/selected/launcher"));
        ctx.prefix = None;
        let spec = compat::build_program_spec(&game.join("helper.exe"), &game, &ctx);
        assert!(spec.error.is_some(), "{runtime:?}");
        assert_eq!(
            process::launch_interactive(&spec).unwrap_err().kind(),
            std::io::ErrorKind::InvalidInput
        );
    }
}

#[test]
fn proton_uses_saved_tool_and_steam_client_not_neighboring_game_scripts() {
    const CHILD: &str = "PERFECT_SYNC_PROTON_FIXTURE";
    const TEST: &str = "proton_uses_saved_tool_and_steam_client_not_neighboring_game_scripts";
    let Some(home) = std::env::var_os(CHILD).map(PathBuf::from) else {
        let temp = tempfile::tempdir().unwrap();
        let output = process::command(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture"])
            .env(CHILD, temp.path())
            .env("HOME", temp.path())
            .env(
                "STEAM_COMPAT_CLIENT_INSTALL_PATH",
                temp.path().join("Steam Client"),
            )
            .env(
                "STEAM_COMPAT_TOOL_PATHS",
                temp.path().join("Explicit Proton"),
            )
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
    let home = home.canonicalize().unwrap();
    let library = home.join("Second Library");
    let source = library.join("steamapps/common/Among Us");
    let compatdata = library.join("steamapps/compatdata/945360");
    let managed = home.join("managed/current");
    let neighbor = library.join("steamapps/common/Other Game");
    fs::create_dir_all(&source).unwrap();
    fs::create_dir_all(compatdata.join("pfx/drive_c")).unwrap();
    fs::write(compatdata.join("pfx/user.reg"), "registry").unwrap();
    fs::create_dir_all(&neighbor).unwrap();
    fs::write(neighbor.join("proton"), b"unrelated").unwrap();
    fs::write(
        library.join("steamapps/appmanifest_945360.acf"),
        r#""installdir" "Among Us""#,
    )
    .unwrap();
    let install = |tool: &std::path::Path| {
        fs::create_dir_all(tool).unwrap();
        let proton = tool.join("proton");
        fs::write(&proton, b"chosen").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(proton, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::write(
            tool.join("toolmanifest.vdf"),
            r#""manifest" { "commandline" "/proton %verb%" }"#,
        )
        .unwrap();
    };
    let configure = |steam: &std::path::Path, tool: &std::path::Path| {
        fs::write(
            compatdata.join("config_info"),
            format!(
                "10.0-1\nfonts\n{}\n{}\n",
                tool.join("files/lib").display(),
                steam.display()
            ),
        )
        .unwrap();
    };
    let resolve =
        || compat::resolve_for_host(&source, compat::HostPlatform::Linux, Some(Runtime::Proton));
    let steam = home.join("Steam Client");
    let selected = steam.join("steamapps/common/Proton Selected");
    let explicit = home.join("Explicit Proton");
    let rogue = home.join("Unregistered Client");
    let rogue_tool = rogue.join("steamapps/common/Proton Selected");
    let secondary = library.join("steamapps/common/Proton Secondary");
    for tool in [&selected, &explicit, &rogue_tool, &secondary] {
        install(tool);
    }
    let registration = steam.join("steamapps/libraryfolders.vdf");
    let vdf = format!(
        "\"path\" \"{}\"",
        library.to_str().unwrap().replace('\\', "\\\\")
    );
    fs::write(&registration, "").unwrap();
    configure(&steam, &selected);
    assert!(compat::build_launch_spec(&managed, &resolve())
        .error
        .is_some());
    fs::write(&registration, &vdf).unwrap();
    fs::write(
        steam.join("steamapps/appmanifest_100.acf"),
        r#""installdir" "Proton Selected""#,
    )
    .unwrap();
    let ctx = resolve();
    let spec = compat::build_launch_spec(&managed, &ctx);
    assert_eq!(spec.error, None);
    assert_eq!(spec.program, selected.join("proton"));
    assert_eq!(
        spec.args,
        ["run".into(), managed.join(GAME_EXE).into_os_string()]
    );
    for (key, path) in [
        ("STEAM_COMPAT_CLIENT_INSTALL_PATH", &steam),
        ("STEAM_COMPAT_DATA_PATH", &compatdata),
    ] {
        assert!(spec
            .env
            .iter()
            .any(|(k, v)| k == key && v == path.as_os_str()));
    }
    configure(&steam, &explicit);
    assert_eq!(resolve().launcher, Some(explicit.join("proton")));
    configure(&rogue, &rogue_tool);
    assert!(compat::build_launch_spec(&managed, &ctx).error.is_some());
    assert!(resolve().launcher.is_none());
    for invalid in [&rogue_tool, &neighbor, &secondary] {
        configure(&steam, invalid);
        assert!(resolve().launcher.is_none());
    }
    fs::write(
        library.join("steamapps/appmanifest_101.acf"),
        r#""installdir" "Proton Secondary""#,
    )
    .unwrap();
    assert_eq!(resolve().launcher, Some(secondary.join("proton")));
    configure(&steam, &selected);
    fs::remove_file(selected.join("proton")).unwrap();
    assert!(compat::build_launch_spec(&managed, &resolve())
        .error
        .is_some());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(rogue_tool.join("proton"), selected.join("proton")).unwrap();
        assert!(resolve().launcher.is_none());
    }
    fs::remove_file(compatdata.join("config_info")).unwrap();
    let fallback = compat::build_launch_spec(&managed, &resolve());
    assert_eq!(fallback.error, None);
    assert_eq!(fallback.program, explicit.join("proton"));
    assert!(fallback.env.iter().any(|(key, value)| {
        key == "STEAM_COMPAT_CLIENT_INSTALL_PATH" && value == steam.as_os_str()
    }));
    let flatpak = home.join(".var/app/com.valvesoftware.Steam/data/Steam/steamapps");
    fs::create_dir_all(&flatpak).unwrap();
    fs::write(flatpak.join("libraryfolders.vdf"), vdf).unwrap();
    assert!(resolve().launcher.is_none());
    fs::write(registration, "").unwrap();
    assert!(resolve().launcher.is_none());
}

#[cfg(unix)]
#[test]
fn drive_alias_keeps_the_canonical_bottle_and_managed_game_separate() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let prefix = temp.path().join("CrossOver/Bottles/Selected Bottle");
    let source = prefix.join("drive_c/Steam/steamapps/common/Among Us");
    let alias = prefix.join("dosdevices/c:");
    fs::create_dir_all(&source).unwrap();
    fs::create_dir_all(alias.parent().unwrap()).unwrap();
    symlink("../drive_c", &alias).unwrap();
    let mut ctx = compat::resolve_for_host(
        &alias.join("Steam/steamapps/common/Among Us"),
        compat::HostPlatform::Macos,
        None,
    );
    assert_eq!(ctx.runtime, Runtime::Crossover);
    assert_eq!(ctx.prefix, Some(prefix.canonicalize().unwrap()));
    ctx.launcher = Some(
        temp.path()
            .join("CrossOver.app/Contents/SharedSupport/CrossOver/bin/wine"),
    );
    let game = temp.path().join("Managed Profile");
    let spec = compat::build_launch_spec(&game, &ctx);
    assert_eq!(spec.cwd, game);
    assert_eq!(spec.args.last().unwrap(), game.join(GAME_EXE).as_os_str());
    assert!(spec
        .env
        .iter()
        .any(|(key, value)| key == "CX_BOTTLE" && value == "Selected Bottle"));
}

#[cfg(unix)]
#[test]
fn stop_rejects_a_link_to_a_neighboring_game() {
    let root = tempfile::tempdir().unwrap();
    let neighbor = root.path().join("other");
    fs::create_dir(&neighbor).unwrap();
    fs::write(neighbor.join(GAME_EXE), b"other").unwrap();
    std::os::unix::fs::symlink(neighbor.join(GAME_EXE), root.path().join(GAME_EXE)).unwrap();
    assert_eq!(
        process::terminate_game_dir(root.path()).unwrap_err().kind(),
        std::io::ErrorKind::InvalidInput
    );
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
#[test]
fn stop_leaves_same_name_descendant_and_argument_only_neighbor_alive() {
    use std::time::{Duration, Instant};

    const ROLE: &str = "PERFECT_SYNC_SCOPED_STOP_ROLE";
    const TEST: &str = "stop_leaves_same_name_descendant_and_argument_only_neighbor_alive";
    if let Ok(role) = std::env::var(ROLE) {
        if role == "parent" {
            let executable = std::env::current_exe().unwrap();
            let second = executable
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("second")
                .join(GAME_EXE);
            let mut child = process::command(&second)
                .env(ROLE, "child")
                .args(["--exact", TEST])
                .arg(executable)
                .spawn()
                .unwrap();
            child.wait().unwrap();
        } else {
            std::thread::sleep(Duration::from_secs(15));
        }
        return;
    }

    let temp = tempfile::tempdir().unwrap();
    let first = temp.path().join("first 雪");
    let second = temp.path().join("second");
    for dir in [&first, &second] {
        fs::create_dir(dir).unwrap();
        fs::copy(std::env::current_exe().unwrap(), dir.join(GAME_EXE)).unwrap();
    }
    let mut parent = process::command(first.join(GAME_EXE))
        .env(ROLE, "parent")
        .args(["--exact", TEST])
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !process::try_is_game_dir_running(&second).unwrap() {
        assert!(Instant::now() < deadline);
        assert!(parent.try_wait().unwrap().is_none());
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(process::try_is_game_dir_running(&first).unwrap());
    let stopped = process::terminate_game_dir(&first);
    if stopped.is_err() {
        let _ = parent.kill();
    }
    parent.wait().unwrap();
    let still_running = process::try_is_game_dir_running(&second);
    let cleanup = process::terminate_game_dir(&second);
    assert!(stopped.unwrap());
    assert!(still_running.unwrap());
    assert!(cleanup.unwrap());
    assert!(!process::try_is_game_dir_running(&first).unwrap());
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
#[test]
fn stop_refuses_ambiguous_workspace_owners() {
    use std::time::{Duration, Instant};

    const CHILD: &str = "PERFECT_SYNC_AMBIGUOUS_GAME";
    const TEST: &str = "stop_refuses_ambiguous_workspace_owners";
    if let Some(ready) = std::env::var_os(CHILD) {
        fs::write(ready, b"ready").unwrap();
        std::io::stdin().read_line(&mut String::new()).unwrap();
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let game = temp.path().join(GAME_EXE);
    fs::copy(std::env::current_exe().unwrap(), &game).unwrap();
    let mut children = ["first", "second"].map(|name| {
        process::command(&game)
            .env(CHILD, temp.path().join(name))
            .args(["--exact", TEST])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !temp.path().join("first").exists() || !temp.path().join("second").exists() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(process::try_is_game_dir_running(temp.path()).unwrap());
    assert!(process::terminate_game_dir(temp.path()).is_err());
    for child in &mut children {
        assert!(child.try_wait().unwrap().is_none());
        assert!(child.wait().unwrap().success());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn running_game_remains_visible_after_unlink() {
    let temp = tempfile::tempdir().unwrap();
    let game = temp.path().join(GAME_EXE);
    fs::copy("/bin/sleep", &game).unwrap();
    let mut child = process::command(&game).arg("15").spawn().unwrap();
    fs::remove_file(&game).unwrap();
    let detected = process::try_is_game_dir_running(temp.path());
    let stopped = process::terminate_game_dir(temp.path());
    if child.try_wait().unwrap().is_none() {
        child.kill().unwrap();
    }
    child.wait().unwrap();
    assert!(detected.unwrap());
    assert!(stopped.unwrap());
    assert!(!process::try_is_game_dir_running(temp.path()).unwrap());
}

#[cfg(unix)]
#[test]
fn failed_launcher_group_stays_live_until_delayed_handoff_exits() {
    use std::time::{Duration, Instant};

    for launch in [process::launch, process::launch_interactive] {
        let temp = tempfile::tempdir().unwrap();
        let pending = temp.path().join("pending");
        fs::write(&pending, b"waiting").unwrap();
        let spec = process::LaunchSpec {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                "(while test -f pending; do sleep 0.05; done; : > handed-off) & exit 1".into(),
            ],
            cwd: temp.path().to_owned(),
            env: Vec::new(),
            error: None,
        };
        let mut wrapper = launch(&spec).unwrap();
        assert!(!wrapper.child.wait().unwrap().success());
        let alive = wrapper.handoff.is_active();
        fs::remove_file(pending).unwrap();
        assert!(alive.unwrap());
        let deadline = Instant::now() + Duration::from_secs(5);
        while wrapper.handoff.is_active().unwrap() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(temp.path().join("handed-off").is_file());
    }
}

#[cfg(unix)]
#[test]
fn detached_handoff_survives_dispatcher_exit_until_the_last_child_exits() {
    use std::time::{Duration, Instant};
    const PHASE: &str = "PERFECT_SYNC_TEST_DETACHED_LAUNCH";
    const NAME: &str = "detached_handoff_survives_dispatcher_exit_until_the_last_child_exits";
    let deadline = Instant::now() + Duration::from_secs(10);
    match std::env::var(PHASE).as_deref() {
        Ok("dispatcher") => {
            let mut child = process::command(std::env::current_exe().unwrap())
                .env(PHASE, "child")
                .args(["--exact", NAME])
                .spawn()
                .unwrap();
            while !std::path::Path::new("detached").exists() {
                if child.try_wait().unwrap().is_some() || Instant::now() >= deadline {
                    std::process::exit(2);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            std::process::exit(1);
        }
        Ok("child") => {
            unsafe extern "C" {
                fn setsid() -> i32;
            }
            assert!(unsafe { setsid() } > 0);
            fs::write("detached", b"waiting").unwrap();
            while std::path::Path::new("pending").exists() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            fs::write("finished", b"done").unwrap();
            return;
        }
        _ => {}
    }
    let temp = tempfile::tempdir().unwrap();
    let pending = temp.path().join("pending");
    fs::write(&pending, b"hold").unwrap();
    let mut launcher = process::launch(&process::LaunchSpec {
        program: std::env::current_exe().unwrap(),
        args: vec!["--exact".into(), NAME.into()],
        cwd: temp.path().to_path_buf(),
        env: vec![(PHASE.into(), "dispatcher".into())],
        error: None,
    })
    .unwrap();
    assert_eq!(launcher.child.wait().unwrap().code(), Some(1));
    let protected = launcher.handoff.is_active();
    fs::remove_file(pending).unwrap();
    assert!(protected.unwrap());
    while launcher.handoff.is_active().unwrap() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(temp.path().join("finished").is_file());
}

#[test]
fn launch_specs_keep_spaces_and_unicode_structured() {
    let game = PathBuf::from("C:/Games/雪 Space/Among Us");
    let ctx = compat::RuntimeContext {
        host: compat::HostPlatform::Other,
        runtime: Runtime::Wine,
        prefix: Some(PathBuf::from("/selected/prefix")),
        launcher: Some(PathBuf::from("wine")),
        launcher_args: Vec::new(),
        steam: None,
    };
    let spec = compat::build_launch_spec(&game, &ctx);
    assert_eq!(spec.args, vec![game.join(GAME_EXE).into_os_string()]);
    assert_eq!(spec.program, PathBuf::from("wine"));
    assert_eq!(spec.error, None);
}

#[cfg(unix)]
#[test]
fn launch_specs_preserve_non_utf8_paths_as_os_strings() {
    use perfect_sync_core::compat::{HostPlatform, RuntimeContext};
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let prefix = PathBuf::from(OsString::from_vec(b"/tmp/wine-\xff".to_vec()));
    let game = prefix.join("drive_c/Among Us");
    let ctx = RuntimeContext {
        host: HostPlatform::Linux,
        runtime: Runtime::Wine,
        prefix: Some(prefix.clone()),
        launcher: Some(PathBuf::from("/usr/bin/wine")),
        launcher_args: Vec::new(),
        steam: None,
    };
    let spec = compat::build_launch_spec(&game, &ctx);

    assert_eq!(spec.args.last().unwrap(), game.join(GAME_EXE).as_os_str());
    assert!(spec
        .env
        .iter()
        .any(|(key, value)| key == "WINEPREFIX" && value == prefix.as_os_str()));
}
