use crate::catalog::{AssetRules, Catalog};
use crate::codec::{decode, CodecError};
use crate::diff::{diff, Action};
use crate::types::{canonical_repo_id, ModTag, Trust};
use serde::Serialize;
use std::collections::HashMap;

#[derive(Debug, PartialEq, Serialize)]
pub struct PreviewItem {
    pub name: String,
    pub repo: Option<String>,
    pub tags: Vec<ModTag>,
    pub action: Action,
    pub from: Option<String>,
    pub to: String,
    pub asset: Option<String>,
    pub detail: String,
    pub trust: Trust,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub name: String,
    pub game_build: Option<String>,
    pub items: Vec<PreviewItem>,
    pub warnings: Vec<String>,
    pub levelimposter_maps: Vec<String>,
}

pub fn declared_asset(rules: &AssetRules, asset: &str) -> bool {
    rules.dll_name.as_ref().is_some_and(|expected| {
        expected.eq_ignore_ascii_case(asset)
            || asset
                .rsplit_once('.')
                .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("zip"))
    })
}

pub fn preview(
    code: &str,
    cat: &Catalog,
    installed: &[(String, String)],
) -> Result<Preview, CodecError> {
    let manifest = decode(code)?;
    let mut catalog_by_id = HashMap::with_capacity(cat.mods.len());
    for entry in &cat.mods {
        catalog_by_id
            .entry(canonical_repo_id(&entry.id))
            .or_insert(entry);
        if let Some(repo) = &entry.repo {
            catalog_by_id
                .entry(canonical_repo_id(repo))
                .or_insert(entry);
        }
    }
    let lookup = |id: &str| catalog_by_id.get(&canonical_repo_id(id)).copied();
    let selected: Vec<_> = manifest
        .mods
        .iter()
        .filter_map(|requested| lookup(&requested.id).map(|entry| entry.id.clone()))
        .collect();
    let plan = crate::deps::resolve(cat, &selected)
        .map_err(|_| CodecError::MalformedManifest("invalid catalog dependencies"))?;
    let mut warnings = Vec::new();
    for requested in &manifest.mods {
        if let Some(entry) = lookup(&requested.id) {
            if let Some(requirements) = plan.requirements.get(&entry.id) {
                if !crate::version::satisfies_all(&requested.v, requirements) {
                    warnings.push(format!(
                        "{} {} is pinned outside the required range {}. The game may fail to load.",
                        entry.name,
                        requested.v,
                        requirements.join(", ")
                    ));
                }
            }
        }
    }
    let rows = diff(&manifest, installed);
    let items = rows
        .into_iter()
        .map(|row| {
            let entry = lookup(&row.id);
            let name = entry
                .map(|e| e.name.clone())
                .unwrap_or_else(|| row.id.clone());
            let repo = entry.and_then(|e| e.repo.clone()).unwrap_or(row.id);
            let tags = entry.map(|e| e.tags.clone()).unwrap_or_default();
            let trust = entry
                .filter(|entry| match row.asset.as_deref() {
                    Some(file) => declared_asset(&entry.asset_rules, file),
                    None => entry.asset_rules.dll_name.is_some(),
                })
                .map_or(Trust::Flagged, |entry| entry.trust);
            let detail = match row.action {
                Action::Install => "not installed yet".to_string(),
                Action::Change => format!(
                    "you have {}, lobby needs {}",
                    row.from.clone().unwrap_or_default(),
                    row.to
                ),
                Action::Ok => format!("{}, already installed", row.to),
            };
            PreviewItem {
                name,
                repo: Some(repo),
                tags,
                action: row.action,
                from: row.from,
                to: row.to,
                asset: row.asset,
                detail,
                trust,
            }
        })
        .collect();
    let game_build = None;
    Ok(Preview {
        name: manifest
            .name
            .unwrap_or_else(|| "Imported lobby".to_string()),
        game_build,
        levelimposter_maps: manifest.levelimposter_maps,
        items,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::parse;
    use crate::codec::encode;
    use crate::profile::{to_manifest, ProfileRecord};
    use crate::types::{
        LobbyManifest, ManifestMod, MAX_ASSET_NAME_LEN, MAX_MANIFEST_MODS, MAX_MANIFEST_NAME_LEN,
        MAX_VERSION_LEN,
    };

    const SAMPLE: &str = include_str!("../fixtures/catalog.sample.json");

    #[test]
    fn builds_named_preview_rows() {
        let cat = parse(SAMPLE).unwrap();
        let manifest = LobbyManifest {
            v: 1,
            name: Some("TownOfUs Night".into()),
            platform: None,
            game_build: Some("17.0.1".into()),
            mods: vec![ManifestMod {
                id: "au-avengers/tou-mira".into(),
                v: "1.6.3".into(),
                asset: Some("TouMira-v1.6.3-x86-steam-itch.zip".into()),
            }],
            levelimposter_maps: Vec::new(),
            loader: None,
        };
        let code = encode(&manifest).unwrap();
        let p = preview(
            &code,
            &cat,
            &[("AU-AVENGERS/TOU-MIRA".into(), "1.6.2".into())],
        )
        .unwrap();
        assert_eq!(p.name, "TownOfUs Night");
        assert_eq!(p.items[0].name, "Town of Us - Mira");
        assert_eq!(p.items[0].action, Action::Change);
        assert_eq!(p.items[0].detail, "you have 1.6.2, lobby needs 1.6.3");
        assert_eq!(p.items[0].to, "1.6.3");
        assert_eq!(
            p.items[0].asset.as_deref(),
            Some("TouMira-v1.6.3-x86-steam-itch.zip")
        );
        assert!(p.game_build.is_none());
    }

    #[test]
    fn alternate_dll_cannot_inherit_catalog_approval() {
        let cat = parse(
            r#"{"schema":1,"mods":[{
                "id":"NuclearPowered/Reactor","name":"Reactor","summary":"",
                "tags":[],"dependencies":[],"trust":"trusted","assetRules":{"dllName":"Reactor.dll"}
            }]}"#,
        )
        .unwrap();
        let mut manifest = LobbyManifest {
            v: 1,
            name: None,
            platform: None,
            game_build: None,
            mods: vec![ManifestMod {
                id: "NuclearPowered/Reactor".into(),
                v: "v1".into(),
                asset: Some("Reactor.dll".into()),
            }],
            levelimposter_maps: Vec::new(),
            loader: None,
        };
        let installed = [("nuclearpowered/reactor".into(), "v1".into())];
        let known = preview(&encode(&manifest).unwrap(), &cat, &installed).unwrap();
        assert_eq!(known.items[0].trust, Trust::Trusted);

        manifest.mods[0].asset = Some("Other.DLL".into());
        let other = preview(&encode(&manifest).unwrap(), &cat, &installed).unwrap();
        assert_eq!(other.items[0].trust, Trust::Flagged);
        assert_eq!(other.items[0].asset.as_deref(), Some("Other.DLL"));
        let mut unruled = cat;
        unruled.mods[0].asset_rules.dll_name = None;
        unruled.mods[0].repo = Some("Moved/Reactor".into());
        manifest.mods[0].id = "Moved/Reactor".into();
        let alternate = preview(&encode(&manifest).unwrap(), &unruled, &[]).unwrap();
        assert_eq!(alternate.items[0].name, "Reactor");
        assert_eq!(alternate.items[0].trust, Trust::Flagged);
    }

    #[test]
    fn profile_share_keeps_exact_unknown_pins_and_maps_without_local_metadata() {
        let profile: ProfileRecord = serde_json::from_str(
            r##"{
                "id":"private-profile","name":"Map night","crewColor":"#fff",
                "gameBuild":"17.0.1","gameInstanceId":"private-instance",
                "mods":[
                    {"packageId":"local","name":"Private","version":"local","enabled":true,
                     "file":"Private.dll","source":"file","tags":[]},
                    {"packageId":"BepInEx/BepInEx","name":"Extra","version":"release/V1",
                     "enabled":true,"asset":"Extra.dll","source":"github","tags":[]},
                    {"packageId":"DigiWorm0/LevelImposter","name":"Maps","version":"v0.21.2-beta",
                     "enabled":true,"source":"catalog","tags":[]}
                ],
                "levelimposterMaps":["0ED1F569-EAF5-4EF6-B91C-F41AD78D4018"]
            }"##,
        )
        .unwrap();
        let code = encode(&to_manifest(&profile)).unwrap();
        let manifest = decode(&code).unwrap();
        assert_eq!(manifest.mods.len(), 2);
        assert!(manifest.platform.is_none());
        assert!(manifest.game_build.is_none());
        assert!(manifest.loader.is_none());

        let cat = parse(SAMPLE).unwrap();
        let installed = [("bepinex/bepinex".into(), "release/v1".into())];
        let p = preview(&code, &cat, &installed).unwrap();
        let unknown = &p.items[0];
        assert_eq!(unknown.repo.as_deref(), Some("BepInEx/BepInEx"));
        assert_eq!(unknown.trust, Trust::Flagged);
        assert_eq!(unknown.asset.as_deref(), Some("Extra.dll"));
        assert_eq!(unknown.to, "release/V1");
        assert_eq!(unknown.action, Action::Change);
        assert_eq!(
            serde_json::to_value(p).unwrap()["levelimposterMaps"],
            serde_json::json!(["0ED1F569-EAF5-4EF6-B91C-F41AD78D4018"])
        );
    }

    #[test]
    fn rejects_an_invalid_manifest_before_building_preview() {
        let manifest = LobbyManifest {
            v: 1,
            name: None,
            platform: None,
            game_build: None,
            mods: vec![
                ManifestMod {
                    id: "Owner/Repo".into(),
                    v: "1".into(),
                    asset: None,
                },
                ManifestMod {
                    id: "owner/repo".into(),
                    v: "2".into(),
                    asset: None,
                },
            ],
            levelimposter_maps: Vec::new(),
            loader: None,
        };
        assert_eq!(
            encode(&manifest),
            Err(CodecError::MalformedManifest(
                "duplicate mod repository identity"
            ))
        );
    }

    #[test]
    fn previews_a_maximum_valid_manifest() {
        let cat = parse(SAMPLE).unwrap();
        let version = "1".repeat(MAX_VERSION_LEN);
        let asset = format!("{}.dll", "a".repeat(MAX_ASSET_NAME_LEN - 4));
        let manifest = LobbyManifest {
            v: 1,
            name: Some("n".repeat(MAX_MANIFEST_NAME_LEN)),
            platform: None,
            game_build: Some(version.clone()),
            mods: (0..MAX_MANIFEST_MODS)
                .map(|i| ManifestMod {
                    id: format!("Owner/Repo{i}"),
                    v: version.clone(),
                    asset: Some(asset.clone()),
                })
                .collect(),
            levelimposter_maps: Vec::new(),
            loader: None,
        };
        let result = preview(&encode(&manifest).unwrap(), &cat, &[]).unwrap();
        assert_eq!(result.items.len(), MAX_MANIFEST_MODS);
    }
}
