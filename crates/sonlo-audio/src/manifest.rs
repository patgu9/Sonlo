//! Device identity manifest loader supporting `mock-manifest` feature for driverless tests (TR11 / TR27).

use std::path::Path;
use thiserror::Error;

use sonlo_core::types::DeviceManifest;

#[derive(Debug, Error)]
pub enum ManifestError {
    #[error("failed to read device manifest at {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse device manifest JSON: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("invalid manifest: duplex fallback is forbidden by TR24")]
    DuplexFallbackForbidden,
    #[error("invalid manifest: {0}")]
    Invalid(String),
}

/// Returns the deterministic test fixture manifest when `mock-manifest` is enabled.
#[cfg(feature = "mock-manifest")]
pub fn mock_device_manifest() -> DeviceManifest {
    DeviceManifest {
        schema_version: 1,
        license: "GPL-3.0-only".into(),
        upstream_repo: "https://github.com/ExistentialAudio/BlackHole.git".into(),
        upstream_commit: "6008d295ff00c8b57412a23564619963f4ecbeac".into(),
        driver_version: "0.1.0-mock".into(),
        plugin_bundle_id: "dev.sonlo.virtualmic.driver".into(),
        driver_name: "SonloVirtualMic".into(),
        visible_device_name: "Sonlo Virtual Mic".into(),
        hidden_writer_name: "Sonlo Virtual Mic Writer".into(),
        main_device_uid: "SonloVirtualMic_UID".into(),
        mirror_device_uid: "SonloVirtualMic_2_UID".into(),
        box_uid: "SonloVirtualMic_UID".into(),
        model_uid: "SonloVirtualMic_ModelUID".into(),
        expected_visible_count: 1,
        channels: 2,
        isolation_mode: "visible_readonly_mic_plus_hidden_writer".into(),
        duplex_fallback_allowed: false,
        binary_sha256: "MOCK_MANIFEST_SHA256".into(),
    }
}

fn validate_manifest(manifest: &DeviceManifest) -> Result<(), ManifestError> {
    if manifest.duplex_fallback_allowed {
        return Err(ManifestError::DuplexFallbackForbidden);
    }
    if manifest.schema_version != 1 {
        return Err(ManifestError::Invalid(format!(
            "unsupported schema_version {} (expected 1)",
            manifest.schema_version
        )));
    }
    if manifest.channels == 0 {
        return Err(ManifestError::Invalid("channels must be > 0".into()));
    }
    if manifest.main_device_uid.trim().is_empty() || manifest.mirror_device_uid.trim().is_empty() {
        return Err(ManifestError::Invalid(
            "main_device_uid and mirror_device_uid must be non-empty".into(),
        ));
    }
    if manifest.main_device_uid == manifest.mirror_device_uid {
        return Err(ManifestError::Invalid(
            "main_device_uid and mirror_device_uid must be distinct".into(),
        ));
    }
    if manifest.visible_device_name.trim().is_empty()
        || manifest.hidden_writer_name.trim().is_empty()
    {
        return Err(ManifestError::Invalid(
            "visible_device_name and hidden_writer_name must be non-empty".into(),
        ));
    }
    if manifest.visible_device_name == manifest.hidden_writer_name {
        return Err(ManifestError::Invalid(
            "visible_device_name and hidden_writer_name must be distinct".into(),
        ));
    }
    Ok(())
}

/// Loads `DeviceManifest` from a specific JSON path and validates TR24 constraints.
pub fn load_device_manifest_from_path(
    path: impl AsRef<Path>,
) -> Result<DeviceManifest, ManifestError> {
    let path_ref = path.as_ref();
    let content = std::fs::read_to_string(path_ref).map_err(|source| ManifestError::Io {
        path: path_ref.display().to_string(),
        source,
    })?;
    let manifest: DeviceManifest = serde_json::from_str(&content).map_err(|err| {
        if err.to_string().contains("duplex fallback is forbidden") {
            ManifestError::DuplexFallbackForbidden
        } else {
            ManifestError::Parse(err)
        }
    })?;
    validate_manifest(&manifest)?;
    Ok(manifest)
}

