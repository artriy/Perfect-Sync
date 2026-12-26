use super::is_winhttp;
use crate::game;
use serde_json::Value;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const FLATPAK_ID: &str = "com.usebottles.bottles";
const FLATPAK_CLI: &[&str] = &["run", "--command=bottles-cli", FLATPAK_ID];

const REGISTRY_ERROR: &str = "Could not read the selected Bottles installation. Check bottles-cli, its JSON listing and permission to access this bottle.";
const OVERRIDE_ERROR: &str = "Bottles would filter or replace the loader setting. Allow WINEDLLOVERRIDES in this bottle's inherited environment and remove conflicting overrides, or set winhttp to native, builtin in Bottles.";

fn native_first(order: &str) -> bool {
    matches!(
        order.split(',').next().unwrap_or_default().trim(),
        "n" | "native"
    )
}

fn check_overrides(config: &Value) -> Result<(), String> {
    let mut inherited = config["Limit_System_Environment"] != true
        || config["Inherited_Environment_Variables"]
            .as_array()
            .is_some_and(|keys| keys.iter().any(|key| key == "WINEDLLOVERRIDES"));
    if let Some(overrides) = config["Environment_Variables"]["WINEDLLOVERRIDES"].as_str() {
        inherited = false;
        for group in overrides.split(';') {
            let Some((names, order)) = group.split_once('=') else {
                continue;
            };
            if names.split([',', ' ', '\t']).any(is_winhttp) {
                if !native_first(order) {
                    return Err(OVERRIDE_ERROR.into());
                }
                inherited = true;
            }
        }
    }
    if let Some(overrides) = config["DLL_Overrides"].as_object() {
        for (names, order) in overrides {
            if names.split([',', ' ', '\t']).any(is_winhttp) {
                if !order.as_str().is_some_and(native_first) {
                    return Err(OVERRIDE_ERROR.into());
                }
                inherited = true;
            }
        }
    }
    if !inherited {
        return Err(OVERRIDE_ERROR.into());
    }
    Ok(())
}

fn registered_name(prefix: &Path, root: &Path, listing: &[u8]) -> Result<Option<OsString>, String> {
    let registry: Value = serde_json::from_slice(listing).map_err(|_| REGISTRY_ERROR)?;
    let mut selected = None;
    for (name, config) in registry.as_object().ok_or(REGISTRY_ERROR)? {
        let Some(directory) = config["Path"].as_str().filter(|path| !path.is_empty()) else {
            continue;
        };
        if config["Environment"] == "Steam" || !game::same_path(&root.join(directory), prefix) {
            continue;
        }
        if selected.is_some()
            || name.trim().is_empty()
            || name.starts_with(['-', '\'', '"'])
            || name.contains(['\0', '\n', '\r'])
        {
            return Err("The selected bottle name is ambiguous or unsupported. Give it a unique name in Bottles.".into());
        }
        check_overrides(config)?;
        selected = Some(OsString::from(name));
    }
    Ok(selected)
}

pub(super) fn resolve(
    prefix: &Path,
    native: Option<PathBuf>,
    flatpak: Option<PathBuf>,
) -> Result<(PathBuf, Vec<OsString>), String> {
    select(prefix, native, flatpak, |launcher, cli, options| {
        let output = crate::process::command(launcher)
            .args(cli)
            .args(options)
            .output()
            .map_err(|_| REGISTRY_ERROR)?;
        Ok(output.status.success().then_some(output.stdout))
    })
}

