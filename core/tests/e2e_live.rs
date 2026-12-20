//! End-to-end LIVE integration test for the full mod pipeline.
//!
//! Hits real release pages and CDNs, so it is `#[ignore]`d by default. Run with:
//!   cargo test -p perfect-sync-core --test e2e_live -- --ignored --nocapture
//!
//! It resolves Reactor's latest release, downloads the actual asset, installs it
//! into a temp profile's BepInEx/plugins, and builds the Doorstop launch spec.

use perfect_sync_core::resolver::Http;
use perfect_sync_core::types::{Runtime, Store};
use perfect_sync_core::{catalog, deps, loader, profile, resolver, tou_cosmetics, version};
use std::io::{Cursor, Read};
use std::path::Path;

const BUNDLED_CATALOG: &str = include_str!("../../catalog/catalog.json");

#[test]
#[ignore]
fn live_release_history_includes_older_mira_packs_and_aunlocker_files() {
    let http = resolver::UreqHttp::new(None);
    let history = resolver::fetch_releases(&http, "AU-Avengers/TOU-Mira", 50).unwrap();
    let old_pack = history.iter().skip(10).find_map(|release| {
        tou_cosmetics::select_release_asset(release, "x86", Store::Steam, Runtime::Native).unwrap()
    });
    assert!(old_pack.unwrap().size.bytes() > 0);
    let catalog = catalog::parse(BUNDLED_CATALOG).unwrap();
    let entry = catalog.get("astra1dev/AUnlocker").unwrap();
    let repo = entry.repo.as_deref().unwrap();
    let versions = resolver::fetch_releases(&http, repo, 50).unwrap();
    let latest = &versions[0];
    let exact = resolver::fetch_release_by_tag(&http, repo, &latest.tag).unwrap();
    assert!(exact.assets.iter().any(|file| {
        file.name.ends_with(".dll") && latest.assets.iter().any(|asset| asset.url == file.url)
    }));
}

/// LIVE: resolve + download the BepInEx IL2CPP pack from GitHub (no Thunderstore)
/// and install the Doorstop bootstrap + framework into a temp game + profile.
#[test]
#[ignore]
fn live_install_latest_bepinex_from_build_server() {
    // scrape the newest build from builds.bepinex.dev (the "always latest" path)
    let http = resolver::UreqHttp::new(None);
    let html = http
        .get_text("https://builds.bepinex.dev/projects/bepinex_be")
        .expect("fetch build listing");
    let (id, url) = loader::parse_latest_build(&html, "x86").expect("parse latest build");
    println!("latest loader: {id} -> {url}");
    assert!(id.starts_with("be."));

    let bytes = http.get_bytes(&url).expect("download loader pack");
    let tmp = tempfile::tempdir().unwrap();
    let game = tmp.path().join("game");
    let cache = tmp.path().join("cache");
    std::fs::create_dir_all(&game).unwrap();

    loader::install_pack_from_zip(&bytes, &game, &cache, &id).unwrap();

    assert!(
        game.join("winhttp.dll").exists(),
        "winhttp installed to game dir"
    );
    assert!(
        game.join("dotnet").join("coreclr.dll").exists(),
        "dotnet runtime installed"
    );
    assert!(
        game.join("BepInEx")
            .join("core")
            .join("BepInEx.Unity.IL2CPP.dll")
            .exists(),
        "preloader installed to game BepInEx/core"
    );
    assert!(loader::has_loader(&game));
    assert_eq!(
        loader::installed_version(&game).as_deref(),
        Some(id.as_str())
    );
}

