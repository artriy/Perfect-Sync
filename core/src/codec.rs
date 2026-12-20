use crate::types::{LobbyManifest, ManifestValidationError};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use flate2::bufread::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use std::io::{Read, Write};

const PREFIX: &str = "PERFECT-";
const MAX_CODE_LEN: usize = 64 * 1024;
const MAX_DECOMPRESSED: usize = 1024 * 1024;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CodecError {
    #[error("missing PERFECT- prefix")]
    BadPrefix,
    #[error("malformed code")]
    Malformed,
    #[error("malformed lobby manifest: {0}")]
    MalformedManifest(&'static str),
    #[error("checksum mismatch")]
    BadChecksum,
    #[error("unsupported lobby schema version {0}")]
    UnsupportedVersion(u8),
    #[error("unsupported lobby feature: {0}")]
    UnsupportedFeature(&'static str),
    #[error("{field} exceeds the limit of {limit} bytes/items")]
    ExcessiveInput { field: &'static str, limit: usize },
}

impl From<ManifestValidationError> for CodecError {
    fn from(error: ManifestValidationError) -> Self {
        match error {
            ManifestValidationError::Malformed(reason) => Self::MalformedManifest(reason),
            ManifestValidationError::UnsupportedVersion(version) => {
                Self::UnsupportedVersion(version)
            }
            ManifestValidationError::UnsupportedFeature(feature) => {
                Self::UnsupportedFeature(feature)
            }
            ManifestValidationError::ExcessiveInput { field, limit } => {
                Self::ExcessiveInput { field, limit }
            }
        }
    }
}

pub fn encode(m: &LobbyManifest) -> Result<String, CodecError> {
    m.validate()?;
    let code = encode_unchecked(m);
    check_code_length(&code)?;
    Ok(code)
}

fn encode_unchecked(m: &LobbyManifest) -> String {
    let json = serde_json::to_vec(m).expect("manifest serializes");
    code_from_gzip(&gzip(&json))
}

fn gzip(json: &[u8]) -> Vec<u8> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::best());
    enc.write_all(json).expect("gzip write");
    enc.finish().expect("gzip finish")
}

fn code_from_gzip(gz: &[u8]) -> String {
    let body = URL_SAFE_NO_PAD.encode(gz);
    let crc = crc32fast::hash(body.as_bytes()) & 0xffff;
    format!("{PREFIX}{body}.{crc:04x}")
}

fn check_code_length(code: &str) -> Result<(), CodecError> {
    if code.len() > MAX_CODE_LEN {
        return Err(CodecError::ExcessiveInput {
            field: "lobby code",
            limit: MAX_CODE_LEN,
        });
    }
    Ok(())
}

pub fn decode(code: &str) -> Result<LobbyManifest, CodecError> {
    check_code_length(code)?;
    let rest = code.strip_prefix(PREFIX).ok_or(CodecError::BadPrefix)?;
    let (body, crc_str) = rest.rsplit_once('.').ok_or(CodecError::Malformed)?;
    if crc_str.len() != 4 || !crc_str.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(CodecError::Malformed);
    }
    let want = u32::from_str_radix(crc_str, 16).map_err(|_| CodecError::Malformed)?;
    if crc32fast::hash(body.as_bytes()) & 0xffff != want {
        return Err(CodecError::BadChecksum);
    }
    let gz = URL_SAFE_NO_PAD
        .decode(body.as_bytes())
        .map_err(|_| CodecError::Malformed)?;
    let mut buf = Vec::new();
    let mut remaining = gz.as_slice();
    GzDecoder::new(&mut remaining)
        .take((MAX_DECOMPRESSED + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|_| CodecError::Malformed)?;
    if buf.len() > MAX_DECOMPRESSED {
        return Err(CodecError::ExcessiveInput {
            field: "decompressed lobby manifest",
            limit: MAX_DECOMPRESSED,
        });
    }
    if !remaining.is_empty() {
        return Err(CodecError::Malformed);
    }
    let manifest: LobbyManifest =
        serde_json::from_slice(&buf).map_err(|_| CodecError::Malformed)?;
    manifest.validate()?;
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolver::{fetch_release_by_tag, Http, ResolveError};
    use crate::types::{
        Arch, LoaderPins, ManifestMod, Platform, Store, MAX_ASSET_NAME_LEN, MAX_MANIFEST_MAPS,
        MAX_MANIFEST_MODS, MAX_MANIFEST_NAME_LEN, MAX_RELEASE_TAG_LEN, MAX_REPO_ID_LEN,
        MAX_VERSION_LEN,
    };
    use sha2::{Digest, Sha256};
    use std::cell::RefCell;

    fn sample() -> LobbyManifest {
        LobbyManifest {
            v: 1,
            name: Some("TownOfUs Night".into()),
            platform: None,
            game_build: Some("17.0.1".into()),
            mods: vec![ManifestMod {
                id: "AU-Avengers/TOU-Mira".into(),
                v: "1.6.3".into(),
                asset: None,
            }],
            levelimposter_maps: Vec::new(),
            loader: None,
        }
    }

    #[test]
    fn encode_rejects_invalid_manifest_before_serializing() {
        let mut invalid = sample();
        invalid.v = 99;
        assert_eq!(encode(&invalid), Err(CodecError::UnsupportedVersion(99)));
    }

    #[test]
    fn round_trip() {
        let code = encode_unchecked(&sample());
        assert!(code.starts_with("PERFECT-"));
        assert_eq!(decode(&code).unwrap(), sample());
    }

    #[test]
    fn existing_v1_code_preserves_releases_on_reexport() {
        let code = "PERFECT-H4sIAAAAAAAC_0WLTQuCMBiA_0q8Z33dFiV4M7oElYccHaKD4VoDt8Wm6yD-9yZIXZ-PEQIUNAHTaAEF1PZjqif3q7OSrx4SkJHvBtW1UdIcCdIItW09FLcR1IxLnpZBGCmcz-qKpyflmhiF-cAtrmFKlvIyPLRwUrSltkZyn_3A0jPCNkgpMvKf9kqqq3WaZEcRRHfQb-t74ZaDYI4Mpvv0BSvE0SvJAAAA.86b7";
        let manifest = decode(code).unwrap();
        assert_eq!(manifest.name.as_deref(), Some("TownOfUs Night"));
        assert_eq!(manifest.game_build.as_deref(), Some("17.0.1"));
        assert_eq!(
            manifest
                .mods
                .iter()
                .map(|m| (m.id.as_str(), m.v.as_str()))
                .collect::<Vec<_>>(),
            [
                ("AU-Avengers/TOU-Mira", "1.6.3"),
                ("SubmergedAmongUs/Submerged", "2025.11.20"),
                ("DigiWorm0/LevelImposter", "0.7.2"),
            ]
        );
        assert_eq!(decode(&encode(&manifest).unwrap()).unwrap(), manifest);
    }

    #[test]
    fn rejects_oversized_map_codes_before_sharing() {
        let mut manifest = sample();
        manifest.mods[0].id = "DigiWorm0/LevelImposter".into();
        manifest.levelimposter_maps = (0..MAX_MANIFEST_MAPS)
            .map(|index| {
                let mut id = format!("{:x}", Sha256::digest(index.to_le_bytes()));
                id.truncate(32);
                for offset in [20, 16, 12, 8] {
                    id.insert(offset, '-');
                }
                id
            })
            .collect();
        assert_eq!(
            encode(&manifest),
            Err(CodecError::ExcessiveInput {
                field: "lobby code",
                limit: MAX_CODE_LEN,
            })
        );
        manifest
            .levelimposter_maps
            .push("0ed1f569-eaf5-4ef6-b91c-f41ad78d4018".into());
        assert_eq!(
            encode(&manifest),
            Err(CodecError::ExcessiveInput {
                field: "LevelImposter map count",
                limit: MAX_MANIFEST_MAPS,
            })
        );
    }

    #[test]
    fn levelimposter_maps_round_trip_and_require_the_mod() {
        let map_id = "0ed1f569-eaf5-4ef6-b91c-f41ad78d4018";
        let mut manifest = sample();
        manifest.mods.push(ManifestMod {
            id: "DigiWorm0/LevelImposter".into(),
            v: "v0.21.2-beta".into(),
            asset: Some("LevelImposter.dll".into()),
        });
        manifest.levelimposter_maps.push(map_id.into());
        let code = encode(&manifest).unwrap();
        assert_eq!(decode(&code).unwrap(), manifest);

        let mut missing_mod = sample();
        missing_mod.levelimposter_maps.push(map_id.into());
        assert_eq!(
            encode(&missing_mod),
            Err(CodecError::MalformedManifest(
                "LevelImposter maps require the LevelImposter mod"
            ))
        );

        manifest
            .levelimposter_maps
            .push(map_id.to_ascii_uppercase());
        assert_eq!(
            encode(&manifest),
            Err(CodecError::MalformedManifest(
                "invalid or duplicate LevelImposter map id"
            ))
        );

        for invalid in [
            "0ed1f569-eaf5-4ef6-b91c-f41ad78d401g",
            "0ed1f569/eaf5-4ef6-b91c-f41ad78d4018",
            "0ed1f569-eaf5-4ef6-b91c-f41ad78d4018.lim2",
        ] {
            manifest.levelimposter_maps = vec![invalid.into()];
            assert_eq!(
                decode(&encode_unchecked(&manifest)),
                Err(CodecError::MalformedManifest(
                    "invalid or duplicate LevelImposter map id"
                ))
            );
        }
    }

    #[test]
    fn rejects_bad_prefix() {
        assert_eq!(decode("NOPE-abc.0000"), Err(CodecError::BadPrefix));
    }

    #[test]
    fn rejects_tampered_body() {
        let mut code = encode_unchecked(&sample());
        // flip a character in the body (before the '.')
        let dot = code.rfind('.').unwrap();
        let bytes = unsafe { code.as_bytes_mut() };
        bytes[dot - 1] = if bytes[dot - 1] == b'A' { b'B' } else { b'A' };
        assert_eq!(decode(&code), Err(CodecError::BadChecksum));
    }

    #[test]
    fn requires_exact_checksum_width_and_one_gzip_member() {
        let code = encode(&sample()).unwrap();
        let (prefix, crc) = code.rsplit_once('.').unwrap();
        assert_eq!(
            decode(&format!("{prefix}.0{crc}")),
            Err(CodecError::Malformed)
        );
        assert_eq!(
            decode(&format!("{prefix}.{}", crc.to_ascii_uppercase())),
            Ok(sample())
        );

        let mut members = gzip(br#"{"v":1,"mods":[]}"#);
        members.extend(gzip(br#"{"v":1,"name":"Other","mods":[]}"#));
        assert_eq!(
            decode(&code_from_gzip(&members)),
            Err(CodecError::Malformed)
        );
    }

    #[test]
    fn valid_checksum_does_not_allow_duplicate_or_private_fields() {
        for json in [
            r#"{"v":1,"mods":[],"mods":[]}"#,
            r#"{"v":1,"mods":[{"id":"Owner/Mod","v":"1","v":"2"}]}"#,
            r#"{"v":1,"mods":[{"id":"Owner/Mod","v":"1","file":"Local.dll"}]}"#,
            r#"{"v":1,"mods":[],"gameInstanceId":"private"}"#,
        ] {
            assert_eq!(
                decode(&code_from_gzip(&gzip(json.as_bytes()))),
                Err(CodecError::Malformed)
            );
        }
    }

    #[test]
    fn decompressed_limit_is_inclusive() {
        let mut json = serde_json::to_vec(&sample()).unwrap();
        json.resize(MAX_DECOMPRESSED, b' ');
        assert_eq!(decode(&code_from_gzip(&gzip(&json))), Ok(sample()));
        json.push(b' ');
        assert_eq!(
            decode(&code_from_gzip(&gzip(&json))),
            Err(CodecError::ExcessiveInput {
                field: "decompressed lobby manifest",
                limit: MAX_DECOMPRESSED,
            })
        );
    }

    #[test]
    fn rejects_decompression_bomb_as_excessive() {
        let mut m = sample();
        m.name = Some("a".repeat(2 * 1024 * 1024));
        let code = encode_unchecked(&m);
        assert_eq!(
            decode(&code),
            Err(CodecError::ExcessiveInput {
                field: "decompressed lobby manifest",
                limit: MAX_DECOMPRESSED,
            })
        );
    }

    #[test]
    fn rejects_overlong_code_as_excessive() {
        let code = "x".repeat(MAX_CODE_LEN + 1);
        assert_eq!(
            decode(&code),
            Err(CodecError::ExcessiveInput {
                field: "lobby code",
                limit: MAX_CODE_LEN,
            })
        );
    }

    #[test]
    fn rejects_unsupported_schema_versions() {
        for version in [0, 2] {
            let mut m = sample();
            m.v = version;
            assert_eq!(
                decode(&encode_unchecked(&m)),
                Err(CodecError::UnsupportedVersion(version))
            );
        }
    }

    #[test]
    fn rejects_unhonored_platform_and_loader_pins() {
        let mut platform = sample();
        platform.platform = Some(Platform {
            store: Store::Steam,
            arch: Arch::X64,
        });
        assert_eq!(
            decode(&encode_unchecked(&platform)),
            Err(CodecError::UnsupportedFeature("platform pin"))
        );

        for loader in [
            LoaderPins {
                bepinex: Some("1".repeat(MAX_VERSION_LEN)),
                reactor: None,
            },
            LoaderPins {
                bepinex: None,
                reactor: Some("1".repeat(MAX_VERSION_LEN)),
            },
        ] {
            let mut m = sample();
            m.loader = Some(loader);
            assert_eq!(
                decode(&encode_unchecked(&m)),
                Err(CodecError::UnsupportedFeature("loader pins"))
            );
        }
    }

    #[test]
    fn game_and_loader_versions_keep_restricted_grammar() {
        let mut game = sample();
        game.game_build = Some("release/1.0".into());
        assert!(matches!(
            decode(&encode_unchecked(&game)),
            Err(CodecError::MalformedManifest("invalid version"))
        ));

        for loader in [
            LoaderPins {
                bepinex: Some("release/1.0".into()),
                reactor: None,
            },
            LoaderPins {
                bepinex: None,
                reactor: Some("release/1.0".into()),
            },
        ] {
            let mut manifest = sample();
            manifest.loader = Some(loader);
            assert!(matches!(
                decode(&encode_unchecked(&manifest)),
                Err(CodecError::MalformedManifest("invalid version"))
            ));
        }
    }

    #[test]
    fn rejects_every_excessive_semantic_field() {
        let cases = [
            (
                {
                    let mut m = sample();
                    m.name = Some("n".repeat(MAX_MANIFEST_NAME_LEN + 1));
                    m
                },
                "manifest name",
                MAX_MANIFEST_NAME_LEN,
            ),
            (
                {
                    let mut m = sample();
                    m.game_build = Some("1".repeat(MAX_VERSION_LEN + 1));
                    m
                },
                "game build",
                MAX_VERSION_LEN,
            ),
            (
                {
                    let mut m = sample();
                    m.mods[0].id = format!("a/{}", "r".repeat(MAX_REPO_ID_LEN));
                    m
                },
                "mod repository identity",
                MAX_REPO_ID_LEN,
            ),
            (
                {
                    let mut m = sample();
                    m.mods[0].v = "1".repeat(MAX_RELEASE_TAG_LEN + 1);
                    m
                },
                "mod release tag",
                MAX_RELEASE_TAG_LEN,
            ),
            (
                {
                    let mut m = sample();
                    m.mods[0].asset = Some("a".repeat(MAX_ASSET_NAME_LEN + 1));
                    m
                },
                "asset name",
                MAX_ASSET_NAME_LEN,
            ),
            (
                {
                    let mut m = sample();
                    m.loader = Some(LoaderPins {
                        bepinex: Some("1".repeat(MAX_VERSION_LEN + 1)),
                        reactor: None,
                    });
                    m
                },
                "BepInEx version",
                MAX_VERSION_LEN,
            ),
            (
                {
                    let mut m = sample();
                    m.loader = Some(LoaderPins {
                        bepinex: None,
                        reactor: Some("1".repeat(MAX_VERSION_LEN + 1)),
                    });
                    m
                },
                "Reactor version",
                MAX_VERSION_LEN,
            ),
        ];
        for (manifest, field, limit) in cases {
            assert_eq!(
                decode(&encode_unchecked(&manifest)),
                Err(CodecError::ExcessiveInput { field, limit })
            );
        }

        let mut too_many = sample();
        too_many.mods = (0..=MAX_MANIFEST_MODS)
            .map(|i| ManifestMod {
                id: format!("Owner/Repo{i}"),
                v: "1".into(),
                asset: None,
            })
            .collect();
        assert_eq!(
            decode(&encode_unchecked(&too_many)),
            Err(CodecError::ExcessiveInput {
                field: "manifest mod count",
                limit: MAX_MANIFEST_MODS,
            })
        );
    }

    #[test]
    fn rejects_malformed_repositories_versions_assets_and_duplicates() {
        for id in [
            "",
            "owner",
            "owner/repo/extra",
            "../repo",
            "https://github.com/owner/repo",
            "-owner/repo",
            "owner/.",
            "owner/..",
            "owner/.git",
            "owner/.GIT",
            "owner/repo.git",
            "owner/repo.GIT",
            "owner/repo@tag",
            "owner/repo\n",
        ] {
            let mut m = sample();
            m.mods[0].id = id.into();
            assert!(
                matches!(
                    decode(&encode_unchecked(&m)),
                    Err(CodecError::MalformedManifest(_))
                ),
                "{id:?} must be rejected"
            );
        }

        for tag in ["", "release/\n1.0", "release/\u{7f}1.0"] {
            let mut m = sample();
            m.mods[0].v = tag.into();
            assert!(
                matches!(
                    decode(&encode_unchecked(&m)),
                    Err(CodecError::MalformedManifest(_))
                ),
                "{tag:?} must be rejected"
            );
        }

        for asset in [
            "",
            ".",
            "..",
            "../Mod.dll",
            r"folder\Mod.dll",
            "C:Mod.dll",
            "CON.dll",
            "Mod.dll.",
        ] {
            let mut m = sample();
            m.mods[0].asset = Some(asset.into());
            assert!(
                matches!(
                    decode(&encode_unchecked(&m)),
                    Err(CodecError::MalformedManifest(_))
                ),
                "{asset:?} must be rejected"
            );
        }

        let mut duplicate = sample();
        duplicate.mods.push(ManifestMod {
            id: "au-avengers/tou-mira".into(),
            v: "1.6.4".into(),
            asset: None,
        });
        assert!(matches!(
            decode(&encode_unchecked(&duplicate)),
            Err(CodecError::MalformedManifest(
                "duplicate mod repository identity"
            ))
        ));
    }

    #[test]
    fn slash_tag_and_leading_dot_repository_round_trip_and_resolve() {
        struct RecordingHttp {
            urls: RefCell<Vec<String>>,
        }

        impl Http for RecordingHttp {
            fn get_text(&self, url: &str) -> Result<String, ResolveError> {
                self.urls.borrow_mut().push(url.into());
                Ok(r#"{"tag_name":"release/1.0","assets":[]}"#.into())
            }

            fn get_bytes(&self, _url: &str) -> Result<Vec<u8>, ResolveError> {
                Ok(Vec::new())
            }
        }

        let mut manifest = sample();
        manifest.mods[0].id = "Owner/.github".into();
        manifest.mods[0].v = "release/1.0".into();
        manifest.mods[0].asset = Some("Mod.dll".into());

        let decoded = decode(&encode_unchecked(&manifest)).unwrap();
        assert_eq!(decoded, manifest);

        let http = RecordingHttp {
            urls: RefCell::new(Vec::new()),
        };
        let release = fetch_release_by_tag(&http, &decoded.mods[0].id, &decoded.mods[0].v).unwrap();
        assert_eq!(release.tag, "release/1.0");
        assert_eq!(
            http.urls.into_inner(),
            ["https://github.com/Owner/.github/releases/expanded_assets/release%2F1%2E0"]
        );
    }

    #[test]
    fn rejects_all_windows_device_asset_names() {
        for stem in [
            "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
            "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
            "COM¹", "COM²", "COM³", "LPT¹", "LPT²", "LPT³",
        ] {
            for asset in [stem.to_ascii_lowercase(), format!("{stem}.dll")] {
                let mut manifest = sample();
                manifest.mods[0].asset = Some(asset.clone());
                assert!(
                    matches!(
                        decode(&encode_unchecked(&manifest)),
                        Err(CodecError::MalformedManifest(_))
                    ),
                    "{asset:?} must be rejected"
                );
            }
        }
    }

    #[test]
    fn maximum_valid_manifest_round_trips() {
        let owner = "o".repeat(39);
        let release_tag = "1".repeat(MAX_RELEASE_TAG_LEN);
        let version = "1".repeat(MAX_VERSION_LEN);
        let asset = format!("{}.dll", "a".repeat(MAX_ASSET_NAME_LEN - 4));
        let mods = (0..MAX_MANIFEST_MODS)
            .map(|i| {
                let suffix = i.to_string();
                let repo = format!("R{}{}", "r".repeat(99 - suffix.len()), suffix);
                ManifestMod {
                    id: format!("{owner}/{repo}"),
                    v: release_tag.clone(),
                    asset: Some(asset.clone()),
                }
            })
            .collect();
        let manifest = LobbyManifest {
            v: 1,
            name: Some("n".repeat(MAX_MANIFEST_NAME_LEN)),
            platform: None,
            game_build: Some(version),
            mods,
            levelimposter_maps: Vec::new(),
            loader: None,
        };
        assert_eq!(decode(&encode(&manifest).unwrap()).unwrap(), manifest);
    }
}
