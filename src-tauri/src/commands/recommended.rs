use super::*;
use perfect_sync_core::catalog::CatalogEntry;
use perfect_sync_core::resolver::ResolveError;
use perfect_sync_core::{tou_cosmetics, version};

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum RecommendedInstall {
    Installed { profile: ProfileRecord },
    Review { reason: String },
}

#[derive(Debug)]
enum InstallIssue {
    Review(String),
    Failed(String),
}

use InstallIssue::Review;

impl From<String> for InstallIssue {
    fn from(error: String) -> Self {
        Self::Failed(error)
    }
}

impl From<ResolveError> for InstallIssue {
    fn from(error: ResolveError) -> Self {
        match error {
            ResolveError::NoAsset(reason) | ResolveError::NoRelease(reason) => Review(reason),
            error => Self::Failed(error.to_string()),
        }
    }
}

fn outcome(install: Result<ProfileRecord, InstallIssue>) -> Result<RecommendedInstall, String> {
    match install {
        Ok(profile) => Ok(RecommendedInstall::Installed { profile }),
        Err(Review(reason)) => Ok(RecommendedInstall::Review { reason }),
        Err(InstallIssue::Failed(error)) => Err(error),
    }
}

#[tauri::command]
pub async fn install_recommended(
    profile_id: String,
    game_instance_id: String,
    id: String,
    repo: String,
    on_progress: Channel<OperationProgress>,
) -> Result<RecommendedInstall, String> {
    blocking(move || {
        let _guard = lock_profile_mutation(&profile_id)?;
        let reporter = ProgressReporter::new(on_progress);
        reporter.stage("preparing", "Checking the profile and trusted catalog");
        let catalog = bundled_catalog();
        let root = match trusted_entry(&catalog, &id, Some(&repo)) {
            Ok(entry) => entry,
            Err(issue) => return outcome(Err(issue)),
        };
        managed_instance::migrate_direct_source_storage()?;
        let saved = settings::load().map_err(|error| error.to_string())?;
        let profiles = settings::profiles_root();
        outcome(profile_transaction(
            &profiles,
            &profile_id,
            |stage, store| {
                let mut profile = store
                    .load(&profile_id)
                    .map_err(|error| error.to_string())?
                    .ok_or_else(|| "profile not found".to_string())?;
                let instance = install_target(&saved, &profile, &game_instance_id)?;
                ensure_or_refresh_source(instance, profile.game_build.as_deref())?;
                let refreshed = settings::load().map_err(|error| error.to_string())?;
                let current = selected_profile_instance(&refreshed, Some(&game_instance_id))?;
                if current.arch != instance.arch
                    || current.store != instance.store
                    || current.runtime != instance.runtime
                    || current.path != instance.path
                {
                    return Err(InstallIssue::Failed(
                        "The game's installation changed. Reopen the profile before installing."
                            .into(),
                    ));
                }
                let client = ProgressHttp::new(http()?, Some(&reporter));
                let install = InstallContext {
                    stage_root: stage,
                    profile_id: &profile_id,
                    http: &client,
                    catalog: &catalog,
                    arch: &arch_str(instance.arch),
                    store: instance.store,
                    runtime: instance.runtime,
                };
                reporter.stage(
                    "resolving",
                    "Checking stable releases and required dependencies",
                );
                install_missing(&install, &mut profile, root)?;
                reporter.stage("finalizing", "Saving the profile");
                store.save(&profile).map_err(|error| error.to_string())?;
                Ok(profile)
            },
        ))
    })
    .await
}

fn install_target<'a>(
    saved: &'a Settings,
    profile: &ProfileRecord,
    game_instance_id: &str,
) -> Result<&'a settings::GameInstance, InstallIssue> {
    if profile.game_instance_id.as_deref() != Some(game_instance_id) {
        return Err(InstallIssue::Failed(
            "This profile's Among Us installation changed. Reopen the profile before installing."
                .into(),
        ));
    }
    Ok(selected_profile_instance(saved, Some(game_instance_id))?)
}