#[test]
#[ignore]
fn live_town_of_us_release_includes_version_matched_cosmetics() {
    let cat = catalog::parse(BUNDLED_CATALOG).unwrap();
    let rules = &cat.get(tou_cosmetics::PACKAGE_ID).unwrap().asset_rules;
    let http = resolver::UreqHttp::new(None);
    let plugin = resolver::resolve_tag(&http, tou_cosmetics::PACKAGE_ID, "1.7.3", rules, "x86")
        .expect("resolve the release with the legacy hats pair");
    assert_eq!(plugin.version, "1.7.3");
    assert_eq!(plugin.asset_name, "TownOfUsMira.dll");

    let release = resolver::fetch_release_by_tag(&http, tou_cosmetics::PACKAGE_ID, &plugin.version)
        .expect("resolve the exact selected Town of Us release");
    let asset = tou_cosmetics::select_release_asset(&release, "x86", Store::Steam, Runtime::Native)
        .unwrap()
        .expect("select the matching Steam cosmetics pack");
    let pack = resolver::resolved_asset(&http, &release, asset)
        .expect("resolve the selected pack's download metadata");
    assert_eq!(pack.version, plugin.version);
    assert!(pack.asset_name.to_ascii_lowercase().contains("x86"));
    assert!(pack.asset_name.to_ascii_lowercase().contains("steam"));

    let bytes = resolver::download_resolved(&http, &pack).expect("download verified release pack");
    let cosmetics = tou_cosmetics::extract_release_pack(&bytes, &plugin.version, &pack.asset_name)
        .expect("extract Town of Us cosmetics");
    assert!(cosmetics.bundle.starts_with(b"UnityFS\0"));
    assert!(cosmetics.catalog.starts_with(b"{"));
    println!(
        "{} -> {} (bundle {} bytes, catalog {} bytes)",
        plugin.version,
        pack.asset_name,
        cosmetics.bundle.len(),
        cosmetics.catalog.len()
    );
}

#[test]
#[ignore]
fn live_selected_town_of_us_bundle_supplies_matching_plugins() {
    let http = resolver::UreqHttp::new(None);
    let release = match std::env::var("TOU_VERSION") {
        Ok(tag) => resolver::fetch_release_by_tag(&http, tou_cosmetics::PACKAGE_ID, &tag),
        Err(std::env::VarError::NotPresent) => {
            resolver::fetch_latest_release(&http, tou_cosmetics::PACKAGE_ID)
        }
        Err(error) => panic!("invalid TOU_VERSION: {error}"),
    }
    .expect("resolve the selected Town of Us release");
    check_x64_tou_bundle(&http, &release);
}

#[test]
#[ignore]
fn live_legacy_town_of_us_x64_bundle_supplies_matching_plugins() {
    let http = resolver::UreqHttp::new(None);
    let release =
        resolver::fetch_release_by_tag(&http, tou_cosmetics::PACKAGE_ID, "1.7.3").unwrap();
    assert_eq!(release.tag, "1.7.3");
    check_x64_tou_bundle(&http, &release);
}

#[test]
#[ignore]
fn live_beta_town_of_us_x64_bundle_supplies_matching_plugins() {
    let http = resolver::UreqHttp::new(None);
    let release =
        resolver::fetch_release_by_tag(&http, tou_cosmetics::PACKAGE_ID, "1.7.9-beta2").unwrap();
    assert_eq!(release.tag, "1.7.9-beta2");
    check_x64_tou_bundle(&http, &release);
}

