//! The settings panel's read and write of `core_settings.json`, which Rust owns.

use crate::config::Config;
use crate::state::{Core, apply_artist_image_settings, core_handle, storage_path};

/// Serializes the initialized core's current settings as MessagePack (named
/// maps, the on-disk settable fields; `storage_path` is skipped).
///
/// `None` if not initialized. The settings panel reads this to populate its
/// controls - Rust owns the read. MessagePack (not JSON) so the host needs no
/// JSON dependency; the on-disk `core_settings.json` stays human-readable JSON
/// separately.
pub fn read_settings_bytes() -> Option<Vec<u8>> {
    let core = core_handle()?;
    let config = Config {
        party_mode_enabled: core.party_mode.is_enabled(),
        artist_images_enabled: core.cover_store.artists().is_enabled(),
        ..core.config.clone()
    };
    // Named maps so the C# contractless resolver reads by property name.
    rmp_serde::to_vec_named(&config).ok()
}

/// Switches Party Mode now and persists the choice for the next start.
///
/// Live, unlike the rest of the settings: clients are told their new
/// permissions the moment it changes, not after the host re-inits.
///
/// # Errors
/// The core is not initialized, or the setting could not be written.
pub fn set_party_mode(enabled: bool) -> Result<(), String> {
    let core = core_handle().ok_or("core not initialized")?;
    core.party_mode.set_enabled(enabled);
    write_settings_patch(&serde_json::json!({ "party_mode_enabled": enabled }))
}

/// Persists `patch` over the saved settings; the keys it names win, the rest keep their value.
///
/// # Errors
/// As [`write_settings_bytes`].
pub fn write_settings_patch(patch: &serde_json::Value) -> Result<(), String> {
    write_settings_bytes(&rmp_serde::to_vec_named(patch).map_err(|e| e.to_string())?)
}

/// Validates and persists new settings (MessagePack from the host) to
/// `core_settings.json` in the core's storage dir - Rust owns the write.
///
/// The file stays JSON on disk; only the transport is MessagePack. The host
/// re-inits to apply; artist picture downloads alone switch here, live. A **merge**:
/// the panel knows only a subset of [`Config`], so deserializing into a fresh
/// one would reset every field it omits and wipe the Rust-only settings.
///
/// # Errors
/// The payload failed to parse, failed validation, or could not be written.
pub fn write_settings_bytes(bytes: &[u8]) -> Result<(), String> {
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let storage = storage_path().ok_or("core not initialized")?;
    let patch: serde_json::Value =
        rmp_serde::from_slice(bytes).map_err(|e| format!("invalid settings msgpack: {e}"))?;
    let _writing = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let mut config = merge_settings(Config::load(&storage), &patch)?;
    config.validate()?;
    config.storage_path = storage.clone();
    let pretty = serde_json::to_string_pretty(&config).map_err(|e| e.to_string())?;
    let path = std::path::Path::new(&storage).join("core_settings.json");
    crate::config::write_atomic(&path, pretty.as_bytes())
        .map_err(|e| format!("write settings: {e}"))?;
    if let Some(core) = core_handle() {
        apply_live_settings(&core, &config);
    }
    Ok(())
}

/// Applies the saved settings that take effect without a re-init.
fn apply_live_settings(core: &Core, config: &Config) {
    apply_artist_image_settings(core.cover_store.artists(), config);
}

/// Applies the host's settings payload over `base`, field by field.
///
/// Going through `serde_json::Value` keeps this free of a hand-maintained list
/// of settable fields: whatever keys the payload carries win, everything else
/// keeps its on-disk value. Keys the core does not know are dropped (`base` is
/// re-serialized from a typed `Config`, so a stale key like the pre-`log_level`
/// `debug` bool is not resurrected). The payload must be a map.
fn merge_settings(base: Config, patch: &serde_json::Value) -> Result<Config, String> {
    let patch = patch
        .as_object()
        .ok_or("invalid settings payload: expected a map")?;
    let mut merged = serde_json::to_value(&base).map_err(|e| e.to_string())?;
    let object = merged
        .as_object_mut()
        .expect("Config serializes to a JSON object");
    for (key, value) in patch {
        object.insert(key.clone(), value.clone());
    }
    serde_json::from_value(merged).map_err(|e| format!("invalid settings payload: {e}"))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn playing_tico() -> Arc<Core> {
        let providers = crate::providers::MockProviders {
            track_info: crate::protocol::messages::TrackInfo {
                artist: "Tico".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        Arc::new(Core::new(Arc::new(providers), Config::for_test(0)))
    }

    #[test]
    fn saving_settings_switches_artist_pictures_without_a_reload() {
        let core = playing_tico();
        let images = core.cover_store.artists();
        let on = Config {
            artist_images_enabled: true,
            ..Config::for_test(0)
        };
        apply_live_settings(&core, &on);
        assert!(images.is_enabled());
        assert_eq!(
            images.next_queued(),
            None,
            "the playing artist is not asked for"
        );

        images.request("Someone");
        apply_live_settings(&core, &Config::for_test(0));
        assert!(!images.is_enabled());
        assert_eq!(
            images.next_queued(),
            None,
            "turning it off drops what waits"
        );
    }

    #[test]
    fn merge_applies_only_the_keys_the_payload_carries() {
        let base = Config {
            port: 3000,
            tcp_keepalive_secs: 99,
            allowed_addresses: vec!["10.0.0.1".to_string()],
            ..Config::default()
        };
        let merged = merge_settings(
            base,
            &serde_json::json!({"port": 7000, "allowed_addresses": ["10.0.0.2"]}),
        )
        .unwrap();
        assert_eq!(merged.port, 7000);
        assert_eq!(merged.allowed_addresses, vec!["10.0.0.2"]); // lists replace
        assert_eq!(merged.tcp_keepalive_secs, 99); // absent key untouched
    }

    #[test]
    fn merge_rejects_a_non_map_payload_and_bad_field_types() {
        assert!(merge_settings(Config::default(), &serde_json::json!([1, 2])).is_err());
        assert!(
            merge_settings(
                Config::default(),
                &serde_json::json!({"port": "not a number"})
            )
            .is_err()
        );
    }

    #[test]
    fn merge_drops_keys_the_core_does_not_know() {
        // `debug` is the stale pre-`log_level` key: unknown on both sides.
        let merged = merge_settings(
            Config::default(),
            &serde_json::json!({"debug": true, "port": 4000}),
        )
        .unwrap();
        assert_eq!(merged.port, 4000);
        let json = serde_json::to_string(&merged).unwrap();
        assert!(!json.contains("debug"));
    }
}
