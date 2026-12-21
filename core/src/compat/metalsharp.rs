use super::{
    find_binary, home_dir, runtime_from_bottle_path, wine_prefix_from_game, RuntimeContext,
};
use crate::game;
use crate::types::{Runtime, Store};
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

const FEX: &str = "MetalSharp-Wine.app/Contents/MacOS/wine";
const ROSETTA: &str = "MetalSharp-Wine-x86_64.app/Contents/MacOS/wine";
const MANAGED: [(Store, &str); 2] = [
    (Store::Steam, "prefix-steam"),
    (Store::Epic, "prefix-epiclauncher"),
];

fn absolute_env(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

fn managed_home() -> Option<PathBuf> {
    let root = absolute_env("METALSHARP_HOME")
        .or_else(|| home_dir().map(|dir| dir.join(".metalsharp")))?;
    Some(fs::canonicalize(&root).unwrap_or(root))
}

pub(super) fn managed_store(prefix: &Path) -> Option<Store> {
    let (store, _) = MANAGED.iter().find(|(_, name)| prefix.ends_with(name))?;
    (prefix.parent()? == managed_home()?).then_some(*store)
}

pub(super) fn is_managed_prefix(prefix: &Path) -> bool {
    managed_store(prefix).is_some()
}

pub(super) fn initialized(prefix: &Path) -> bool {
    prefix.is_absolute()
        && fs::symlink_metadata(prefix).is_ok_and(|m| m.is_dir() && !crate::profile::is_reparse(&m))
        && fs::symlink_metadata(prefix.join("drive_c"))
            .is_ok_and(|m| m.is_dir() && !crate::profile::is_reparse(&m))
        && fs::symlink_metadata(prefix.join("user.reg"))
            .is_ok_and(|m| m.is_file() && !crate::profile::is_reparse(&m))
}

fn executable(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    meta.is_file()
}

fn managed_launcher(root: &Path) -> Option<PathBuf> {
    let runtime = root.join("runtime");
    let facade = runtime.join("wine/bin/wine");
    if executable(&facade) {
        return Some(facade);
    }
    let active = std::env::var("METALSHARP_ACTIVE_RUNTIME")
        .ok()
        .filter(|value| !value.is_empty())
        .or_else(|| {
            let path = root.join("config/active-runtime");
            if !fs::symlink_metadata(&path).ok()?.is_file() {
                return None;
            }
            let mut value = String::new();
            fs::File::open(path)
                .ok()?
                .take(64)
                .read_to_string(&mut value)
                .ok()?;
            Some(value)
        });
    let builds: &[&str] = match active.as_deref().map(str::trim) {
        Some("regular") => &[ROSETTA],
        Some("fex") => &[FEX],
        _ => &[FEX, ROSETTA],
    };
    builds
        .iter()
        .map(|bundle| runtime.join(bundle))
        .find(|path| executable(path))
}

pub(super) fn launcher(runtime: Runtime) -> Option<PathBuf> {
    let bundle = match runtime {
        Runtime::Metalsharp => return managed_launcher(&managed_home()?),
        Runtime::MetalsharpFex => FEX,
        Runtime::MetalsharpRosetta => ROSETTA,
        _ => return None,
    };
    absolute_env("WINE")
        .filter(|path| path.ends_with(bundle))
        .into_iter()
        .chain(home_dir().map(|home| home.join("Applications").join(bundle)))
        .chain([Path::new("/Applications").join(bundle)])
        .find(|path| executable(path))
}

fn standalone() -> Option<Runtime> {
    let mut choices = [Runtime::MetalsharpFex, Runtime::MetalsharpRosetta];
    if absolute_env("WINE").is_some_and(|path| path.ends_with(ROSETTA)) {
        choices.reverse();
    }
    choices
        .into_iter()
        .find(|&runtime| launcher(runtime).is_some())
}

fn standalone_prefixes() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let home = home_dir();
    let games = home
        .as_ref()
        .and_then(|home| fs::read_dir(home.join("Games")).ok())
        .into_iter()
        .flatten()
        .take(64)
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path());
    let defaults = ["Games/steam", "Games/epic", "Games/my-prefix", ".wine"];
    let known = home
        .iter()
        .flat_map(|home| defaults.map(|name| home.join(name)));
    for prefix in absolute_env("WINEPREFIX")
        .into_iter()
        .chain(known)
        .chain(games)
    {
        let Ok(path) = prefix.canonicalize() else {
            continue;
        };
        if !roots.contains(&path)
            && !is_managed_prefix(&path)
            && runtime_from_bottle_path(&path) == Runtime::Wine
            && initialized(&path)
        {
            roots.push(path);
        }
    }
    roots
}

