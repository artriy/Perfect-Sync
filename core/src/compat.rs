//! Cross-platform launch + loader compatibility.
//!
//! Among Us is a Windows-only Unity build, so the BepInEx Doorstop files we
//! install are always the Windows pack. What changes per host is how the game
//! runs: native on Windows, through Steam Proton on Linux, or through a
//! Wine-based bottle manager. Runtime classification is separate from launcher
//! discovery so every host branch can be tested on every build machine.

use crate::process::{LaunchSpec, GAME_EXE};
use crate::types::{Runtime, Store};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

mod bottles;
pub(crate) mod metalsharp;
mod proton;

/// Among Us Steam app id (its Proton prefix lives at `compatdata/<id>/pfx`).
pub const STEAM_APP_ID: &str = "945360";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostPlatform {
    Windows,
    Linux,
    Macos,
    Other,
}

pub const fn current_host() -> HostPlatform {
    if cfg!(target_os = "windows") {
        HostPlatform::Windows
    } else if cfg!(target_os = "linux") {
        HostPlatform::Linux
    } else if cfg!(target_os = "macos") {
        HostPlatform::Macos
    } else {
        HostPlatform::Other
    }
}

/// How (and where) a given game dir should be launched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeContext {
    pub host: HostPlatform,
    pub runtime: Runtime,
    /// Wine prefix (the dir holding `user.reg`): Proton's `compatdata/<id>/pfx`
    /// or a Wine/CrossOver/Whisky/Bottles bottle. `None` on native Windows.
    pub prefix: Option<PathBuf>,
    /// Binary used to start the selected executable (`proton`, `wine`, etc.).
    /// `None` means runtime discovery failed.
    pub launcher: Option<PathBuf>,
    /// Arguments which select the launcher/bottle, before the game-specific args.
    pub launcher_args: Vec<OsString>,
    pub steam: Option<SteamEnvironment>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SteamEnvironment {
    client: PathBuf,
    tool: PathBuf,
    dependency: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum LinuxSource {
    Proton { client: PathBuf },
    Wine { prefix: PathBuf },
    Bottles { prefix: PathBuf },
}

impl LinuxSource {
    pub fn capture(source: &Path) -> Result<Self, String> {
        let (runtime, prefix) = classify_runtime(source, HostPlatform::Linux, None);
        if runtime == Runtime::Proton {
            let roots = crate::game::linux_steam_roots();
            let steam = proton::registration(&roots, source, None)?;
            return Ok(Self::Proton {
                client: steam.root.path.clone(),
            });
        }
        let prefix = prefix
            .or_else(default_wine_prefix)
            .filter(|path| path.is_absolute())
            .ok_or("Select an absolute Wine prefix for this game.")?;
        match runtime {
            Runtime::Wine => Ok(Self::Wine { prefix }),
            Runtime::Bottles => Ok(Self::Bottles { prefix }),
            _ => Err("Select a game in a Linux Wine, Bottles or Proton installation.".into()),
        }
    }

    pub fn runtime(&self) -> Runtime {
        match self {
            Self::Proton { .. } => Runtime::Proton,
            Self::Wine { .. } => Runtime::Wine,
            Self::Bottles { .. } => Runtime::Bottles,
        }
    }

    pub fn resolve(&self, source: &Path) -> Result<RuntimeContext, String> {
        let prefix = match self {
            Self::Proton { client } => return proton::resolve(source, Some(client)),
            Self::Wine { prefix } | Self::Bottles { prefix } => prefix,
        };
        if wine_prefix_from_game(source).is_some_and(|path| !crate::game::same_path(&path, prefix))
        {
            return Err(
                "The game no longer belongs to the saved Wine prefix. Select it again.".into(),
            );
        }
        resolve_linux_wine(self.runtime(), prefix)
    }
}

fn resolve_linux_wine(runtime: Runtime, prefix: &Path) -> Result<RuntimeContext, String> {
    if !prefix.is_absolute()
        || !prefix.join("drive_c").is_dir()
        || !prefix.join("user.reg").is_file()
    {
        return Err(format!("The selected Wine prefix is missing or not initialized: {}. Restore it before playing.", prefix.display()));
    }
    let (launcher, launcher_args) = if runtime == Runtime::Bottles {
        if !prefix.join("bottle.yml").is_file() {
            return Err(
                "The selected Bottles configuration is missing. Restore the bottle and try again."
                    .into(),
            );
        }
        bottles::resolve(
            prefix,
            find_binary(&["bottles-cli"]),
            find_binary(&["flatpak"]),
        )?
    } else {
        let wine = find_binary(&["wine", "wine64"])
            .ok_or("Could not find Wine. Install Wine, then retry.")?;
        (wine, Vec::new())
    };
    Ok(RuntimeContext {
        host: HostPlatform::Linux,
        runtime,
        prefix: Some(prefix.to_owned()),
        launcher: Some(launcher),
        launcher_args,
        steam: None,
    })
}

fn normalized(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").to_lowercase()
}

fn is_bottle_runtime(runtime: Runtime) -> bool {
    matches!(
        runtime,
        Runtime::Wine | Runtime::Crossover | Runtime::Whisky | Runtime::Bottles
    )
}

fn runtime_from_bottle_path(path: &Path) -> Runtime {
    let p = normalized(path);
    if p.contains("/crossover/bottles/") {
        Runtime::Crossover
    } else if p.contains("com.isaacmarovitz.whisky") || p.contains("/whisky/bottles/") {
        Runtime::Whisky
    } else if p.contains("com.usebottles.bottles") || p.contains("/bottles/bottles/") {
        Runtime::Bottles
    } else {
        Runtime::Wine
    }
}

/// Classify a path without probing installed launcher binaries. `hint` is the
/// runtime persisted when the user picked an auto-detected install; structural
/// bottle detection still wins over the generic `steamapps` marker.
pub fn classify_runtime(
    game_dir: &Path,
    host: HostPlatform,
    hint: Option<Runtime>,
) -> (Runtime, Option<PathBuf>) {
    if host == HostPlatform::Windows {
        return (Runtime::Native, None);
    }

    // Canonicalization follows Wine's `dosdevices/c:` links when available.
    // Nonexistent paths (including pure test fixtures) keep their original form.
    let canonical = fs::canonicalize(game_dir).ok();
    let structural = canonical.as_deref().unwrap_or(game_dir);
    let prefix = wine_prefix_from_game(structural);
    if host == HostPlatform::Macos {
        if let Some(selected) = hint.filter(|runtime| runtime.is_metalsharp()) {
            return (selected, prefix);
        }
        if hint.is_none() && prefix.as_deref().is_some_and(metalsharp::is_managed_prefix) {
            return (Runtime::Metalsharp, prefix);
        }
    }
    if let Some(prefix) = prefix {
        let detected = if host == HostPlatform::Linux && prefix.join("bottle.yml").is_file() {
            Runtime::Bottles
        } else {
            runtime_from_bottle_path(structural)
        };
        let runtime = hint.filter(|r| is_bottle_runtime(*r)).unwrap_or(detected);
        return (runtime, Some(prefix));
    }

    let p = normalized(structural);
    if host == HostPlatform::Linux
        && (hint == Some(Runtime::Proton)
            || (p.contains("/steamapps/") && !hint.is_some_and(is_bottle_runtime)))
    {
        return (Runtime::Proton, proton_prefix_from_game(structural));
    }

    // macOS has no Steam Proton. A manually selected Windows game outside a
    // recognizable bottle is treated as Wine and produces actionable guidance
    // if no Wine launcher can be found.
    let runtime = hint
        .filter(|r| is_bottle_runtime(*r))
        .unwrap_or(Runtime::Wine);
    (runtime, None)
}

/// Resolve the current host with no persisted runtime hint.
pub fn resolve(game_dir: &Path) -> RuntimeContext {
    resolve_with_hint(game_dir, None)
}

/// Resolve the current host, honoring a runtime saved for this exact game path.
pub fn resolve_with_hint(game_dir: &Path, hint: Option<Runtime>) -> RuntimeContext {
    resolve_for_host(game_dir, current_host(), hint)
}

/// Host-injectable resolver used by the real entrypoint and cross-platform tests.
pub fn resolve_for_host(
    game_dir: &Path,
    host: HostPlatform,
    hint: Option<Runtime>,
) -> RuntimeContext {
    resolve_install(game_dir, host, hint, Store::Manual)
}

pub fn resolve_source(game_dir: &Path, store: Store, runtime: Runtime) -> RuntimeContext {
    resolve_install(game_dir, current_host(), Some(runtime), store)
}

fn resolve_install(
    game_dir: &Path,
    host: HostPlatform,
    hint: Option<Runtime>,
    store: Store,
) -> RuntimeContext {
    let (mut runtime, mut prefix) = classify_runtime(game_dir, host, hint);
    let selection = if host == HostPlatform::Macos
        && (runtime.is_metalsharp()
            || runtime == Runtime::Wine && (hint.is_none() || prefix.is_none()))
    {
        metalsharp::select(game_dir, store, runtime, prefix.as_deref())
    } else {
        metalsharp::Selection::Default
    };
    match selection {
        metalsharp::Selection::Bound(selected, selected_prefix) => {
            if hint.is_none() {
                runtime = selected;
            }
            prefix = Some(selected_prefix);
        }
        metalsharp::Selection::Rejected => prefix = None,
        metalsharp::Selection::Default if runtime == Runtime::Wine && prefix.is_none() => {
            prefix = default_wine_prefix();
        }
        metalsharp::Selection::Default => {}
    }
    if host == HostPlatform::Linux {
        let result = match runtime {
            Runtime::Proton => proton::resolve(game_dir, None),
            Runtime::Wine | Runtime::Bottles => prefix
                .as_deref()
                .ok_or_else(|| "No Wine prefix selected.".to_string())
                .and_then(|path| resolve_linux_wine(runtime, path)),
            _ => Err("Unsupported Linux runtime.".into()),
        };
        return result.unwrap_or(RuntimeContext {
            host,
            runtime,
            prefix: None,
            launcher: None,
            launcher_args: Vec::new(),
            steam: None,
        });
    }
    let (launcher, launcher_args) = find_launcher(runtime, prefix.as_deref());
    RuntimeContext {
        host,
        runtime,
        prefix,
        launcher,
        launcher_args,
        steam: None,
    }
}

/// Proton prefix for a Steam game dir:
/// `<lib>/steamapps/common/<game>` -> `<lib>/steamapps/compatdata/945360/pfx`.
pub fn proton_prefix_from_game(game_dir: &Path) -> Option<PathBuf> {
    for anc in game_dir.ancestors() {
        if anc
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("steamapps"))
        {
            return Some(anc.join("compatdata").join(STEAM_APP_ID).join("pfx"));
        }
    }
    None
}