/// Loads the active `DeviceManifest`:
/// - When `mock-manifest` feature is enabled: returns deterministic test fixture.
/// - Otherwise: checks `SONLO_DEVICE_MANIFEST_PATH`, then executable-relative OS manifest paths,
///   then the `CARGO_MANIFEST_DIR` development fallback.
pub fn load_device_manifest() -> Result<DeviceManifest, ManifestError> {
    #[cfg(feature = "mock-manifest")]
    {
        let manifest = mock_device_manifest();
        validate_manifest(&manifest)?;
        Ok(manifest)
    }
    #[cfg(not(feature = "mock-manifest"))]
    {
        if let Some(env_path) = std::env::var_os("SONLO_DEVICE_MANIFEST_PATH") {
            if !env_path.is_empty() {
                return load_device_manifest_from_path(env_path);
            }
        }
        let rel_paths = crate::platform::default_manifest_relative_paths();
        if let Ok(exe_path) = std::env::current_exe() {
            if let Some(exe_dir) = exe_path.parent() {
                for rel in rel_paths {
                    let exe_rel = exe_dir.join(rel);
                    if exe_rel.is_file() {
                        return load_device_manifest_from_path(exe_rel);
                    }
                }
            }
        }
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        for rel in rel_paths {
            let dev_path = manifest_dir.join("../..").join(rel);
            if dev_path.is_file() {
                return load_device_manifest_from_path(dev_path);
            }
        }
        let primary = rel_paths
            .first()
            .copied()
            .unwrap_or("drivers/macos-blackhole/generated/device-manifest.json");
        load_device_manifest_from_path(manifest_dir.join("../..").join(primary))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest_json(duplex_fallback_allowed: bool) -> String {
        serde_json::json!({
            "schema_version": 1,
            "license": "GPL-3.0-only",
            "upstream_repo": "https://github.com/ExistentialAudio/BlackHole.git",
            "upstream_commit": "6008d295ff00c8b57412a23564619963f4ecbeac",
            "driver_version": "0.1.0",
            "plugin_bundle_id": "dev.sonlo.virtualmic.driver",
            "driver_name": "SonloVirtualMic",
            "visible_device_name": "Sonlo Virtual Mic",
            "hidden_writer_name": "Sonlo Virtual Mic Writer",
            "main_device_uid": "SonloVirtualMic_UID",
            "mirror_device_uid": "SonloVirtualMic_2_UID",
            "box_uid": "SonloVirtualMic_UID",
            "model_uid": "SonloVirtualMic_ModelUID",
            "expected_visible_count": 1,
            "channels": 2,
            "isolation_mode": "visible_readonly_mic_plus_hidden_writer",
            "duplex_fallback_allowed": duplex_fallback_allowed,
            "binary_sha256": "TEST_SHA256"
        })
        .to_string()
    }

    struct TempDirGuard(std::path::PathBuf);

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// [TC-AUD-003] [TR24] [TR27]
    #[test]
    fn manifest_loader_enforces_tr24_duplex_ban_and_reports_io_or_parse_errors() {
        let dir = TempDirGuard(
            std::env::temp_dir().join(format!("sonlo_manifest_l0_{}", std::process::id())),
        );
        let _ = std::fs::create_dir_all(&dir.0);

        let ok_path = dir.0.join("valid.json");
        std::fs::write(&ok_path, sample_manifest_json(false)).unwrap();
        let loaded = load_device_manifest_from_path(&ok_path).expect("valid manifest loads");
        assert!(!loaded.duplex_fallback_allowed);
        assert_eq!(loaded.plugin_bundle_id, "dev.sonlo.virtualmic.driver");

        let duplex_path = dir.0.join("duplex.json");
        std::fs::write(&duplex_path, sample_manifest_json(true)).unwrap();
        let err = load_device_manifest_from_path(&duplex_path)
            .expect_err("duplex_fallback_allowed=true must be rejected");
        assert!(matches!(err, ManifestError::DuplexFallbackForbidden));

        let bad_json_path = dir.0.join("bad.json");
        std::fs::write(&bad_json_path, "{ not json").unwrap();
        let err = load_device_manifest_from_path(&bad_json_path).expect_err("invalid JSON fails");
        assert!(matches!(err, ManifestError::Parse(_)));

        let missing_path = dir.0.join("does_not_exist.json");
        let err = load_device_manifest_from_path(&missing_path).expect_err("missing file fails");
        assert!(matches!(err, ManifestError::Io { .. }));
    }

    /// [TC-AUD-013] [TR24]
    #[test]
    fn device_manifest_serde_deserializer_rejects_duplex_fallback_directly() {
        let err = serde_json::from_str::<DeviceManifest>(&sample_manifest_json(true))
            .expect_err("direct serde deserialization must reject duplex_fallback_allowed=true");
        assert!(err.to_string().contains("duplex fallback is forbidden"));
    }

    /// [TC-AUD-025] [TR24] [TR27]
    #[test]
    fn manifest_loader_validates_schema_channels_and_distinct_non_empty_identities() {
        let dir = TempDirGuard(
            std::env::temp_dir().join(format!("sonlo_manifest_val_l0_{}", std::process::id())),
        );
        let _ = std::fs::create_dir_all(&dir.0);

        let base: serde_json::Value = serde_json::from_str(&sample_manifest_json(false)).unwrap();
        let cases = [
            ("bad_schema", "schema_version", serde_json::json!(2)),
            ("zero_channels", "channels", serde_json::json!(0)),
            ("empty_uid", "main_device_uid", serde_json::json!("  ")),
            (
                "duplicate_uid",
                "mirror_device_uid",
                serde_json::json!("SonloVirtualMic_UID"),
            ),
            (
                "duplicate_name",
                "hidden_writer_name",
                serde_json::json!("Sonlo Virtual Mic"),
            ),
        ];

        for (name, field, bad_val) in cases {
            let mut mutated = base.clone();
            mutated[field] = bad_val;
            let path = dir.0.join(format!("{name}.json"));
            std::fs::write(&path, mutated.to_string()).unwrap();
            let err = load_device_manifest_from_path(&path)
                .expect_err(&format!("{name} must be rejected"));
            assert!(
                matches!(err, ManifestError::Invalid(_)),
                "expected ManifestError::Invalid for {name}, got {err:?}"
            );
        }
    }
}