fn trusted_entry<'a>(
    catalog: &'a Catalog,
    id: &str,
    requested_repo: Option<&str>,
) -> Result<&'a CatalogEntry, InstallIssue> {
    let Some(entry) = catalog
        .get(id)
        .filter(|entry| entry.trust == Trust::Trusted)
    else {
        return Err(Review(format!(
            "{id} is not a trusted entry in this version of Perfect Sync."
        )));
    };
    let repo = entry.repo.as_deref().unwrap_or(&entry.id);
    if requested_repo.is_some_and(|requested| !requested.eq_ignore_ascii_case(repo)) {
        return Err(Review(format!(
            "The selected repository does not match the trusted source for {}.",
            entry.name
        )));
    }
    if entry.asset_rules.dll_name.is_none() {
        return Err(Review(format!(
            "The trusted catalog does not specify a DLL for {}.",
            entry.name
        )));
    }
    Ok(entry)
}

fn stable_tag(tag: &str) -> bool {
    tag.strip_prefix(['v', 'V'])
        .unwrap_or(tag)
        .split('.')
        .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

fn recommended_tag(
    http: &dyn Http,
    repo: &str,
    requirements: &[String],
    managed: bool,
) -> Result<String, InstallIssue> {
    let latest = resolver::fetch_latest_release_tag_strict(http, repo)?;
    if !stable_tag(&latest) {
        return Err(Review(format!(
            "{repo} marks {latest} as latest, but it is not a stable numeric version."
        )));
    }
    if requirements.is_empty() || version::satisfies_all(&latest, requirements) {
        return Ok(latest);
    }
    if !managed {
        return Err(Review(format!(
            "{repo} {latest} does not meet the profile's requirement of {}.",
            requirements.join(", ")
        )));
    }

    #[derive(Deserialize)]
    struct ReleaseStatus {
        tag_name: String,
        draft: bool,
        prerelease: bool,
    }

    let url = format!("https://api.github.com/repos/{repo}/releases?per_page=100");
    let body = match http.get_text(&url) {
        Err(ResolveError::HttpStatus(404)) => {
            return Err(Review(format!(
                "GitHub could not verify earlier releases of {repo}."
            )))
        }
        Err(ResolveError::HttpStatus(403 | 429)) => {
            return Err(Review(format!(
                "GitHub limited release checks for {repo}. Review a version matching {}.",
                requirements.join(", ")
            )))
        }
        body => body?,
    };
    let releases: Vec<ReleaseStatus> =
        serde_json::from_str(&body).map_err(|error| error.to_string())?;
    releases
        .into_iter()
        .filter(|release| !release.draft && !release.prerelease)
        .map(|release| release.tag_name)
        .filter(|tag| stable_tag(tag) && version::satisfies_all(tag, requirements))
        .max_by(|a, b| version::cmp(a, b).expect("matching versions are semver"))
        .ok_or_else(|| {
            Review(format!(
                "No verified stable release of {repo} satisfies {}.",
                requirements.join(", ")
            ))
        })
}

fn recommended_download(
    install: &InstallContext<'_>,
    entry: &CatalogEntry,
    requirements: &[String],
    managed: bool,
) -> Result<InstallRequest, InstallIssue> {
    let repo = entry.repo.as_deref().unwrap_or(&entry.id);
    let tag = recommended_tag(install.http, repo, requirements, managed)?;
    let release = resolver::fetch_release_by_tag(install.http, repo, &tag)?;
    let asset = pick_profile_asset(
        &release,
        repo,
        &entry.asset_rules,
        install.arch,
        install.store,
        install.runtime,
    )
    .map_err(Review)?
    .filter(|asset| {
        declared_asset(&entry.asset_rules, &asset.name)
            && (!is_tou_mira(repo)
                || asset
                    .name
                    .get(.."TouMira".len())
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("TouMira")))
    })
    .ok_or_else(|| {
        Review(format!(
            "{} {tag} has no unique catalog file for this Among Us installation.",
            entry.name
        ))
    })?;
    Ok(InstallRequest {
        package_id: entry.id.clone(),
        name: entry.name.clone(),
        repo: repo.to_string(),
        tags: entry.tags.clone(),
        managed,
        resolved: resolver::resolved_asset(install.http, &release, asset)?,
    })
}