/// Wine prefix (the dir containing `drive_c`) for a game dir inside a bottle.
pub fn wine_prefix_from_game(game_dir: &Path) -> Option<PathBuf> {
    for anc in game_dir.ancestors() {
        if anc.file_name().and_then(|n| n.to_str()) == Some("drive_c") {
            return anc.parent().map(Path::to_path_buf);
        }
    }
    None
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn default_wine_prefix() -> Option<PathBuf> {
    std::env::var_os("WINEPREFIX")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|home| home.join(".wine")))
}

fn executable(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    metadata.is_file()
}

/// First existing binary across PATH plus common GUI-app-safe system locations.
fn find_binary(names: &[&str]) -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path).filter(|dir| dir.is_absolute()) {
            for name in names {
                let candidate = dir.join(name);
                if executable(&candidate) {
                    return Some(candidate);
                }
            }
        }
    }
    for dir in ["/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"] {
        for name in names {
            let candidate = Path::new(dir).join(name);
            if executable(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn source_store(game_dir: &Path, context: &RuntimeContext) -> Store {
    let store = crate::game::store_for_path(game_dir, Store::Manual);
    if store == Store::Manual && context.host == HostPlatform::Macos {
        if let Some(prefix) = &context.prefix {
            if let Some(managed) = metalsharp::managed_store(prefix) {
                return managed;
            }
            if (context.runtime.is_metalsharp() || context.runtime == Runtime::Wine)
                && crate::game::metalsharp::registered(prefix, Store::Epic, game_dir)
            {
                return Store::Epic;
            }
        }
    }
    store
}

pub fn runtime_options(game_dir: &Path, store: Store, current: Runtime) -> Vec<Runtime> {
    if current_host() != HostPlatform::Macos
        || !(current == Runtime::Wine || current.is_metalsharp())
    {
        return Vec::new();
    }
    metalsharp::options(game_dir, store, current)
}

const CROSSOVER_WINE_RELATIVE_PATH: &str = "Contents/SharedSupport/CrossOver/bin/wine";

fn crossover_wine_from_root(root: &Path) -> Option<PathBuf> {
    [
        root.join("bin/wine"),
        root.join(CROSSOVER_WINE_RELATIVE_PATH),
    ]
    .into_iter()
    .find(|candidate| candidate.is_file())
}

fn find_crossover_wine_in_applications(applications: &Path) -> Option<PathBuf> {
    let mut apps = fs::read_dir(applications)
        .ok()?
        .flatten()
        .take(256)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("CrossOver") && name.ends_with(".app"))
        })
        .collect::<Vec<_>>();
    apps.sort();
    apps.into_iter()
        .find_map(|application| crossover_wine_from_root(&application))
}