pub(crate) fn prefixes() -> Vec<(PathBuf, Store, Runtime)> {
    let mut result = Vec::new();
    if let Some(home) = managed_home() {
        for (store, name) in MANAGED {
            let prefix = home.join(name);
            if initialized(&prefix) {
                result.push((prefix, store, Runtime::Metalsharp));
            }
        }
    }
    if let Some(runtime) = standalone() {
        for prefix in standalone_prefixes() {
            let runtime = default_for_prefix(&prefix, runtime);
            result.push((prefix, Store::Manual, runtime));
        }
    }
    result
}

fn default_for_prefix(prefix: &Path, standalone: Runtime) -> Runtime {
    if prefix.ends_with("Games/steam")
        || prefix.ends_with("Games/epic")
        || prefix.ends_with("Games/my-prefix")
        || absolute_env("WINE").is_some_and(|path| path.ends_with(FEX) || path.ends_with(ROSETTA))
        || find_binary(&["wine", "wine64"]).is_none()
    {
        standalone
    } else {
        Runtime::Wine
    }
}

fn external_prefix(game: &Path, store: Store, runtime: Runtime) -> Option<(Runtime, PathBuf)> {
    let candidates = prefixes();
    let mut matches = candidates.into_iter().filter(|(prefix, kind, engine)| {
        if runtime.is_metalsharp()
            && (runtime == Runtime::Metalsharp) != (*engine == Runtime::Metalsharp)
        {
            return false;
        }
        [Store::Steam, Store::Epic].into_iter().any(|target| {
            (*kind == Store::Manual || *kind == target)
                && (store == Store::Manual || store == target)
                && game::metalsharp::registered(prefix, target, game)
        })
    });
    let (prefix, _, engine) = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    Some((
        if runtime.is_metalsharp() {
            runtime
        } else {
            engine
        },
        prefix,
    ))
}

pub(super) fn select(
    game: &Path,
    store: Store,
    runtime: Runtime,
    prefix: Option<&Path>,
) -> Option<(Runtime, Option<PathBuf>)> {
    if let Some(prefix) = prefix {
        if runtime.is_metalsharp() {
            let allowed = if runtime == Runtime::Metalsharp {
                managed_store(prefix)
                    .is_some_and(|target| store == Store::Manual || store == target)
            } else {
                !is_managed_prefix(prefix) && runtime_from_bottle_path(prefix) == Runtime::Wine
            };
            return Some((runtime, allowed.then(|| prefix.to_path_buf())));
        }
        if initialized(prefix) {
            let detected = default_for_prefix(prefix, standalone()?);
            return Some((detected, Some(prefix.to_path_buf())));
        }
        return None;
    }
    external_prefix(game, store, runtime).map(|(engine, prefix)| (engine, Some(prefix)))
}

pub(super) fn options(game: &Path, store: Store, current: Runtime) -> Vec<Runtime> {
    let managed = if let Some(prefix) = wine_prefix_from_game(game) {
        if runtime_from_bottle_path(&prefix) != Runtime::Wine || !initialized(&prefix) {
            return Vec::new();
        }
        is_managed_prefix(&prefix)
    } else if let Some((engine, _)) = external_prefix(game, store, current) {
        engine == Runtime::Metalsharp
    } else {
        return Vec::new();
    };
    let mut options = vec![current];
    if managed {
        if current != Runtime::Metalsharp && launcher(Runtime::Metalsharp).is_some() {
            options.push(Runtime::Metalsharp);
        }
    } else {
        if current != Runtime::Wine && find_binary(&["wine", "wine64"]).is_some() {
            options.push(Runtime::Wine);
        }
        for choice in [Runtime::MetalsharpFex, Runtime::MetalsharpRosetta] {
            if current != choice && launcher(choice).is_some() {
                options.push(choice);
            }
        }
    }
    options
}