fn matches_entry(installed: &InstalledMod, entry: &CatalogEntry) -> bool {
    let repo = entry.repo.as_deref().unwrap_or(&entry.id);
    let matches = |id: &str| id.eq_ignore_ascii_case(&entry.id) || id.eq_ignore_ascii_case(repo);
    matches(&installed.package_id) || installed.repo.as_deref().is_some_and(matches)
}

fn verify_dependency(
    install: &InstallContext<'_>,
    entry: &CatalogEntry,
    installed: &InstalledMod,
    requirements: &[String],
    plugins: &HashSet<String>,
) -> Result<(), InstallIssue> {
    let name = &entry.name;
    if !installed.enabled {
        return Err(Review(format!("{name} is installed but disabled.")));
    }
    if !stable_tag(&installed.version) {
        return Err(Review(format!(
            "The installed version of {name} is not a stable numeric release."
        )));
    }
    if !requirements.is_empty() && !version::satisfies_all(&installed.version, requirements) {
        return Err(Review(format!(
            "Installed {name} {} does not satisfy {}.",
            installed.version,
            requirements.join(", ")
        )));
    }
    let repo = entry.repo.as_deref().unwrap_or(&entry.id);
    let dll = entry.asset_rules.dll_name.as_deref().unwrap();
    let file = installed.file.as_deref().unwrap_or_default();
    let lower = file.to_ascii_lowercase();
    let asset = installed.asset.as_deref().unwrap_or_default();
    let recognized = if is_tou_mira(&entry.id) {
        let files = profile::tou_bundle_files(install.stage_root, install.profile_id)
            .map_err(|error| error.to_string())?;
        let bepinex = install.stage_root.join(install.profile_id).join("BepInEx");
        asset.to_ascii_lowercase().ends_with(".zip")
            && files
                .iter()
                .any(|path| path.ends_with(profile::TOU_ROOT_DLL))
            && files
                .iter()
                .all(|path| safe_nonempty_plugin(&bepinex.join(path)))
    } else {
        asset.eq_ignore_ascii_case(dll)
    };
    if !installed.package_id.eq_ignore_ascii_case(&entry.id)
        || !installed
            .repo
            .as_deref()
            .is_some_and(|id| id.eq_ignore_ascii_case(repo))
        || installed.source == ModSource::File
        || !file.eq_ignore_ascii_case(dll)
        || !recognized
        || !plugins.contains(&lower)
        || plugins.contains(&format!("{lower}.disabled"))
        || installed.plugin_sha256.is_none()
    {
        return Err(Review(format!(
            "The installed {name} cannot be verified as the trusted {dll} release."
        )));
    }
    let actual = profile::plugin_sha256(install.stage_root, install.profile_id, file)
        .map_err(|error| error.to_string())?;
    if installed.plugin_sha256.as_ref() != Some(&actual) {
        return Err(Review(format!("{file} changed since installation.")));
    }
    Ok(())
}