fn find_crossover_wine_on_path() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join("wine"))
        .find(|candidate| {
            candidate.is_file()
                && candidate
                    .parent()
                    .and_then(Path::parent)
                    .is_some_and(|root| root.join("etc/CrossOver.conf").is_file())
        })
}

fn find_crossover_wine() -> Option<PathBuf> {
    if let Some(root) = std::env::var_os("CX_ROOT") {
        let root = PathBuf::from(root);
        return root
            .is_absolute()
            .then(|| crossover_wine_from_root(&root))?;
    }

    let mut applications = vec![PathBuf::from("/Applications")];
    let mut direct = vec![PathBuf::from("/Applications/CrossOver.app")];
    if let Some(home) = home_dir() {
        direct.push(home.join("CrossOver.app"));
        direct.push(home.join("Applications/CrossOver.app"));
        applications.push(home.join("Applications"));
    }
    direct
        .into_iter()
        .find_map(|application| crossover_wine_from_root(&application))
        .or_else(|| {
            applications
                .into_iter()
                .find_map(|root| find_crossover_wine_in_applications(&root))
        })
        .or_else(find_crossover_wine_on_path)
}

fn find_whisky_wine() -> Option<PathBuf> {
    let home = home_dir()?;
    [
        home.join("Library/Containers/com.isaacmarovitz.Whisky/Data/Library/Application Support/com.isaacmarovitz.Whisky/Libraries/Wine/bin/wine64"),
        home.join("Library/Application Support/com.isaacmarovitz.Whisky/Libraries/Wine/bin/wine64"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

fn bottle_name(prefix: Option<&Path>) -> Option<OsString> {
    prefix?.file_name().map(OsString::from)
}

fn find_launcher(runtime: Runtime, prefix: Option<&Path>) -> (Option<PathBuf>, Vec<OsString>) {
    match runtime {
        Runtime::Native | Runtime::Proton | Runtime::Bottles => (None, Vec::new()),
        Runtime::Wine => (find_binary(&["wine", "wine64"]), Vec::new()),
        Runtime::Metalsharp | Runtime::MetalsharpFex | Runtime::MetalsharpRosetta => {
            (metalsharp::launcher(runtime), Vec::new())
        }
        Runtime::Crossover => {
            let mut args = Vec::new();
            if let Some(name) = bottle_name(prefix) {
                args.extend([OsString::from("--bottle"), name, OsString::from("--")]);
            }
            (find_crossover_wine(), args)
        }
        Runtime::Whisky => (find_whisky_wine(), vec!["start".into(), "/unix".into()]),
    }
}

fn runtime_fallback(runtime: Runtime) -> &'static str {
    match runtime {
        Runtime::Native => GAME_EXE,
        Runtime::Proton => "proton",
        Runtime::Wine
        | Runtime::Crossover
        | Runtime::Metalsharp
        | Runtime::MetalsharpFex
        | Runtime::MetalsharpRosetta => "wine",
        Runtime::Whisky => "wine64",
        Runtime::Bottles => "bottles-cli",
    }
}

pub fn crossover_bottle_environment(ctx: &RuntimeContext) -> io::Result<Vec<(OsString, OsString)>> {
    let invalid = || {
        io::Error::new(
        io::ErrorKind::InvalidInput,
        "Select a game inside one CrossOver bottle. Its bottle directory cannot contain a colon.",
    )
    };
    let prefix = ctx.prefix.as_deref().ok_or_else(invalid)?;
    let name = prefix.file_name().ok_or_else(invalid)?;
    let root = prefix
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .ok_or_else(invalid)?;
    if root.as_os_str().as_encoded_bytes().contains(&b':') && !cfg!(windows) {
        return Err(invalid());
    }
    if ctx
        .launcher_args
        .windows(2)
        .any(|pair| pair[0] == "--bottle" && pair[1] != name)
    {
        return Err(invalid());
    }
    Ok(vec![
        ("CX_BOTTLE".into(), name.to_owned()),
        ("CX_BOTTLE_PATH".into(), root.as_os_str().to_owned()),
    ])
}

fn is_winhttp(name: &str) -> bool {
    let module = name.trim_start_matches('*');
    module.eq_ignore_ascii_case("winhttp") || module.eq_ignore_ascii_case("winhttp.dll")
}

fn native_winhttp(inherited: Option<OsString>) -> OsString {
    let Some(existing) = inherited else {
        return "winhttp=n,b".into();
    };
    let bytes = existing.as_encoded_bytes();
    let mut merged = Vec::with_capacity(bytes.len() + 12);
    for group in bytes
        .split(|b| *b == b';')
        .filter(|group| !group.is_empty())
    {
        let Some(equal) = group.iter().position(|b| *b == b'=') else {
            merged.extend_from_slice(group);
            merged.push(b';');
            continue;
        };
        let start = merged.len();
        for name in group[..equal]
            .split(|b| matches!(*b, b',' | b' ' | b'\t'))
            .filter(|name| !name.is_empty())
        {
            if std::str::from_utf8(name).is_ok_and(is_winhttp) {
                continue;
            }
            if merged.len() > start {
                merged.push(b',');
            }
            merged.extend_from_slice(name);
        }
        if merged.len() > start {
            merged.extend_from_slice(&group[equal..]);
            merged.push(b';');
        }
    }
    merged.extend_from_slice(b"winhttp=n,b");
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        OsString::from_vec(merged)
    }
    #[cfg(not(unix))]
    {
        match String::from_utf8(merged) {
            Ok(text) => text.into(),
            Err(_) => {
                let mut merged = existing;
                merged.push(";winhttp=n,b");
                merged
            }
        }
    }
}

fn wine_environment(
    ctx: &RuntimeContext,
    inherited_override: Option<OsString>,
) -> Vec<(OsString, OsString)> {
    let mut env = Vec::new();
    let wildcard = ctx.host == HostPlatform::Macos
        && inherited_override.as_ref().is_some_and(|value| {
            value
                .as_encoded_bytes()
                .split(|b| matches!(*b, b';' | b',' | b'=' | b' ' | b'\t'))
                .any(|name| {
                    name.eq_ignore_ascii_case(b"*winhttp")
                        || name.eq_ignore_ascii_case(b"*winhttp.dll")
                })
        });
    let mut overrides = native_winhttp(inherited_override);
    if wildcard {
        overrides.push(";*winhttp=n,b");
    }
    env.push(("WINEDLLOVERRIDES".into(), overrides));
    if let Some(prefix) = &ctx.prefix {
        if matches!(ctx.runtime, Runtime::Wine | Runtime::Whisky) {
            env.push(("WINEPREFIX".into(), prefix.as_os_str().to_owned()));
        }
    }
    if ctx.runtime.is_metalsharp() {
        env.extend(metalsharp::environment(ctx, false));
    }
    env
}

/// Build a concrete launch invocation for an arbitrary Windows executable in a
/// game directory. Epic's authentication helper uses this same runtime path.
pub fn build_program_spec(program: &Path, cwd: &Path, ctx: &RuntimeContext) -> LaunchSpec {
    match ctx.runtime {
        Runtime::Native => LaunchSpec {
            program: program.to_path_buf(),
            args: Vec::new(),
            cwd: cwd.to_path_buf(),
            env: Vec::new(),
            error: None,
        },
        Runtime::Proton
        | Runtime::Wine
        | Runtime::Crossover
        | Runtime::Whisky
        | Runtime::Bottles
        | Runtime::Metalsharp
        | Runtime::MetalsharpFex
        | Runtime::MetalsharpRosetta => {
            let mut env = wine_environment(ctx, std::env::var_os("WINEDLLOVERRIDES"));
            let mut args = ctx.launcher_args.clone();
            if ctx.runtime == Runtime::Bottles
                && args
                    .get(1)
                    .is_some_and(|arg| arg == "--command=bottles-cli")
            {
                let mut directory = OsString::from("--cwd=");
                directory.push(cwd);
                args.insert(1, directory);
                if let Some((_, value)) = env.iter().find(|(key, _)| key == "WINEDLLOVERRIDES") {
                    let mut option = OsString::from("--env=WINEDLLOVERRIDES=");
                    option.push(value);
                    args.insert(1, option);
                }
            }
            args.push(program.as_os_str().to_owned());
            let error = if ctx.runtime == Runtime::Proton {
                match (&ctx.steam, ctx.prefix.as_deref().and_then(Path::parent), &ctx.launcher) {
                    (Some(steam), Some(data), Some(_)) => steam.environment(data, cwd, &mut env).err(),
                    _ => Some("No registered Proton tool and prefix could be resolved for this Among Us installation.".into()),
                }
            } else if ctx.runtime == Runtime::Bottles && ctx.launcher_args.is_empty() {
                Some("Select an initialized Bottles folder with a named bottle.".into())
            } else if ctx.runtime.is_metalsharp() {
                validate_metalsharp(ctx).err()
            } else if ctx.launcher.is_none() {
                Some(match ctx.runtime {
                    Runtime::Crossover => "Could not find CrossOver's command-line Wine launcher. Install CrossOver in the system or user Applications folder, then retry.".to_string(),
                    Runtime::Whisky => "Could not find Whisky's Wine launcher. Install the Whisky runtime, then retry.".to_string(),
                    Runtime::Bottles => "Could not find the Bottles launcher for the selected installation.".to_string(),
                    _ => "Could not find Wine. Install Wine, then retry.".to_string(),
                })
            } else if ctx.runtime == Runtime::Crossover {
                match crossover_bottle_environment(ctx) {
                    Ok(bottle) => {
                        env.extend(bottle);
                        None
                    }
                    Err(error) => Some(error.to_string()),
                }
            } else if ctx
                .prefix
                .as_deref()
                .is_none_or(|prefix| prefix.as_os_str().is_empty())
                || (matches!(ctx.runtime, Runtime::Bottles | Runtime::Whisky)
                    && bottle_name(ctx.prefix.as_deref()).is_none())
            {
                Some("No prefix was found for the selected runtime. Select the game inside its bottle.".to_string())
            } else {
                None
            };
            LaunchSpec {
                program: ctx
                    .launcher
                    .clone()
                    .unwrap_or_else(|| PathBuf::from(runtime_fallback(ctx.runtime))),
                args,
                cwd: cwd.to_path_buf(),
                env,
                error,
            }
        }
    }
}

pub fn validate_metalsharp(ctx: &RuntimeContext) -> Result<(), String> {
    if ctx.host != HostPlatform::Macos || !ctx.runtime.is_metalsharp() {
        return Err("MetalSharp Wine requires macOS on Apple silicon.".into());
    }
    if ctx.launcher.is_none() {
        return Err(match ctx.runtime {
            Runtime::MetalsharpFex => "Could not find MetalSharp-Wine.app. Install the FEX build in Applications or choose a different runtime in Game sources.",
            Runtime::MetalsharpRosetta => "Could not find MetalSharp-Wine-x86_64.app. Install the Rosetta build in Applications or choose a different runtime in Game sources.",
            _ => "Could not find MetalSharp’s active Wine runtime. Finish setup in MetalSharp and start your store there first.",
        }.into());
    }
    if !ctx.prefix.as_deref().is_some_and(metalsharp::initialized) {
        return Err("No initialized MetalSharp Wine prefix was found for this game. Start the game in its store first, then select the original game inside that prefix or its registered library.".into());
    }
    Ok(())
}

pub fn metalsharp_steam_spec(steam: &Path, ctx: &RuntimeContext) -> Result<LaunchSpec, String> {
    validate_metalsharp(ctx)?;
    Ok(LaunchSpec {
        program: ctx
            .launcher
            .clone()
            .ok_or("Missing MetalSharp Wine launcher")?,
        args: vec![steam.as_os_str().to_owned(), "-silent".into()],
        cwd: steam.parent().ok_or("Missing Steam folder")?.to_path_buf(),
        env: metalsharp::environment(ctx, true),
        error: None,
    })
}

/// Build the concrete launch invocation for Among Us.
pub fn build_launch_spec(game_dir: &Path, ctx: &RuntimeContext) -> LaunchSpec {
    build_program_spec(&game_dir.join(GAME_EXE), game_dir, ctx)
}

const OVERRIDE_LINE: &str = "\"winhttp\"=\"native,builtin\"";
const OVERRIDE_SECTION: &str = r"[Software\\Wine\\DllOverrides]";
static REGISTRY_TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn line_text(line: &str) -> &str {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line)
}
fn is_override_section_header(line: &str) -> bool {
    let line = line_text(line);
    line.strip_prefix(OVERRIDE_SECTION)
        .map(|rest| rest.is_empty() || rest.chars().next().is_some_and(char::is_whitespace))
        .unwrap_or(false)
}

