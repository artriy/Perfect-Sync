use super::{HostPlatform, RuntimeContext, SteamEnvironment, STEAM_APP_ID};
use crate::game::{self, SteamClient, SteamRegistration, SteamRoot};
use crate::types::Runtime;
use regex::Regex;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

#[cfg(test)]
mod tests;

fn metadata(path: &Path) -> Result<Option<String>, String> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Could not open {}: {error}", path.display())),
    };
    const LIMIT: u64 = 16 * 1024 * 1024;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    if bytes.len() as u64 > LIMIT {
        return Err(format!("Steam metadata is too large: {}", path.display()));
    }
    Ok(Some(match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => String::from_utf8_lossy(error.as_bytes()).into_owned(),
    }))
}

fn vdf_fields(text: &str, mut field: impl FnMut(&[&str], &str, &str)) -> Result<(), String> {
    static TOKENS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"//[^\r\n]*|"((?:\\.|[^"\\])*)"|[{}"]|[^\s{}"]+"#).unwrap());
    let invalid = "Steam configuration is malformed. Check the Steam installation and try again.";
    let mut path = Vec::new();
    let mut key = None;
    for token in TOKENS.captures_iter(text.trim_start_matches('\u{feff}')) {
        match token.get(0).unwrap().as_str() {
            comment if comment.starts_with("//") => continue,
            "{" if path.len() < 64 => path.push(key.take().ok_or(invalid)?),
            "}" if key.is_none() => {
                path.pop().ok_or(invalid)?;
            }
            "{" | "}" | "\"" => return Err(invalid.into()),
            word => {
                let word = token.get(1).map_or(word, |value| value.as_str());
                if let Some(name) = key.take() {
                    field(&path, name, word);
                } else {
                    key = Some(word);
                }
            }
        }
    }
    if !path.is_empty() || key.is_some() {
        return Err(invalid.into());
    }
    Ok(())
}

fn selected_tool(root: &Path) -> Result<Option<String>, String> {
    let Some(config) = metadata(&root.join("config/config.vdf"))? else {
        return Ok(None);
    };
    let mut names: [Option<String>; 4] = [None, None, None, None];
    let mut ambiguous = [false; 4];
    vdf_fields(&config, |path, key, name| {
        let [.., mapping, app] = path else { return };
        if !key.eq_ignore_ascii_case("name") || name.is_empty() {
            return;
        }
        let priority = if mapping.eq_ignore_ascii_case("CompatToolMapping") {
            0
        } else if mapping.eq_ignore_ascii_case("ToolMapping") {
            1
        } else {
            return;
        };
        let slot = match *app {
            STEAM_APP_ID => priority,
            "0" => priority + 2,
            _ => return,
        };
        if names[slot]
            .as_deref()
            .is_some_and(|previous| previous != name)
        {
            ambiguous[slot] = true;
        }
        names[slot] = Some(name.to_owned());
    })?;
    let Some(slot) = names.iter().position(Option::is_some) else {
        return Ok(None);
    };
    if ambiguous[slot] {
        return Err("Steam has conflicting compatibility settings. Select a single Proton version for Among Us in Steam.".into());
    }
    let selected = names[slot].take();
    if selected
        .as_ref()
        .is_some_and(|name| name.contains('\u{fffd}'))
    {
        return Err("Steam's selected Proton tool name is unreadable. Select the Proton version for Among Us again.".into());
    }
    Ok(selected)
}

struct Tool {
    path: PathBuf,
    names: Vec<String>,
    explicit: bool,
}

fn steam_tool_names(directory: &str) -> Vec<String> {
    let mut names = vec![directory.to_owned()];
    if directory == "Proton - Experimental" {
        names.extend(["proton_experimental".into(), "proton-experimental".into()]);
    } else if directory == "Proton Hotfix" {
        names.push("proton_hotfix".into());
    } else if let Some(version) = directory.strip_prefix("Proton ") {
        if let Some(major) = version.strip_suffix(".0") {
            names.push(format!("proton_{major}"));
        }
        names.push(format!("proton_{}", version.replace('.', "")));
        names.push(format!("proton_{}", version.replace('.', "_")));
    }
    names
}

fn custom_tool_names(path: &Path) -> Option<Vec<String>> {
    let Some(vdf) = metadata(&path.join("compatibilitytool.vdf")).ok()? else {
        return Some(Vec::new());
    };
    let mut names = Vec::new();
    vdf_fields(&vdf, |parents, key, value| {
        if let [.., tools, name] = parents {
            if tools.eq_ignore_ascii_case("compat_tools")
                && key.eq_ignore_ascii_case("install_path")
                && value == "."
            {
                names.push((*name).to_owned());
            }
        }
    })
    .ok()?;
    (!names.is_empty()).then_some(names)
}

fn installed_tools(steam: &SteamRegistration<'_>) -> Result<Vec<Tool>, String> {
    let mut tools = Vec::new();
    for library in &steam.libraries {
        let apps = game::steamapps(library);
        let Ok(entries) = fs::read_dir(&apps) else {
            continue;
        };
        for entry in entries {
            let entry = entry.map_err(|error| error.to_string())?;
            let filename = entry.file_name();
            let Some(id) = filename
                .to_str()
                .and_then(|name| name.strip_prefix("appmanifest_"))
                .and_then(|name| name.strip_suffix(".acf"))
            else {
                continue;
            };
            if id == STEAM_APP_ID || id.parse::<u32>().is_err() {
                continue;
            }
            let Some(acf) = metadata(&entry.path())? else {
                continue;
            };
            if !acf.contains("Proton ") {
                continue;
            }
            let Some(directory) = game::parse_acf_installdir(&acf)
                .filter(|name| name.starts_with("Proton ") && !name.contains('\u{fffd}'))
            else {
                continue;
            };
            let path = apps.join("common").join(&directory);
            if path.join("toolmanifest.vdf").is_file() {
                tools.push(Tool {
                    path,
                    names: steam_tool_names(&directory),
                    explicit: false,
                });
            }
        }
    }
    let custom = steam.root.path.join("compatibilitytools.d");
    if custom.is_dir() {
        for entry in fs::read_dir(&custom).map_err(|error| error.to_string())? {
            let path = entry.map_err(|error| error.to_string())?.path();
            if !path.is_dir() {
                continue;
            }
            let Some(names) = custom_tool_names(&path) else {
                continue;
            };
            if !names.is_empty() {
                tools.push(Tool {
                    path,
                    names,
                    explicit: false,
                });
            }
        }
    }
    if let Some(explicit) = std::env::var_os("STEAM_COMPAT_TOOL_PATHS") {
        for path in std::env::split_paths(&explicit) {
            if !path.is_absolute() || !path.join("proton").is_file() {
                continue;
            }
            let path = path.canonicalize().map_err(|error| error.to_string())?;
            if let Some(tool) = tools
                .iter_mut()
                .find(|tool| game::same_path(&tool.path, &path))
            {
                tool.explicit = true;
                continue;
            }
            let Some(mut names) = custom_tool_names(&path) else {
                continue;
            };
            if names.is_empty() {
                if path.starts_with(&custom) {
                    continue;
                }
                if let Some(directory) = path.file_name().and_then(|name| name.to_str()) {
                    names = steam_tool_names(directory);
                }
            }
            tools.push(Tool {
                path,
                names,
                explicit: true,
            });
        }
    }
    Ok(tools)
}

struct Prefix {
    path: PathBuf,
    last_tool: Option<PathBuf>,
}

fn prefix_tool<'a>(config: &'a str, root: &Path) -> Option<&'a Path> {
    let mut fields = config.lines().skip(2);
    let lib_dir = fields.next().unwrap_or_default();
    let client = fields.next().unwrap_or_default();
    if client.contains('\u{fffd}') || lib_dir.contains('\u{fffd}') {
        return None;
    }
    let lib_dir = Path::new(lib_dir);
    let client = Path::new(client);
    if !client.is_absolute()
        || !game::same_path(client, root)
        || !lib_dir.is_absolute()
        || !(lib_dir.ends_with("files/lib") || lib_dir.ends_with("dist/lib"))
    {
        return None;
    }
    lib_dir.parent()?.parent()
}

fn prefixes(steam: &SteamRegistration<'_>) -> Result<Vec<Prefix>, String> {
    let mut prefixes = Vec::<Prefix>::new();
    for library in &steam.libraries {
        let data = game::steamapps(library)
            .join("compatdata")
            .join(STEAM_APP_ID);
        let path = data.join("pfx");
        if !path.join("user.reg").is_file()
            || !path.join("drive_c").is_dir()
            || prefixes
                .iter()
                .any(|prefix| game::same_path(&path, &prefix.path))
        {
            continue;
        }
        let Some(config) = metadata(&data.join("config_info"))? else {
            prefixes.push(Prefix {
                path,
                last_tool: None,
            });
            continue;
        };
        if let Some(tool) = prefix_tool(&config, &steam.root.path) {
            prefixes.push(Prefix {
                path,
                last_tool: Some(tool.to_path_buf()),
            });
        }
    }
    if prefixes.is_empty() {
        return Err("No initialized Among Us Proton prefix was found for this Steam client. Connect its library and run the original game once with Proton in Steam, then close it and retry Play.".into());
    }
    Ok(prefixes)
}

fn select_pair(steam: &SteamRegistration<'_>) -> Result<(PathBuf, PathBuf), String> {
    let selected = selected_tool(&steam.root.path)?;
    let prefixes = prefixes(steam)?;
    let mut tools = installed_tools(steam)?;
    if let Some(name) = &selected {
        tools.retain(|tool| tool.names.contains(name));
        if tools.is_empty() {
            return Err(format!("Steam's selected Proton tool '{name}' is unavailable. Connect its library or choose an installed Proton version for Among Us in Steam."));
        }
    }
    if tools.is_empty() {
        return Err(
            "No registered Proton tool was found. Install and select Proton for Among Us in Steam."
                .into(),
        );
    }
    let mut candidate = None;
    for prefix in &prefixes {
        for tool in &tools {
            if prefix
                .last_tool
                .as_ref()
                .is_some_and(|last| game::same_path(last, &tool.path))
            {
                if candidate.is_some() {
                    return Err("Multiple matching Proton tools or prefixes were found. Keep one initialized Among Us prefix for the selected Steam client.".into());
                }
                candidate = Some((tool.path.clone(), prefix.path.clone()));
            }
        }
    }
    if let Some(pair) = candidate {
        return Ok(pair);
    }
    if selected.is_none() {
        tools.retain(|tool| tool.explicit);
    }
    if let ([tool], [prefix]) = (tools.as_slice(), prefixes.as_slice()) {
        if prefix.last_tool.is_none() {
            return Ok((tool.path.clone(), prefix.path.clone()));
        }
    }
    Err("The Proton tool or prefix is ambiguous or no longer matches Steam. Select the intended Proton version for Among Us, run the original once to initialize it, then close it and retry Play.".into())
}

fn tool_dependency(directory: &Path, expected_command: &str) -> Result<Option<u32>, String> {
    let manifest = metadata(&directory.join("toolmanifest.vdf"))?.ok_or_else(|| {
        format!(
            "Steam tool manifest missing in {}. Verify the tool in Steam.",
            directory.display()
        )
    })?;
    let mut command = None;
    let mut dependency = None;
    let mut duplicate = false;
    vdf_fields(&manifest, |path, key, value| {
        if path.len() == 1 && path[0].eq_ignore_ascii_case("manifest") {
            if key.eq_ignore_ascii_case("commandline") {
                duplicate |= command.replace(value.to_owned()).is_some();
            }
            if key.eq_ignore_ascii_case("require_tool_appid") {
                duplicate |= dependency.replace(value.to_owned()).is_some();
            }
        }
    })?;
    if duplicate
        || !command.is_some_and(|cmd| {
            cmd.split_whitespace()
                .eq(expected_command.split_whitespace())
        })
    {
        return Err(format!(
            "Unsupported Steam tool command in {}. Select a standard Proton build in Steam.",
            directory.display()
        ));
    }
    dependency
        .map(|id| {
            id.parse()
                .map_err(|_| "Invalid Steam Linux Runtime dependency".to_string())
        })
        .transpose()
}

fn runtime_directory(steam: &SteamRegistration<'_>, id: u32) -> Result<PathBuf, String> {
    let mut runtime = None;
    for library in &steam.libraries {
        let apps = game::steamapps(library);
        let Some(acf) = metadata(&apps.join(format!("appmanifest_{id}.acf")))? else {
            continue;
        };
        let Some(name) = game::parse_acf_installdir(&acf)
            .filter(|name| name.starts_with("SteamLinuxRuntime") && !name.contains('\u{fffd}'))
        else {
            continue;
        };
        let directory = apps.join("common").join(name);
        if runtime.replace(directory).is_some() {
            return Err(format!("Multiple libraries register Steam Linux Runtime {id}. Resolve the duplicate in Steam."));
        }
    }
    runtime.ok_or_else(|| format!("Proton requires Steam Linux Runtime {id}. Install or verify that runtime in this Steam client."))
}

fn launcher(directory: &Path, name: &str, source: &Path) -> Result<PathBuf, String> {
    let path = directory.join(name);
    let invalid = || {
        format!(
            "Missing or unsafe Steam tool {}. Verify the tool in Steam.",
            path.display()
        )
    };
    let parent =
        fs::canonicalize(directory.parent().ok_or_else(invalid)?).map_err(|_| invalid())?;
    let tool = fs::canonicalize(directory).map_err(|_| invalid())?;
    if crate::profile::reject_reparse(directory).is_err()
        || crate::profile::reject_reparse(directory.parent().ok_or_else(invalid)?).is_err()
        || tool.parent() != Some(&parent)
        || tool.starts_with(source)
        || (cfg!(unix) && tool.as_os_str().as_encoded_bytes().contains(&b':'))
        || !super::executable(&path)
        || !fs::canonicalize(&path)
            .map_err(|_| invalid())?
            .starts_with(&tool)
    {
        return Err(invalid());
    }
    Ok(path)
}

pub(super) fn registration<'a>(
    roots: &'a [SteamRoot],
    source: &Path,
    saved: Option<&'a SteamRoot>,
) -> Result<SteamRegistration<'a>, String> {
    let steam = game::steam_registration(roots, source, saved)?
        .ok_or("No Steam client registers this Among Us installation. Connect the Steam library and reselect the original game folder.")?;
    if steam.root.client == SteamClient::Flatpak {
        return Err("Flatpak Steam owns this installation. Perfect Sync cannot verify access to the isolated copy inside that sandbox. Use a native Steam installation and select its game folder.".into());
    }
    Ok(steam)
}