pub(super) fn environment(ctx: &RuntimeContext, steam: bool) -> Vec<(OsString, OsString)> {
    let mut env = Vec::with_capacity(4);
    if let Some(prefix) = &ctx.prefix {
        env.push(("WINEPREFIX".into(), prefix.as_os_str().to_owned()));
    }
    if ctx.runtime == Runtime::Metalsharp {
        env.push(("MS_LINUXHOST".into(), "0".into()));
    }
    if std::env::var_os("WINEMSYNC").is_none() {
        env.push(("WINEMSYNC".into(), "1".into()));
    }
    if steam || std::env::var_os("GRAPHICS_BACKEND").is_none() {
        env.push((
            "GRAPHICS_BACKEND".into(),
            if steam { "dxmt" } else { "dxvk" }.into(),
        ));
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compat::{self, HostPlatform};
    use crate::process::{self, GAME_EXE};

    fn isolated_home() -> Option<PathBuf> {
        const ROOT: &str = "PERFECT_SYNC_METALSHARP_HOME";
        if let Some(home) = std::env::var_os(ROOT) {
            return Some(home.into());
        }
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let output = process::command(std::env::current_exe().unwrap())
            .args([
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .env(ROOT, &home)
            .env("HOME", &home)
            .env("METALSHARP_HOME", home.join("MetalSharp data 家"))
            .env("PATH", home.join("bin"))
            .env("WINEDLLOVERRIDES", "d3d11=n,b;winhttp=b")
            .env_remove("METALSHARP_ACTIVE_RUNTIME")
            .env_remove("WINEPREFIX")
            .env_remove("GRAPHICS_BACKEND")
            .env_remove("WINE")
            .output()
            .unwrap();
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        None
    }

    fn install(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"wine").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
    }

    fn init_prefix(path: &Path) {
        fs::create_dir_all(path.join("drive_c")).unwrap();
        fs::write(path.join("user.reg"), "WINE REGISTRY Version 2\n").unwrap();
    }

    fn make_game(game: &Path) {
        fs::create_dir_all(game).unwrap();
        let mut bytes = [0u8; 88];
        bytes[0..2].copy_from_slice(b"MZ");
        bytes[60] = 64;
        bytes[64..70].copy_from_slice(b"PE\0\0\x4c\x01");
        fs::write(game.join(GAME_EXE), bytes).unwrap();
    }

    #[test]
    fn standalone_choices_launch_the_managed_copy_and_pin_the_selected_engine() {
        let Some(home) = isolated_home() else { return };
        let prefix = home.join("Games/steam");
        init_prefix(&prefix);
        let source = prefix.join("drive_c/Program Files (x86)/Steam/steamapps/common/Among Us");
        make_game(&source);
        let fex = home.join("Applications").join(FEX);
        let regular = home.join("Applications").join(ROSETTA);
        let wine = home.join("bin/wine");
        for path in [&fex, &regular, &wine] {
            install(path);
        }
        let mac = HostPlatform::Macos;
        let detected = compat::resolve_for_host(&source, mac, None);
        assert_eq!(detected.runtime, Runtime::MetalsharpFex);
        assert_eq!(detected.launcher.as_ref(), Some(&fex));
        assert!(prefixes()
            .iter()
            .any(|(path, _, engine)| path == &prefix && *engine == detected.runtime));
        assert_eq!(
            options(&source, Store::Steam, detected.runtime),
            [
                Runtime::MetalsharpFex,
                Runtime::Wine,
                Runtime::MetalsharpRosetta
            ]
        );
        let generic = compat::resolve_for_host(&source, mac, Some(Runtime::Wine));
        assert_eq!(generic.launcher, Some(wine));
        let workspace = home.join("Managed 雪/profile/current");
        for (engine, executable) in [
            (Runtime::MetalsharpFex, &fex),
            (Runtime::MetalsharpRosetta, &regular),
        ] {
            let ctx = compat::resolve_for_host(&source, mac, Some(engine));
            let spec = compat::build_launch_spec(&workspace, &ctx);
            assert_eq!(spec.error, None);
            assert_eq!(spec.program.as_path(), executable);
            assert_eq!(spec.cwd, workspace);
            assert_eq!(spec.args, [workspace.join(GAME_EXE).into_os_string()]);
            assert!(spec
                .env
                .contains(&("WINEPREFIX".into(), prefix.as_os_str().to_owned())));
            assert!(spec.env.contains(&(
                "WINEDLLOVERRIDES".into(),
                "d3d11=n,b;winhttp=b;winhttp=n,b".into()
            )));
            assert!(spec
                .env
                .contains(&("GRAPHICS_BACKEND".into(), "dxvk".into())));
            assert!(!spec.env.iter().any(|(key, _)| key == "CX_BOTTLE"));
        }
        let cross = home.join("Library/Application Support/CrossOver/Bottles/AU");
        init_prefix(&cross);
        let other = cross.join("drive_c/Games/Among Us");
        assert_eq!(
            compat::resolve_for_host(&other, mac, None).runtime,
            Runtime::Crossover
        );
        assert!(options(&other, Store::Steam, Runtime::Wine).is_empty());
        assert!(compat::validate_metalsharp(&compat::resolve_for_host(
            &other,
            mac,
            Some(Runtime::MetalsharpFex)
        ))
        .is_err());
        fs::remove_file(prefix.join("user.reg")).unwrap();
        assert!(compat::build_launch_spec(&workspace, &detected)
            .error
            .unwrap()
            .contains("prefix"));
    }

    #[test]
    fn managed_runtime_tracks_the_active_build_without_switching_to_standalone() {
        let Some(home) = isolated_home() else { return };
        let root = home.join("MetalSharp data 家");
        let prefix = root.join("prefix-epiclauncher");
        init_prefix(&prefix);
        let source = prefix.join("drive_c/Games/Crew");
        make_game(&source);
        let fex = root.join("runtime").join(FEX);
        let regular = root.join("runtime").join(ROSETTA);
        let facade = root.join("runtime/wine/bin/wine");
        let active = root.join("config/active-runtime");
        fs::create_dir_all(active.parent().unwrap()).unwrap();
        install(&home.join("Applications").join(FEX));
        install(&fex);
        fs::write(&active, "regular\n").unwrap();
        let detect = || compat::resolve_for_host(&source, HostPlatform::Macos, None);
        let ctx = detect();
        assert_eq!(ctx.runtime, Runtime::Metalsharp);
        assert_eq!(ctx.prefix.as_ref(), Some(&prefix));
        assert_eq!(compat::source_store(&source, &ctx), Store::Epic);
        assert!(compat::build_launch_spec(&source, &ctx)
            .error
            .unwrap()
            .contains("active Wine runtime"));
        install(&regular);
        assert_eq!(detect().launcher, Some(regular));
        fs::write(&active, "fex\n").unwrap();
        assert_eq!(detect().launcher, Some(fex));
        install(&facade);
        let ctx = detect();
        assert_eq!(
            options(&source, Store::Epic, ctx.runtime),
            [Runtime::Metalsharp]
        );
        let game = home.join("profiles/crew/current");
        let helper = game.join("EpicGamesStarter.exe");
        let spec = compat::build_program_spec(&helper, &game, &ctx);
        assert_eq!(spec.error, None);
        assert_eq!(spec.program, facade);
        assert_eq!(spec.args, [helper.into_os_string()]);
        assert!(spec.env.contains(&("MS_LINUXHOST".into(), "0".into())));
        assert!(spec
            .env
            .contains(&("WINEPREFIX".into(), prefix.into_os_string())));
        assert!(spec.env.iter().any(|(key, value)| key == "WINEDLLOVERRIDES"
            && value.to_string_lossy().ends_with("winhttp=n,b")));
        #[cfg(target_os = "macos")]
        assert!(game::locate_all().iter().any(|game| game.path == source
            && game.store == Store::Epic
            && game.runtime == Runtime::Metalsharp));
    }

    #[cfg(unix)]
    #[test]
    fn registered_external_epic_game_keeps_its_prefix_until_the_manifest_is_removed() {
        use std::os::unix::fs::symlink;
        let Some(home) = isolated_home() else { return };
        let root = home.join("External drive");
        fs::create_dir_all(&root).unwrap();
        symlink(&root, home.join("MetalSharp data 家")).unwrap();
        let prefix = root.join("prefix-epiclauncher");
        init_prefix(&prefix);
        install(&root.join("runtime/wine/bin/wine"));
        let game = root.join("Library/Crew");
        make_game(&game);
        let devices = prefix.join("dosdevices");
        fs::create_dir_all(&devices).unwrap();
        symlink(root.join("Library"), devices.join("y:")).unwrap();
        let manifest =
            prefix.join("drive_c/ProgramData/Epic/EpicGamesLauncher/Data/Manifests/au.item");
        fs::create_dir_all(manifest.parent().unwrap()).unwrap();
        fs::write(
            &manifest,
            r#"{"DisplayName":"Among Us","InstallLocation":"Y:\\Crew"}"#,
        )
        .unwrap();
        let ctx = compat::resolve_for_host(&game, HostPlatform::Macos, None);
        assert_eq!(ctx.runtime, Runtime::Metalsharp);
        assert_eq!(ctx.prefix, Some(prefix));
        assert_eq!(compat::source_store(&game, &ctx), Store::Epic);
        assert!(compat::validate_metalsharp(&ctx).is_ok());
        fs::remove_file(manifest).unwrap();
        let stale = compat::resolve_for_host(&game, HostPlatform::Macos, Some(ctx.runtime));
        assert!(compat::build_launch_spec(&game, &stale)
            .error
            .unwrap()
            .contains("prefix"));
    }
}