fn override_section_range(registry: &str) -> Option<(usize, usize)> {
    let mut offset = 0;
    let mut body_start = None;
    for line in registry.split_inclusive('\n') {
        if let Some(start) = body_start {
            if line_text(line).starts_with('[') {
                return Some((start, offset));
            }
        } else if is_override_section_header(line) {
            body_start = Some(offset + line.len());
        }
        offset += line.len();
    }
    body_start.map(|start| (start, registry.len()))
}

fn is_winhttp_value(line: &str) -> bool {
    line.trim_start()
        .split_once('=')
        .map(|(name, _)| name.eq_ignore_ascii_case("\"winhttp\""))
        .unwrap_or(false)
}

fn winhttp_line_range(registry: &str) -> Option<(usize, usize)> {
    let (body_start, body_end) = override_section_range(registry)?;
    let mut offset = body_start;
    for line in registry[body_start..body_end].split_inclusive('\n') {
        let content = line_text(line);
        if is_winhttp_value(content) {
            return Some((offset, offset + content.len()));
        }
        offset += line.len();
    }
    None
}

fn registry_has_winhttp_override(registry: &str) -> bool {
    winhttp_line_range(registry)
        .map(|(start, end)| registry[start..end].trim() == OVERRIDE_LINE)
        .unwrap_or(false)
}