pub(super) fn resolve(source: &Path, saved: Option<&Path>) -> Result<RuntimeContext, String> {
    let roots = game::linux_steam_roots();
    let saved = saved.map(|path| SteamRoot {
        path: path.to_path_buf(),
        client: SteamClient::Native,
    });
    let steam = registration(&roots, source, saved.as_ref())?;
    let (tool, prefix) = select_pair(&steam)?;
    let proton = launcher(&tool, "proton", source)?;
    let mut dependency = None;
    let mut args = Vec::new();
    let program = if let Some(id) = tool_dependency(&tool, "/proton %verb%")? {
        let runtime = runtime_directory(&steam, id)?;
        let entry = launcher(&runtime, "_v2-entry-point", source)?;
        if tool_dependency(&runtime, "/_v2-entry-point --verb=%verb% --")?.is_some() {
            return Err("This Steam Linux Runtime requires an unsupported nested tool.".into());
        }
        dependency = Some(runtime);
        args.extend(["--verb=run".into(), "--".into(), proton.into_os_string()]);
        entry
    } else {
        proton
    };
    args.push("run".into());
    Ok(RuntimeContext {
        host: HostPlatform::Linux,
        runtime: Runtime::Proton,
        prefix: Some(prefix),
        launcher: Some(program),
        launcher_args: args,
        steam: Some(SteamEnvironment {
            client: steam.root.path.clone(),
            tool,
            dependency,
        }),
    })
}