fn select(
    prefix: &Path,
    native: Option<PathBuf>,
    flatpak: Option<PathBuf>,
    query: impl Fn(&Path, &[&str], &[&str]) -> Result<Option<Vec<u8>>, String>,
) -> Result<(PathBuf, Vec<OsString>), String> {
    if native.is_none() && flatpak.is_none() {
        return Err(
            "Could not find bottles-cli or Flatpak. Restore the selected Bottles installation."
                .into(),
        );
    }
    let mut selected = None;
    for (launcher, cli) in [(native, &[] as &[&str]), (flatpak, FLATPAK_CLI)] {
        let Some(launcher) = launcher else {
            continue;
        };
        let Some(root) = query(&launcher, cli, &["info", "bottles-path"])? else {
            if !cli.is_empty() {
                let apps = query(&launcher, &[], &["list", "--app", "--columns=application"])?
                    .ok_or(REGISTRY_ERROR)?;
                if !std::str::from_utf8(&apps)
                    .map_err(|_| REGISTRY_ERROR)?
                    .lines()
                    .any(|app| app.trim() == FLATPAK_ID)
                {
                    continue;
                }
            }
            return Err(REGISTRY_ERROR.into());
        };
        let root = Path::new(
            std::str::from_utf8(&root)
                .map_err(|_| REGISTRY_ERROR)?
                .trim_end_matches(['\r', '\n']),
        );
        if !root.is_absolute() {
            return Err(REGISTRY_ERROR.into());
        }
        let listing =
            query(&launcher, cli, &["--json", "list", "bottles"])?.ok_or(REGISTRY_ERROR)?;
        let Some(name) = registered_name(prefix, root, &listing)? else {
            continue;
        };
        if selected.is_some() {
            return Err("Both native and Flatpak Bottles register this prefix. Register it in only one installation before playing.".into());
        }
        selected = Some((launcher, cli, name));
    }
    let (launcher, cli, name) = selected.ok_or("No registered bottle matches the selected prefix. Open the matching Bottles installation and reselect the game inside that bottle's drive_c.")?;
    let mut args = Vec::with_capacity(cli.len() + 4);
    args.extend(cli.iter().copied().map(OsString::from));
    args.extend(["run".into(), "-b".into(), name, "-e".into()]);
    Ok((launcher, args))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn custom_prefix_uses_only_the_registered_launcher() {
        let temp = tempfile::tempdir().unwrap();
        let prefix = temp.path().join("Games");
        let root = temp.path().join("default");
        let listing = json!({"Crew 雪": {"Path": prefix, "Custom_Path": true}});
        let other = json!({"Crew 雪": {"Path": "Games"}});
        let choose = |native: Option<&Value>, flatpak: &Value| {
            select(
                &prefix,
                native.map(|_| "bottles-cli".into()),
                Some("flatpak".into()),
                |launcher, _, options| {
                    let registry = if launcher == Path::new("flatpak") {
                        flatpak
                    } else {
                        native.unwrap()
                    };
                    Ok(Some(match options {
                        ["info", "bottles-path"] => root.to_str().unwrap().as_bytes().to_vec(),
                        ["--json", "list", "bottles"] => serde_json::to_vec(registry).unwrap(),
                        _ => panic!("Unexpected query: {options:?}"),
                    }))
                },
            )
        };
        for native in [None, Some(&other)] {
            let (launcher, args) = choose(native, &listing).unwrap();
            assert_eq!(launcher, Path::new("flatpak"));
            assert_eq!(
                args,
                [
                    "run",
                    "--command=bottles-cli",
                    "com.usebottles.bottles",
                    "run",
                    "-b",
                    "Crew 雪",
                    "-e"
                ]
            );
        }
        let (launcher, args) = choose(Some(&listing), &other).unwrap();
        assert_eq!(launcher, Path::new("bottles-cli"));
        assert_eq!(args, ["run", "-b", "Crew 雪", "-e"]);
        assert!(choose(Some(&listing), &listing).is_err());
        assert!(choose(Some(&other), &other).is_err());
        let blocked = json!({"Blocked": {"Path": prefix, "Limit_System_Environment": true}});
        assert_eq!(choose(Some(&other), &blocked).unwrap_err(), OVERRIDE_ERROR);
        assert_eq!(
            choose(Some(&listing), &Value::Null).unwrap_err(),
            REGISTRY_ERROR
        );
    }

    #[test]
    fn native_registration_requires_no_flatpak_bottles_app() {
        let temp = tempfile::tempdir().unwrap();
        let prefix = temp.path().join("Local");
        let choose = |apps: &str| {
            select(
                &prefix,
                Some("bottles-cli".into()),
                Some("flatpak".into()),
                |launcher, _, options| {
                    Ok(match options {
                        ["info", "bottles-path"] if launcher == Path::new("flatpak") => None,
                        ["info", "bottles-path"] => {
                            Some(temp.path().to_str().unwrap().as_bytes().to_vec())
                        }
                        ["--json", "list", "bottles"] => {
                            Some(br#"{"Crew":{"Path":"Local"}}"#.to_vec())
                        }
                        ["list", "--app", "--columns=application"] => {
                            Some(apps.as_bytes().to_vec())
                        }
                        _ => panic!("Unexpected query: {options:?}"),
                    })
                },
            )
        };
        let (launcher, args) = choose("org.example.Other\n").unwrap();
        assert_eq!(launcher, Path::new("bottles-cli"));
        assert_eq!(args, ["run", "-b", "Crew", "-e"]);
        assert_eq!(
            choose("com.usebottles.bottles\n").unwrap_err(),
            REGISTRY_ERROR
        );
    }

    #[test]
    fn registered_bottle_uses_the_exact_prefix_and_loader_environment() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("bottles");
        let prefix = root.join("Local");
        let custom = temp.path().join("Custom prefix");
        for path in [&prefix, &custom] {
            std::fs::create_dir_all(path).unwrap();
        }
        let mut registry = json!({
            "Crew 雪": { "Path": "Local" },
            "Café": { "Path": custom, "Custom_Path": true }
        });
        let choose = |path: &Path, registry: &Value| {
            registered_name(path, &root, &serde_json::to_vec(registry).unwrap())
        };
        let crew = Some(OsString::from("Crew 雪"));
        assert_eq!(choose(&prefix, &registry).unwrap(), crew);
        assert_eq!(choose(&custom, &registry).unwrap(), Some("Café".into()));
        assert_eq!(
            choose(&temp.path().join("other/Local"), &registry).unwrap(),
            None
        );
        registry["Crew 雪"]["Limit_System_Environment"] = json!(true);
        assert_eq!(choose(&prefix, &registry).unwrap_err(), OVERRIDE_ERROR);
        registry["Crew 雪"]["Inherited_Environment_Variables"] = json!(["WINEDLLOVERRIDES"]);
        assert_eq!(choose(&prefix, &registry).unwrap(), crew);
        registry["Crew 雪"]["Environment_Variables"] = json!({"WINEDLLOVERRIDES":"d3d9=n"});
        assert_eq!(choose(&prefix, &registry).unwrap_err(), OVERRIDE_ERROR);
        registry["Crew 雪"]["DLL_Overrides"] = json!({"winhttp":"native,builtin"});
        assert_eq!(choose(&prefix, &registry).unwrap(), crew);
        registry["Crew 雪"]["DLL_Overrides"] = json!({"WINHTTP.DLL":"b,n"});
        assert_eq!(choose(&prefix, &registry).unwrap_err(), OVERRIDE_ERROR);
        registry["Café"]["Path"] = json!("Local");
        assert!(choose(&prefix, &registry).is_err());
    }
}