/// Ensure only Wine's DLL override section sets `winhttp` native-first. Values
/// with the same name in unrelated registry sections are left untouched.
pub fn merge_winhttp_override(existing: &str) -> Option<String> {
    if registry_has_winhttp_override(existing) {
        return None;
    }
    if let Some((start, end)) = winhttp_line_range(existing) {
        let indent_len = existing[start..end].len() - existing[start..end].trim_start().len();
        let mut out = String::with_capacity(existing.len() + OVERRIDE_LINE.len());
        out.push_str(&existing[..start + indent_len]);
        out.push_str(OVERRIDE_LINE);
        out.push_str(&existing[end..]);
        return Some(out);
    }

    let newline = if existing.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    if let Some((body_start, _)) = override_section_range(existing) {
        let mut out = String::with_capacity(existing.len() + OVERRIDE_LINE.len() + newline.len());
        out.push_str(&existing[..body_start]);
        if body_start > 0 && !existing[..body_start].ends_with('\n') {
            out.push_str(newline);
        }
        out.push_str(OVERRIDE_LINE);
        out.push_str(newline);
        out.push_str(&existing[body_start..]);
        return Some(out);
    }

    let mut out = String::new();
    if existing.trim().is_empty() {
        out.push_str("WINE REGISTRY Version 2");
        out.push_str(newline);
    } else {
        out.push_str(existing);
        if !out.ends_with('\n') {
            out.push_str(newline);
        }
    }
    out.push_str(newline);
    out.push_str(OVERRIDE_SECTION);
    out.push_str(newline);
    out.push_str(OVERRIDE_LINE);
    out.push_str(newline);
    Some(out)
}

pub fn has_winhttp_override(prefix: &Path) -> bool {
    fs::read_to_string(prefix.join("user.reg"))
        .map(|registry| registry_has_winhttp_override(&registry))
        .unwrap_or(false)
}

fn atomic_replace_with<F>(path: &Path, contents: &[u8], replace: F) -> io::Result<()>
where
    F: FnOnce(&Path, &Path) -> io::Result<()>,
{
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("registry path has no parent directory"))?;
    let base = path.file_name().unwrap_or_default().to_string_lossy();
    let mut temporary = None;
    for _ in 0..32 {
        let sequence = REGISTRY_TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(
            ".{base}.perfect-sync-{}-{sequence}.tmp",
            std::process::id()
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                temporary = Some((candidate, file));
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    let (temporary_path, mut temporary_file) = temporary.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not reserve registry temp file",
        )
    })?;

    let result = (|| {
        if let Ok(metadata) = fs::metadata(path) {
            temporary_file.set_permissions(metadata.permissions())?;
        }
        temporary_file.write_all(contents)?;
        temporary_file.sync_all()?;
        drop(temporary_file);
        replace(&temporary_path, path)?;
        #[cfg(unix)]
        let _ = fs::File::open(parent).and_then(|directory| directory.sync_all());
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary_path);
    }
    result
}

#[cfg(windows)]
fn replace_existing_file(replacement: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    #[link(name = "Kernel32")]
    extern "system" {
        fn ReplaceFileW(
            replaced_file_name: *const u16,
            replacement_file_name: *const u16,
            backup_file_name: *const u16,
            replace_flags: u32,
            exclude: *mut std::ffi::c_void,
            reserved: *mut std::ffi::c_void,
        ) -> i32;
    }

    fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        if wide.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "registry path contains a NUL character",
            ));
        }
        wide.push(0);
        Ok(wide)
    }

    let parent = destination
        .parent()
        .ok_or_else(|| io::Error::other("registry path has no parent directory"))?;
    let base = destination
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    let sequence = REGISTRY_TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let backup = parent.join(format!(
        ".{base}.perfect-sync-{}-{sequence}.backup",
        std::process::id()
    ));

    let destination_wide = wide_path(destination)?;
    let replacement_wide = wide_path(replacement)?;
    let backup_wide = wide_path(&backup)?;
    let replaced = unsafe {
        ReplaceFileW(
            destination_wide.as_ptr(),
            replacement_wide.as_ptr(),
            backup_wide.as_ptr(),
            0,
            ptr::null_mut(),
            ptr::null_mut(),
        )
    };
    if replaced != 0 {
        let _ = fs::remove_file(backup);
        return Ok(());
    }

    let error = io::Error::last_os_error();
    // ERROR_UNABLE_TO_MOVE_REPLACEMENT_2 leaves the old destination at the
    // requested backup path. Restore it without ever deleting the destination.
    if error.raw_os_error() == Some(1177) {
        let _ = fs::rename(&backup, destination);
    }
    Err(error)
}

#[cfg(not(windows))]
fn replace_existing_file(replacement: &Path, destination: &Path) -> io::Result<()> {
    fs::rename(replacement, destination)
}

fn atomic_replace(path: &Path, contents: &[u8]) -> io::Result<()> {
    atomic_replace_with(path, contents, replace_existing_file)
}