impl SteamEnvironment {
    pub(super) fn environment(
        &self,
        data: &Path,
        cwd: &Path,
        env: &mut Vec<(OsString, OsString)>,
    ) -> Result<(), String> {
        if let Some(config) = metadata(&data.join("config_info"))? {
            if !prefix_tool(&config, &self.client)
                .is_some_and(|tool| game::same_path(tool, &self.tool))
            {
                return Err("The Proton prefix changed. Check Steam and try again.".into());
            }
        }
        let mut tools = self.tool.as_os_str().to_owned();
        if let Some(runtime) = &self.dependency {
            tools.push(":");
            tools.push(runtime);
        }
        env.extend([
            ("STEAM_COMPAT_DATA_PATH".into(), data.as_os_str().to_owned()),
            (
                "STEAM_COMPAT_CLIENT_INSTALL_PATH".into(),
                self.client.as_os_str().to_owned(),
            ),
            (
                "STEAM_COMPAT_INSTALL_PATH".into(),
                cwd.as_os_str().to_owned(),
            ),
            ("STEAM_COMPAT_TOOL_PATHS".into(), tools.clone()),
            ("STEAM_COMPAT_MOUNTS".into(), tools),
            ("STEAM_COMPAT_APP_ID".into(), STEAM_APP_ID.into()),
            ("SteamAppId".into(), STEAM_APP_ID.into()),
            ("SteamGameId".into(), STEAM_APP_ID.into()),
        ]);
        Ok(())
    }
}