fn check_x64_tou_bundle(http: &dyn Http, release: &resolver::Release) {
    let asset = tou_cosmetics::select_release_asset(release, "x64", Store::Epic, Runtime::Native)
        .unwrap()
        .expect("select the matching x64 Epic pack");
    let pack = resolver::resolved_asset(http, release, asset).unwrap();
    assert_eq!(pack.version, release.tag);
    match pack.version.as_str() {
        "1.7.3" => assert_eq!(pack.asset_name, "TouMira.v1.7.3-x64-epic-msstore.zip"),
        "1.7.9-beta2" => assert_eq!(
            pack.asset_name,
            "TouMira.v1.7.9-beta2-x64-Steam-Epic-MsStore.zip"
        ),
        "1.8.0" => assert_eq!(pack.asset_name, "TouMira-x64-Release.zip"),
        _ => assert!(
            pack.asset_name == "TouMira-x64-Release.zip"
                || pack
                    .asset_name
                    .to_ascii_lowercase()
                    .ends_with("epic-msstore.zip")
        ),
    }
    println!(
        "{} -> {} ({} bytes)",
        pack.version, pack.asset_name, pack.size
    );
    let bytes = resolver::download_resolved(http, &pack).unwrap();
    let temporary = tempfile::tempdir().unwrap();
    let game = temporary.path().join("game");
    std::fs::create_dir(&game).unwrap();
    let installed =
        profile::install_tou_bundle_zip_bytes(temporary.path(), "crew", &bytes).unwrap();
    assert_eq!(installed, "TownOfUsMira.dll");
    assert!(profile::tou_bundle_matches_archive(temporary.path(), "crew", &bytes).unwrap());
    loader::install_tou_package(&bytes, &game, "ab", "be.753+0d275a4", Runtime::Native).unwrap();
    assert!(loader::has_loader(&game));
    assert!(loader::tou_package_is_current(&game, "ab").unwrap());
    let plugins = game.join("BepInEx/plugins");
    for dll in [
        "TownOfUsMira.dll",
        "Reactor.dll",
        "MiraAPI.dll",
        "Mini.RegionInstall.dll",
    ] {
        assert!(std::fs::metadata(plugins.join(dll)).unwrap().len() > 0);
    }
    let current = pack.asset_name == "TouMira-x64-Release.zip";
    if current || pack.asset_name.to_ascii_lowercase().contains("x64-steam") {
        for dll in ["CorsacCosmetics.dll", "AchievementsAPI.dll"] {
            assert!(std::fs::metadata(plugins.join(dll)).unwrap().len() > 0);
        }
        if current || pack.version == "1.7.9-beta2" {
            assert!(game
                .join("BepInEx/patchers/Il2CppInteropGcFix.dll")
                .is_file());
            let bundles = if current {
                assert!(game
                    .join("BepInEx/patchers/ThetaHalo.SplashScreen/SplashScreen.PatcherPlugin.dll")
                    .is_file());
                game.join("CorsacCosmetics/Bundles")
            } else {
                game.join("CorsacCosmetics/Bundles/Bundles")
            };
            assert!(bundles.join("TownOfUs.Tori.ccb").is_file());
            if !current {
                assert!(bundles.join("TownOfUs.15Streamers.ccb").is_file());
            }
            let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
            let mut expected = [0u8; 16 * 1024];
            let mut actual = [0u8; 16 * 1024];
            let mut count = 0;
            for index in 0..archive.len() {
                let mut entry = archive.by_index(index).unwrap();
                let path = entry.name().unwrap();
                if !path.ends_with(".ccb") {
                    continue;
                }
                let name = Path::new(path.as_ref()).file_name().unwrap();
                let mut installed = std::fs::File::open(bundles.join(name)).unwrap();
                assert!(entry.size() > 0);
                assert_eq!(entry.size(), installed.metadata().unwrap().len());
                loop {
                    let n = entry.read(&mut expected).unwrap();
                    if n == 0 {
                        break;
                    }
                    installed.read_exact(&mut actual[..n]).unwrap();
                    assert!(
                        expected[..n] == actual[..n],
                        "cosmetic differs: {}",
                        entry.name().unwrap()
                    );
                }
                assert_eq!(installed.read(&mut actual).unwrap(), 0);
                count += 1;
            }
            assert_eq!(std::fs::read_dir(bundles).unwrap().count(), count);
        }
    } else {
        let cosmetics =
            tou_cosmetics::extract_release_pack(&bytes, &pack.version, &pack.asset_name).unwrap();
        assert_eq!(
            std::fs::read(plugins.join("touhats.bundle")).unwrap(),
            cosmetics.bundle
        );
        assert_eq!(
            std::fs::read(plugins.join("touhats.catalog")).unwrap(),
            cosmetics.catalog
        );
    }
}

#[test]
#[ignore]
fn live_catalog_release_constraints_and_desktop_files() {
    let http = resolver::UreqHttp::new(None);
    let cat = catalog::parse(BUNDLED_CATALOG).unwrap();
    for (id, dll) in [
        ("All-Of-Us-Mods/MiraAPI", "MiraAPI.dll"),
        ("TheOtherRolesAU/TheOtherRoles", "TheOtherRoles.dll"),
        ("DigiWorm0/LevelImposter", "LevelImposter.dll"),
    ] {
        let entry = cat.get(id).unwrap();
        let repo = entry.repo.as_deref().unwrap();
        let resolved = resolver::resolve_latest(&http, repo, &entry.asset_rules, "x64").unwrap();
        assert_eq!(resolved.asset_name, dll);
        println!(
            "{repo} {} -> {dll} ({} bytes)",
            resolved.version, resolved.size
        );
    }
    let plan = deps::resolve(&cat, &["TheOtherRolesAU/TheOtherRoles".into()]).unwrap();
    let reactor = cat.get("NuclearPowered/Reactor").unwrap();
    let requirements = &plan.requirements[&reactor.id];
    let tag = resolver::fetch_release_tags(&http, &reactor.id, 20)
        .unwrap()
        .into_iter()
        .find(|tag| version::satisfies_all(tag, requirements))
        .expect("a supported Reactor release for The Other Roles");
    let resolved =
        resolver::resolve_tag(&http, &reactor.id, &tag, &reactor.asset_rules, "x86").unwrap();
    assert_eq!(resolved.version, tag);
    assert!(version::satisfies_all(&tag, &["<=2.4.0".into()]));
    assert_eq!(resolved.asset_name, "Reactor.dll");
    println!("The Other Roles dependency -> Reactor {tag}");
}