fn install_missing(
    install: &InstallContext<'_>,
    profile: &mut ProfileRecord,
    root: &CatalogEntry,
) -> Result<(), InstallIssue> {
    if profile
        .mods
        .iter()
        .any(|installed| matches_entry(installed, root))
    {
        return Err(Review(format!("{} is already installed.", root.name)));
    }
    let catalog = install.catalog;
    let plan = deps::resolve(catalog, std::slice::from_ref(&root.id))
        .map_err(|error| error.to_string())?;
    let mut roots = explicit_catalog_roots(profile, catalog);
    let combined;
    let constraints = if roots.is_empty() {
        &plan.requirements
    } else {
        roots.push(root.id.clone());
        combined = deps::resolve(catalog, &roots).map_err(|error| error.to_string())?;
        &combined.requirements
    };
    let plugins = staged_plugin_names(install.stage_root, install.profile_id)?;
    let occupied = |file: &str| {
        let lower = file.to_ascii_lowercase();
        plugins.contains(&lower)
            || plugins.contains(&format!("{lower}.disabled"))
            || profile.mods.iter().any(|installed| {
                installed
                    .file
                    .as_deref()
                    .is_some_and(|owned| owned.eq_ignore_ascii_case(file))
            })
    };
    let mut missing = Vec::new();
    for id in &plan.ordered {
        let entry = trusted_entry(catalog, id, None)?;
        let requirements = constraints.get(id).map_or(&[][..], Vec::as_slice);
        if let Some(provider) = installed_dependency_provider(profile, catalog, id) {
            if !id.eq_ignore_ascii_case(&root.id)
                && is_tou_mira(&provider.package_id)
                && !plan.requirements.contains_key(id)
            {
                let bundle = trusted_entry(catalog, TOU_MIRA_ID, provider.repo.as_deref())?;
                verify_dependency(install, bundle, provider, &[], &plugins)?;
                continue;
            }
            return Err(Review(format!(
                "{} supplies its own copy of {}. Review that bundle first.",
                provider.name, entry.name
            )));
        }
        let mut existing = profile
            .mods
            .iter()
            .filter(|installed| matches_entry(installed, entry));
        if let Some(installed) = existing.next() {
            if existing.next().is_some() {
                return Err(Review(format!(
                    "Multiple installed mods claim {}.",
                    entry.name
                )));
            }
            verify_dependency(install, entry, installed, requirements, &plugins)?;
            continue;
        }
        let dll = entry.asset_rules.dll_name.as_deref().unwrap();
        if occupied(dll) {
            return Err(Review(format!("{dll} already exists in this profile.")));
        }
        for provided in &entry.provides {
            let bundled = trusted_entry(catalog, provided, None)?;
            if profile
                .mods
                .iter()
                .any(|installed| matches_entry(installed, bundled))
                || occupied(bundled.asset_rules.dll_name.as_deref().unwrap())
            {
                return Err(Review(format!(
                    "{} would hide the existing copy of {}.",
                    entry.name, bundled.name
                )));
            }
        }
        if is_tou_mira(id) {
            for file in tou_cosmetics::MODERN_PACKAGE_FILES {
                let name = file.rsplit('/').next().unwrap();
                if occupied(name) {
                    return Err(Review(format!(
                        "Town of Us could hide the existing {name}."
                    )));
                }
            }
            if !profile::tou_bundle_files(install.stage_root, install.profile_id)
                .map_err(|error| error.to_string())?
                .is_empty()
            {
                return Err(Review(
                    "This profile already contains a Town of Us bundle.".into(),
                ));
            }
        }
        missing.push((entry, requirements));
    }
    for (entry, requirements) in missing {
        let managed = is_managed_dependency(&root.id, &entry.id);
        let request = recommended_download(install, entry, requirements, managed)?;
        install_record(install, profile, request)?;
        if is_tou_mira(&entry.id) {
            let files = profile::tou_bundle_files(install.stage_root, install.profile_id)
                .map_err(|error| error.to_string())?;
            if let Some(extra) = files.iter().find(|file| {
                file.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"))
                    && !file
                        .file_name()
                        .unwrap()
                        .eq_ignore_ascii_case(profile::TOU_ROOT_DLL)
            }) {
                return Err(Review(format!(
                    "The Town of Us package includes an extra plugin: {}.",
                    extra.display()
                )));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const REACTOR: &str = "NuclearPowered/Reactor";
    const TOR: &str = "TheOtherRolesAU/TheOtherRoles";

    struct Releases {
        latest: &'static str,
        files: &'static [&'static str],
    }

    impl Http for Releases {
        fn get_text_with_url(&self, url: &str) -> Result<resolver::TextResponse, ResolveError> {
            let repo = url.strip_suffix("/releases/latest").unwrap();
            Ok(resolver::TextResponse {
                final_url: format!("{repo}/releases/tag/{}", self.latest),
                body: String::new(),
            })
        }

        fn get_text(&self, url: &str) -> Result<String, ResolveError> {
            if url.starts_with("https://api.github.com/") {
                return Ok(r#"[
                    {"tag_name":"v2.4.0","draft":false,"prerelease":false},
                    {"tag_name":"v2.4.1","draft":false,"prerelease":true},
                    {"tag_name":"v2.4.2","draft":true,"prerelease":false},
                    {"tag_name":"v2.3.0","draft":false,"prerelease":false}
                ]"#
                .into());
            }
            let (repo, _) = url.split_once("/releases/expanded_assets/").unwrap();
            let files: &[&str] = if repo.ends_with(REACTOR) {
                &["Reactor.dll"]
            } else {
                self.files
            };
            Ok(files
                .iter()
                .map(|file| {
                    format!(
                        r#"<a href="{repo}/releases/download/{}/{file}"></a>"#,
                        self.latest
                    )
                })
                .collect())
        }

        fn head(&self, url: &str) -> Result<resolver::HeadResponse, ResolveError> {
            Ok(resolver::HeadResponse {
                final_url: url.to_string(),
                content_length: Some(6),
            })
        }

        fn get_bytes(&self, _: &str) -> Result<Vec<u8>, ResolveError> {
            Ok(b"plugin".to_vec())
        }
    }

    fn profile() -> ProfileRecord {
        ProfileRecord {
            id: "one-click".into(),
            name: "Crew".into(),
            crew_color: "#fff".into(),
            game_build: None,
            game_instance_id: Some("steam".into()),
            mods: Vec::new(),
            levelimposter_maps: Vec::new(),
        }
    }

    fn context<'a>(
        stage_root: &'a Path,
        catalog: &'a Catalog,
        http: &'a dyn Http,
    ) -> InstallContext<'a> {
        InstallContext {
            stage_root,
            profile_id: "one-click",
            catalog,
            http,
            arch: "x64",
            store: Store::Steam,
            runtime: Runtime::Native,
        }
    }

    #[test]
    fn refuses_untrusted_or_mismatched_sources_and_changed_profiles() {
        let catalog = bundled_catalog();
        for (id, repo) in [
            ("Hosted/Only", "Hosted/Only"),
            ("artriy/Perfect-Comms", "artriy/Perfect-Comms"),
            (REACTOR, "Other/Reactor"),
            (REACTOR, "https://github.com/NuclearPowered/Reactor"),
            ("astra1dev/AUnlocker", "AstralKitsune/AUnlocker"),
        ] {
            assert!(matches!(
                trusted_entry(&catalog, id, Some(repo)),
                Err(Review(_))
            ));
        }
        assert!(matches!(
            install_target(&Settings::default(), &profile(), "epic"),
            Err(InstallIssue::Failed(_))
        ));
    }

    #[test]
    fn selects_only_stable_compatible_versions_and_the_matching_town_of_us_package() {
        let catalog = bundled_catalog();
        let http = Releases {
            latest: "v2.5.0",
            files: &["TouMira-x64-Release.zip", "TownOfUsMira.dll"],
        };
        let mut install = context(Path::new("."), &catalog, &http);
        let tou = catalog.get(TOU_MIRA_ID).unwrap();
        let request = recommended_download(&install, tou, &[], false).unwrap();
        assert_eq!(request.resolved.asset_name, "TouMira-x64-Release.zip");
        install.arch = "x86";
        assert!(matches!(
            recommended_download(&install, tou, &[], false),
            Err(Review(_))
        ));
        let ambiguous = Releases {
            latest: "v2.5.0",
            files: &[
                "TouMira-x64-Release.zip",
                "TouMira-x64-steam-epic-msstore.zip",
            ],
        };
        assert!(matches!(
            recommended_download(
                &context(Path::new("."), &catalog, &ambiguous),
                tou,
                &[],
                false
            ),
            Err(Review(_))
        ));
        let requirements = &catalog.get(TOR).unwrap().dependency_versions[REACTOR];
        assert_eq!(
            recommended_tag(&http, REACTOR, std::slice::from_ref(requirements), true).unwrap(),
            "v2.4.0"
        );
        assert_eq!(
            recommended_tag(&http, REACTOR, &["<2.5.0".into()], true).unwrap(),
            "v2.4.0"
        );
        let beta = Releases {
            latest: "v2.4.2b15",
            ..http
        };
        assert!(matches!(
            recommended_tag(&beta, REACTOR, &[], false),
            Err(Review(_))
        ));
    }

    #[test]
    fn reuses_verified_dependencies_without_changing_ownership_or_replacing_pins() {
        let temp = tempfile::tempdir().unwrap();
        let catalog = bundled_catalog();
        let http = Releases {
            latest: "v2.5.0",
            files: &["LevelImposter.dll"],
        };
        let install = context(temp.path(), &catalog, &http);
        let mut record = profile();
        let reactor = catalog.get(REACTOR).unwrap();
        let level = catalog.get(LEVELIMPOSTER_ID).unwrap();
        install_missing(&install, &mut record, reactor).unwrap();
        assert!(matches!(
            install_missing(&install, &mut record, reactor),
            Err(Review(_))
        ));
        assert!(matches!(
            install_missing(&install, &mut record, catalog.get(TOU_MIRA_ID).unwrap()),
            Err(Review(reason)) if reason.contains("Reactor")
        ));
        record.mods[0].managed = true;
        assert!(matches!(
            install_missing(&install, &mut record, catalog.get(TOR).unwrap()),
            Err(Review(reason)) if reason.contains("<=2.4.0")
        ));
        record.mods[0].enabled = false;
        profile::set_plugin_enabled(temp.path(), &record.id, "Reactor.dll", false).unwrap();
        assert!(matches!(
            install_missing(&install, &mut record, level),
            Err(Review(reason)) if reason.contains("disabled")
        ));
        assert!(!record.mods[0].enabled);
        assert!(temp
            .path()
            .join(&record.id)
            .join("BepInEx/plugins/Reactor.dll.disabled")
            .is_file());
        profile::set_plugin_enabled(temp.path(), &record.id, "Reactor.dll", true).unwrap();
        record.mods[0].enabled = true;
        record.mods[0].managed = false;
        record.mods[0].version = "2.3.0".into();
        let original = record.mods[0].clone();
        install_missing(&install, &mut record, level).unwrap();
        assert_eq!(record.mods[0], original);
        assert_eq!(record.mods[1].plugin_sha256, Some(sha256_hex(b"plugin")));
        let response = serde_json::to_value(outcome(Ok(record.clone())).unwrap()).unwrap();
        assert_eq!(response["kind"], "installed");
        assert_eq!(
            response["profile"]["mods"][1]["packageId"],
            LEVELIMPOSTER_ID
        );

        profile::install_plugin_bytes(temp.path(), &record.id, "Reactor.dll", b"changed").unwrap();
        let mira = catalog.get("All-Of-Us-Mods/MiraAPI").unwrap();
        assert!(matches!(
            install_missing(&install, &mut record, mira),
            Err(Review(reason)) if reason.contains("changed")
        ));
    }

    #[test]
    fn installs_missing_dependencies_once_and_only_for_the_requested_root() {
        let temp = tempfile::tempdir().unwrap();
        let catalog = bundled_catalog();
        let http = Releases {
            latest: "v2.5.0",
            files: &["LevelImposter.dll"],
        };
        let mut record = profile();
        install_missing(
            &context(temp.path(), &catalog, &http),
            &mut record,
            catalog.get(LEVELIMPOSTER_ID).unwrap(),
        )
        .unwrap();
        let dependencies: Vec<_> = record
            .mods
            .iter()
            .map(|installed| (installed.package_id.as_str(), installed.managed))
            .collect();
        assert_eq!(dependencies, [(REACTOR, true), (LEVELIMPOSTER_ID, false)]);
        for file in ["LevelImposter.dll", "Reactor.dll"] {
            assert_eq!(
                profile::plugin_sha256(temp.path(), &record.id, file).unwrap(),
                sha256_hex(b"plugin")
            );
        }
    }

    #[test]
    fn reuses_an_intact_bundle_but_never_assumes_a_bundled_dependency_version() {
        let temp = tempfile::tempdir().unwrap();
        let catalog = bundled_catalog();
        let http = Releases {
            latest: "v1.0.2",
            files: &["LevelImposter.dll"],
        };
        let install = context(temp.path(), &catalog, &http);
        let mut record = profile();
        let package = super::super::tests::epic_zip(&[
            ("BepInEx/plugins/Mini.RegionInstall.dll", b"mini"),
            ("BepInEx/plugins/MiraAPI.dll", b"mira"),
            ("BepInEx/plugins/Reactor.dll", b"reactor"),
            ("BepInEx/plugins/touhats.bundle", b"bundle"),
            ("BepInEx/plugins/touhats.catalog", b"catalog"),
            ("BepInEx/plugins/TownOfUsMira.dll", b"tou"),
            ("BepInEx/config/at.duikbo.regioninstall.cfg", b"config"),
        ]);
        let file =
            profile::install_tou_bundle_zip_bytes(temp.path(), &record.id, &package).unwrap();
        record.mods.push(InstalledMod {
            package_id: TOU_MIRA_ID.into(),
            name: "Town of Us - Mira".into(),
            repo: Some(TOU_MIRA_ID.into()),
            version: "1.7.3".into(),
            versions: vec!["1.7.3".into()],
            enabled: true,
            source: ModSource::Github,
            tags: vec![ModTag::Role],
            managed: false,
            personal: false,
            update: None,
            update_asset: None,
            plugin_sha256: Some(sha256_hex(b"tou")),
            file: Some(file),
            asset: Some("TouMira.v1.7.3-x64-steam-epic-msstore.zip".into()),
        });
        let level = catalog.get(LEVELIMPOSTER_ID).unwrap();
        let mut changed = record.clone();
        install_missing(&install, &mut record, level).unwrap();
        assert_eq!(record.mods.len(), 2);
        assert_eq!(record.mods[1].package_id, LEVELIMPOSTER_ID);
        for id in [TOR, REACTOR] {
            assert!(matches!(
                install_missing(&install, &mut record, catalog.get(id).unwrap()),
                Err(Review(reason)) if reason.contains("supplies")
            ));
        }
        profile::install_plugin_bytes(temp.path(), &changed.id, profile::TOU_ROOT_DLL, b"other")
            .unwrap();
        assert!(matches!(
            install_missing(&install, &mut changed, level),
            Err(Review(reason)) if reason.contains("changed")
        ));
    }

    #[test]
    fn review_discards_staged_dependencies_when_the_root_only_offers_an_alternative() {
        let temp = tempfile::tempdir().unwrap();
        let profiles = temp.path().join("profiles");
        let store = ProfileStore::new(&profiles);
        let original = profile();
        store.save(&original).unwrap();
        let catalog = bundled_catalog();
        let http = Releases {
            latest: "v2026.08.04",
            files: &["Alternate.dll"],
        };
        let result = profile_transaction(&profiles, &original.id, |stage, staged| {
            let mut record = staged.load(&original.id).unwrap().unwrap();
            install_missing(
                &context(stage, &catalog, &http),
                &mut record,
                catalog.get(LEVELIMPOSTER_ID).unwrap(),
            )?;
            Ok(record)
        });
        let response = serde_json::to_value(outcome(result).unwrap()).unwrap();
        assert_eq!(response["kind"], "review");
        assert!(response["reason"]
            .as_str()
            .unwrap()
            .contains("LevelImposter"));
        assert_eq!(store.load(&original.id).unwrap().unwrap(), original);
        assert!(!profiles
            .join(original.id)
            .join("BepInEx/plugins/Reactor.dll")
            .exists());
    }
}