/// Write and verify the winhttp override in a prefix's `user.reg`.
/// A missing prefix is an actionable error: Proton creates it on the game's
/// first vanilla launch, and silently skipping here would produce a broken modded launch.
pub fn register_winhttp_override(prefix: &Path) -> io::Result<()> {
    if !prefix.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("Wine/Proton prefix does not exist: {}", prefix.display()),
        ));
    }
    let reg = prefix.join("user.reg");
    let existing = fs::read_to_string(&reg).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("could not read Wine registry {}: {error}", reg.display()),
        )
    })?;
    if let Some(updated) = merge_winhttp_override(&existing) {
        atomic_replace(&reg, updated.as_bytes())?;
    }
    let verified = fs::read_to_string(&reg)?;
    if !registry_has_winhttp_override(&verified) {
        return Err(io::Error::other(
            "winhttp override did not persist in user.reg",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(runtime: Runtime, launcher: &str) -> RuntimeContext {
        RuntimeContext {
            host: HostPlatform::Linux,
            runtime,
            prefix: None,
            launcher: Some(PathBuf::from(launcher)),
            launcher_args: Vec::new(),
            steam: None,
        }
    }

    #[test]
    fn proton_prefix_derives_compatdata() {
        let game = Path::new("/home/u/.steam/steam/steamapps/common/Among Us");
        assert_eq!(
            proton_prefix_from_game(game),
            Some(PathBuf::from(
                "/home/u/.steam/steam/steamapps/compatdata/945360/pfx"
            ))
        );
    }

    #[test]
    fn wine_prefix_is_drive_c_parent() {
        let game = Path::new("/home/u/.wine/drive_c/Program Files/Among Us");
        assert_eq!(
            wine_prefix_from_game(game),
            Some(PathBuf::from("/home/u/.wine"))
        );
        assert_eq!(wine_prefix_from_game(Path::new("/no/prefix/here")), None);
    }

    #[test]
    fn bottle_detection_precedes_steamapps() {
        let mac = Path::new(
            "/Users/u/Library/Application Support/CrossOver/Bottles/AU/drive_c/Program Files (x86)/Steam/steamapps/common/Among Us",
        );
        assert_eq!(
            classify_runtime(mac, HostPlatform::Macos, None).0,
            Runtime::Crossover
        );
        let linux =
            Path::new("/home/u/.wine/drive_c/Program Files (x86)/Steam/steamapps/common/Among Us");
        assert_eq!(
            classify_runtime(linux, HostPlatform::Linux, None).0,
            Runtime::Wine
        );
    }

    #[test]
    fn proton_is_linux_only() {
        let game = Path::new("/games/steamapps/common/Among Us");
        assert_eq!(
            classify_runtime(game, HostPlatform::Linux, None).0,
            Runtime::Proton
        );
        assert_eq!(
            classify_runtime(game, HostPlatform::Macos, None).0,
            Runtime::Wine
        );
    }

    #[test]
    fn unavailable_linux_prefix_does_not_select_another_runtime() {
        let game = Path::new("/offline/steamapps/common/Among Us");
        assert_eq!(
            classify_runtime(game, HostPlatform::Linux, Some(Runtime::Bottles)),
            (Runtime::Bottles, None)
        );
        assert_eq!(
            classify_runtime(
                Path::new("/offline/Among Us"),
                HostPlatform::Linux,
                Some(Runtime::Proton)
            ),
            (Runtime::Proton, None)
        );
    }

    #[test]
    fn persisted_bottle_runtime_handles_custom_locations() {
        let game = Path::new("/custom/AU/drive_c/Games/Among Us");
        assert_eq!(
            classify_runtime(game, HostPlatform::Macos, Some(Runtime::Whisky)).0,
            Runtime::Whisky
        );
    }

    #[test]
    fn native_spec_runs_exe_directly() {
        let game = Path::new("/g/Among Us");
        let mut ctx = context(Runtime::Native, "unused");
        ctx.host = HostPlatform::Windows;
        ctx.launcher = None;
        let spec = build_launch_spec(game, &ctx);
        assert!(spec.program.ends_with("Among Us.exe"));
        assert!(spec.args.is_empty());
        assert!(spec.env.is_empty());
    }

    #[test]
    fn proton_does_not_treat_a_missing_library_as_a_steam_client() {
        let temp = tempfile::tempdir().unwrap();
        let mut ctx = context(Runtime::Proton, "/tools/proton");
        ctx.prefix = Some(temp.path().join("missing/steamapps/compatdata/945360/pfx"));
        let spec = build_launch_spec(&temp.path().join("managed/current"), &ctx);
        assert!(spec.error.is_some());
        assert!(!spec
            .env
            .iter()
            .any(|(key, _)| key == "STEAM_COMPAT_CLIENT_INSTALL_PATH"));
    }

    #[test]
    fn missing_proton_tool_fails_closed_without_an_app_id_launch() {
        let game = Path::new("/managed/workspace/current");
        let mut ctx = context(Runtime::Proton, "proton");
        ctx.prefix = Some(PathBuf::from("/g/steamapps/compatdata/945360/pfx"));
        ctx.launcher = None;
        ctx.launcher_args = vec!["run".into()];
        let spec = build_launch_spec(game, &ctx);
        assert!(spec.error.is_some());
        assert!(!spec
            .args
            .iter()
            .any(|arg| arg == "-applaunch" || arg == STEAM_APP_ID));
        assert_eq!(
            crate::process::launch(&spec).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn wine_spec_sets_overrides_and_prefix() {
        let game = Path::new("/b/drive_c/Among Us");
        let mut ctx = context(Runtime::Wine, "/usr/bin/wine");
        ctx.prefix = Some(PathBuf::from("/b"));
        let spec = build_launch_spec(game, &ctx);
        assert_eq!(spec.program, PathBuf::from("/usr/bin/wine"));
        assert!(Path::new(&spec.args[0]).ends_with("Among Us.exe"));
        let env = wine_environment(&ctx, None);
        assert!(env
            .iter()
            .any(|(k, v)| k == "WINEDLLOVERRIDES" && v == "winhttp=n,b"));
        assert!(env.iter().any(|(k, v)| k == "WINEPREFIX" && v == "/b"));
    }

    #[test]
    fn inherited_dll_overrides_and_bottle_environment_are_preserved() {
        let mut ctx = context(
            Runtime::Crossover,
            "/Applications/CrossOver.app/Contents/SharedSupport/CrossOver/bin/wine",
        );
        ctx.prefix = Some(PathBuf::from("/CrossOver/Bottles/Existing Bottle"));
        let env = wine_environment(&ctx, Some(OsString::from("custom=n")));
        assert!(env
            .iter()
            .any(|(key, value)| { key == "WINEDLLOVERRIDES" && value == "custom=n;winhttp=n,b" }));
        let bottle = crossover_bottle_environment(&ctx).unwrap();
        assert!(bottle
            .iter()
            .any(|(key, value)| key == "CX_BOTTLE" && value == "Existing Bottle"));
        assert!(bottle
            .iter()
            .any(|(key, value)| key == "CX_BOTTLE_PATH" && value == "/CrossOver/Bottles"));
    }

    #[test]
    fn same_name_crossover_bottles_bind_different_roots() {
        let mut ctx = context(Runtime::Crossover, "/CrossOver/bin/wine");
        ctx.launcher_args = vec!["--bottle".into(), "AU".into(), "--".into()];
        for root in ["/Users/u/Bottles", "/Volumes/External Disk/Bottles"] {
            ctx.prefix = Some(Path::new(root).join("AU"));
            let spec = build_launch_spec(Path::new("/managed"), &ctx);
            assert_eq!(spec.error, None);
            assert!(spec
                .env
                .iter()
                .any(|(key, value)| key == "CX_BOTTLE_PATH" && value == root));
        }
        ctx.prefix = Some(PathBuf::from("/Other/Bottles/Wrong"));
        assert!(build_launch_spec(Path::new("/managed"), &ctx)
            .error
            .is_some());
    }

    #[test]
    fn linux_winhttp_overrides_conflicts_without_replacing_other_modules() {
        let inherited = "dxgi,WINHTTP.dll,abc=b;*winhttp=;version=n;winhttp=b,n";
        let merged = native_winhttp(Some(inherited.into()));
        assert_eq!(merged, "dxgi,abc=b;version=n;winhttp=n,b");
        assert_eq!(native_winhttp(Some(merged.clone())), merged);
        assert_eq!(native_winhttp(None), "winhttp=n,b");
    }

    #[test]
    fn inherited_winhttp_does_not_disable_the_managed_loader() {
        for runtime in [
            Runtime::Wine,
            Runtime::Whisky,
            Runtime::Proton,
            Runtime::Crossover,
            Runtime::Bottles,
        ] {
            let ctx = context(runtime, "wine");
            let inherited = OsString::from("custom,WINHTTP.dll=b;other=n");
            let env = wine_environment(&ctx, Some(inherited));
            assert!(env.iter().any(|(key, value)| {
                key == "WINEDLLOVERRIDES" && value == "custom=b;other=n;winhttp=n,b"
            }));
        }
    }

    #[test]
    fn inherited_wildcard_does_not_prefer_builtin_winhttp() {
        let mut ctx = context(Runtime::Wine, "wine");
        let env = wine_environment(&ctx, Some("custom,*WinHTTP.dll=b".into()));
        assert!(env
            .iter()
            .any(|(key, value)| { key == "WINEDLLOVERRIDES" && value == "custom=b;winhttp=n,b" }));
        ctx.host = HostPlatform::Macos;
        let env = wine_environment(&ctx, Some("custom,*WinHTTP.dll=b;winhttp=d".into()));
        assert!(env.iter().any(|(key, value)| {
            key == "WINEDLLOVERRIDES" && value == "custom=b;winhttp=n,b;*winhttp=n,b"
        }));
    }

    #[cfg(unix)]
    #[test]
    fn inherited_overrides_keep_non_utf8_bytes() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};
        let ctx = context(Runtime::Wine, "wine");
        let inherited = OsString::from_vec(b"custom-\xff=n".to_vec());
        let env = wine_environment(&ctx, Some(inherited));
        assert!(env.iter().any(|(key, value)| {
            key == "WINEDLLOVERRIDES" && value.as_bytes() == b"custom-\xff=n;winhttp=n,b"
        }));
    }

    #[test]
    fn crossover_game_and_helper_specs_use_direct_wine_argv() {
        let game = Path::new("/managed/workspace/current");
        let mut ctx = context(
            Runtime::Crossover,
            "/Applications/CrossOver.app/Contents/SharedSupport/CrossOver/bin/wine",
        );
        ctx.prefix = Some(PathBuf::from("/CrossOver/Bottles/AU"));
        ctx.launcher_args = vec!["--bottle".into(), "AU".into(), "--".into()];
        ctx.host = HostPlatform::Macos;

        let managed_executable = game.join(GAME_EXE);
        let game_spec = build_launch_spec(game, &ctx);
        assert_eq!(
            game_spec.program,
            PathBuf::from("/Applications/CrossOver.app/Contents/SharedSupport/CrossOver/bin/wine")
        );
        assert_eq!(
            game_spec.args,
            vec![
                OsString::from("--bottle"),
                OsString::from("AU"),
                OsString::from("--"),
                managed_executable.as_os_str().to_owned(),
            ]
        );
        for removed_argument in [
            "--no-update",
            "--wait-children",
            "--env",
            "--dll",
            "CX_GRAPHICS_BACKEND",
            "WINED3DMETAL",
            "WINEDLLPATH_PREPEND",
            "d3d11,dxgi=b",
            "-force-d3d11",
            "-force-d3d11-bitblt-model",
        ] {
            assert!(!game_spec
                .args
                .iter()
                .any(|argument| argument.to_string_lossy().contains(removed_argument)));
        }
        assert_eq!(game_spec.cwd, game);
        assert!(game_spec
            .env
            .iter()
            .any(|(key, value)| key == "CX_BOTTLE" && value == "AU"));
        assert!(!game_spec.env.iter().any(|(key, _)| key == "WINEPREFIX"));
        for variable in ["CX_GRAPHICS_BACKEND", "WINED3DMETAL", "WINEDLLPATH_PREPEND"] {
            assert!(!game_spec.env.iter().any(|(key, _)| key == variable));
        }

        assert_eq!(
            wine_environment(&ctx, None),
            vec![(
                OsString::from("WINEDLLOVERRIDES"),
                OsString::from("winhttp=n,b")
            ),]
        );

        let helper = game.join("helper.exe");
        let helper_spec = build_program_spec(&helper, game, &ctx);
        assert_eq!(
            helper_spec.args,
            vec![
                OsString::from("--bottle"),
                OsString::from("AU"),
                OsString::from("--"),
                helper.as_os_str().to_owned(),
            ]
        );
        assert_eq!(helper_spec.program, game_spec.program);
        assert_eq!(helper_spec.cwd, game_spec.cwd);
        assert_eq!(helper_spec.env, game_spec.env);
    }

    #[test]
    fn crossover_wine_is_found_in_current_and_versioned_app_bundles() {
        let temp = tempfile::tempdir().unwrap();
        let current = temp
            .path()
            .join("CrossOver.app")
            .join(CROSSOVER_WINE_RELATIVE_PATH);
        fs::create_dir_all(current.parent().unwrap()).unwrap();
        fs::write(&current, b"wine").unwrap();
        assert_eq!(
            find_crossover_wine_in_applications(temp.path()),
            Some(current.clone())
        );

        fs::remove_dir_all(temp.path().join("CrossOver.app")).unwrap();
        let versioned = temp
            .path()
            .join("CrossOver-Preview.app")
            .join(CROSSOVER_WINE_RELATIVE_PATH);
        fs::create_dir_all(versioned.parent().unwrap()).unwrap();
        fs::write(&versioned, b"wine").unwrap();
        assert_eq!(
            find_crossover_wine_in_applications(temp.path()),
            Some(versioned)
        );
    }

    #[test]
    fn missing_crossover_wine_fails_before_spawning_a_bare_command() {
        let game = Path::new("/managed/workspace/current");
        let mut ctx = context(Runtime::Crossover, "wine");
        ctx.launcher = None;
        ctx.prefix = Some(PathBuf::from("/CrossOver/Bottles/AU"));
        ctx.launcher_args = vec!["--bottle".into(), "AU".into(), "--".into()];
        let spec = build_launch_spec(game, &ctx);
        assert!(spec
            .error
            .as_deref()
            .is_some_and(|message| { message.contains("CrossOver's command-line Wine launcher") }));
        assert_eq!(
            crate::process::launch(&spec).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn whisky_spec_uses_start_unix_in_the_selected_prefix() {
        let game = Path::new("/Whisky/Bottles/AU/drive_c/Games/Among Us");
        let mut ctx = context(Runtime::Whisky, "/Whisky/Libraries/Wine/bin/wine64");
        ctx.prefix = Some(PathBuf::from("/Whisky/Bottles/AU"));
        ctx.launcher_args = vec!["start".into(), "/unix".into()];
        let spec = build_launch_spec(game, &ctx);
        assert!(Path::new(&spec.args[2]).ends_with("Among Us.exe"));
        assert!(spec
            .env
            .iter()
            .any(|(key, value)| key == "WINEPREFIX" && value == "/Whisky/Bottles/AU"));
    }

    #[test]
    fn bottles_spec_selects_the_detected_bottle() {
        let game = Path::new("/storage/Managed Copy 雪");
        let exe = game.join("Among Us.exe");
        let mut ctx = context(Runtime::Bottles, "/usr/bin/bottles-cli");
        ctx.prefix = Some(PathBuf::from("/bottles/bottles/AU"));
        ctx.launcher_args = vec!["run".into(), "-b".into(), "Crew 雪".into(), "-e".into()];
        let native = build_launch_spec(game, &ctx);
        assert_eq!(&native.args[..4], ["run", "-b", "Crew 雪", "-e"]);
        assert_eq!(native.args[4], exe);
        assert_eq!(native.cwd, game);
        assert!(!native.env.iter().any(|(key, _)| key == "WINEPREFIX"));

        ctx.launcher = Some("/usr/bin/flatpak".into());
        ctx.launcher_args.splice(
            ..0,
            [
                "run".into(),
                "--command=bottles-cli".into(),
                "com.usebottles.bottles".into(),
            ],
        );
        let sandbox = build_launch_spec(game, &ctx);
        assert_eq!(sandbox.program, Path::new("/usr/bin/flatpak"));
        assert_eq!(sandbox.cwd, game);
        assert_eq!(sandbox.args[0], "run");
        let mut overrides = OsString::from("--env=WINEDLLOVERRIDES=");
        let (_, value) = native
            .env
            .iter()
            .find(|(key, _)| key == "WINEDLLOVERRIDES")
            .unwrap();
        overrides.push(value);
        assert_eq!(sandbox.args[1], overrides);
        assert_eq!(sandbox.args[2], "--cwd=/storage/Managed Copy 雪");
        assert_eq!(
            &sandbox.args[3..5],
            ["--command=bottles-cli", "com.usebottles.bottles"]
        );
        assert_eq!(sandbox.args[5..], native.args);
    }

    #[test]
    fn override_added_to_empty_reg() {
        let out = merge_winhttp_override("").unwrap();
        assert!(out.contains(OVERRIDE_SECTION));
        assert!(out.contains(OVERRIDE_LINE));
        assert!(out.starts_with("WINE REGISTRY Version 2"));
    }

    #[test]
    fn override_inserted_into_existing_section() {
        let reg = "WINE REGISTRY Version 2\n\n[Software\\\\Wine\\\\DllOverrides] 1700000000\n\"other\"=\"builtin\"\n";
        let out = merge_winhttp_override(reg).unwrap();
        assert!(out.contains(OVERRIDE_LINE));
        assert!(out.contains("\"other\"=\"builtin\""));
    }

    #[test]
    fn override_idempotent_when_present() {
        let reg = "[Software\\\\Wine\\\\DllOverrides] 1\n\"winhttp\"=\"native,builtin\"\n";
        assert_eq!(merge_winhttp_override(reg), None);
    }

    #[test]
    fn override_replaces_stale_winhttp_value() {
        let reg = "[Software\\\\Wine\\\\DllOverrides] 1\n\"winhttp\"=\"builtin\"\n";
        let out = merge_winhttp_override(reg).unwrap();
        assert!(out.contains(OVERRIDE_LINE));
        assert!(!out.contains("\"winhttp\"=\"builtin\""));
    }

    #[test]
    fn unrelated_winhttp_values_are_never_detected_or_edited() {
        let reg = concat!(
            "WINE REGISTRY Version 2\n\n",
            "[Software\\\\Vendor\\\\Settings] 1\n",
            "\"winhttp\"=\"native,builtin\"\n",
            "[Software\\\\Wine\\\\DllOverrides] 2\n",
            "\"other\"=\"builtin\"\n",
            "[Software\\\\Other] 3\n",
            "\"winhttp\"=\"builtin\"\n",
        );
        assert!(!registry_has_winhttp_override(reg));
        let out = merge_winhttp_override(reg).unwrap();
        assert!(registry_has_winhttp_override(&out));
        assert!(out.contains("[Software\\\\Vendor\\\\Settings] 1\n\"winhttp\"=\"native,builtin\""));
        assert!(out.contains("[Software\\\\Other] 3\n\"winhttp\"=\"builtin\""));
    }

    #[test]
    fn atomic_replace_overwrites_existing_registry_on_this_platform() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = tmp.path().join("user.reg");
        let original = concat!(
            "WINE REGISTRY Version 2\n\n",
            "[Software\\\\Vendor\\\\Settings] 1\n",
            "\"preserve\"=\"these bytes\"\n",
            "[Software\\\\Wine\\\\DllOverrides] 2\n",
            "\"winhttp\"=\"builtin\"\n",
        );
        fs::write(&reg, original).unwrap();
        let replacement = merge_winhttp_override(original).unwrap();

        atomic_replace(&reg, replacement.as_bytes()).unwrap();

        assert_eq!(fs::read(&reg).unwrap(), replacement.as_bytes());
        assert!(replacement
            .contains("[Software\\\\Vendor\\\\Settings] 1\n\"preserve\"=\"these bytes\"\n"));
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    #[test]
    fn failed_atomic_replace_keeps_original_registry() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = tmp.path().join("user.reg");
        let original = concat!(
            "WINE REGISTRY Version 2\n\n",
            "[Software\\\\Vendor\\\\Settings] 1\n",
            "\"preserve\"=\"byte-identical on failure\"\n",
        )
        .as_bytes();
        fs::write(&reg, original).unwrap();
        let error = atomic_replace_with(&reg, b"replacement", |_, _| {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "injected failure",
            ))
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read(&reg).unwrap(), original);
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    #[test]
    fn override_requires_an_existing_prefix() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("missing");
        assert_eq!(
            register_winhttp_override(&missing).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn override_write_is_verified() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("user.reg"), "WINE REGISTRY Version 2\n").unwrap();
        register_winhttp_override(tmp.path()).unwrap();
        assert!(has_winhttp_override(tmp.path()));
    }

    #[test]
    fn current_host_classification_smoke() {
        let game = Path::new("/games/steamapps/common/Among Us");
        let runtime = classify_runtime(game, current_host(), None).0;
        if cfg!(target_os = "windows") {
            assert_eq!(runtime, Runtime::Native);
        } else if cfg!(target_os = "linux") {
            assert_eq!(runtime, Runtime::Proton);
        } else {
            assert_eq!(runtime, Runtime::Wine);
        }
    }
}