#[test]
#[ignore]
fn live_end_to_end_reactor_install() {
    let cat = catalog::parse(BUNDLED_CATALOG).unwrap();
    let rules = &cat.get("NuclearPowered/Reactor").unwrap().asset_rules;
    let http = resolver::UreqHttp::new(None);
    let resolved = resolver::resolve_latest(&http, "NuclearPowered/Reactor", rules, "x86")
        .expect("resolve Reactor latest");
    println!(
        "resolved: {} {} ({} bytes) -> {}",
        resolved.asset_name, resolved.version, resolved.size, resolved.url
    );
    assert_eq!(resolved.asset_name, "Reactor.dll");

    // 2. Download the real asset bytes.
    let bytes = resolver::download_resolved(&http, &resolved).expect("download verified asset");
    assert!(!bytes.is_empty(), "downloaded asset should not be empty");
    println!("downloaded {} bytes", bytes.len());

    // 3. Install the bare DLL into a temp profile.
    assert!(
        resolved.asset_name.to_ascii_lowercase().ends_with(".dll"),
        "mod resolution must never select an archive"
    );
    let tmp = tempfile::tempdir().unwrap();
    let profiles_root = tmp.path();
    let dest =
        profile::install_plugin_bytes(profiles_root, "live", &resolved.asset_name, &bytes).unwrap();
    assert!(dest.exists(), "installed plugin should exist");
    assert!(std::fs::metadata(&dest).unwrap().len() > 0);
    println!("installed plugin at {}", dest.display());

    // 4. Persist a profile record and build the launch spec.
    let store = profile::ProfileStore::new(profiles_root);
    store
        .save(&profile::ProfileRecord {
            id: "live".into(),
            name: "Live test".into(),
            crew_color: "#5be3b0".into(),
            game_build: None,
            game_instance_id: None,
            mods: vec![profile::InstalledMod {
                package_id: "NuclearPowered/Reactor".into(),
                name: "Reactor".into(),
                repo: Some("NuclearPowered/Reactor".into()),
                version: resolved.version.clone(),
                versions: vec![resolved.version.clone()],
                enabled: true,
                source: perfect_sync_core::types::ModSource::Github,
                tags: vec![perfect_sync_core::types::ModTag::Library],
                managed: true,
                personal: false,
                update: None,
                update_asset: None,
                plugin_sha256: None,
                file: Some("Reactor.dll".into()),
                asset: Some("Reactor.dll".into()),
            }],
            levelimposter_maps: Vec::new(),
        })
        .unwrap();
    assert!(store.load("live").unwrap().is_some());

    let game = Path::new("C:/Games/Among Us");
    let spec = perfect_sync_core::compat::build_launch_spec(
        game,
        &perfect_sync_core::compat::resolve(game),
    );
    assert!(spec.program.ends_with("Among Us.exe"));
    println!("launch: {:?}", spec.program);
}

#[test]
#[ignore]
fn live_end_to_end_catalog_zip_install() {
    let catalog = catalog::parse(BUNDLED_CATALOG).unwrap();
    let entry = catalog
        .get("TheOtherRolesAU/TheOtherRoles")
        .expect("The Other Roles catalog entry");
    let mut archive_rules = entry.asset_rules.clone();
    archive_rules.dll_name = None;
    let http = resolver::UreqHttp::new(None);
    let resolved = resolver::resolve_latest(
        &http,
        entry.repo.as_deref().unwrap_or(&entry.id),
        &archive_rules,
        "x86",
    )
    .expect("resolve latest catalog ZIP");
    assert!(resolved.asset_name.to_ascii_lowercase().ends_with(".zip"));

    let bytes = resolver::download_resolved(&http, &resolved).expect("download verified ZIP");
    let temporary = tempfile::tempdir().unwrap();
    let dll_name = entry
        .asset_rules
        .dll_name
        .as_deref()
        .expect("declared plugin DLL");
    let installed =
        profile::install_plugin_zip_bytes(temporary.path(), "archive", dll_name, &bytes)
            .expect("extract only the declared plugin DLL");
    assert_eq!(
        installed.file_name().and_then(|name| name.to_str()),
        Some(dll_name)
    );
    assert!(std::fs::metadata(&installed).unwrap().len() > 0);
    println!(
        "resolved {} {} and installed {}",
        resolved.asset_name,
        resolved.version,
        installed.display()
    );
}
