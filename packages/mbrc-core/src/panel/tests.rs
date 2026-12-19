use std::sync::Arc;

use super::settings::{read_settings_bytes, set_party_mode, write_settings_bytes};
use super::*;
use crate::config::Config;
use crate::ffi::types::NotificationType;
use crate::providers::NullProviders;
use crate::state::{handle_notification, initialize, shutdown};

#[test]
fn settings_and_host_queries_round_trip_through_state() {
    let dir = crate::test_dir::TestDir::new("settings-state-test");

    let config = Config {
        port: 4321,
        storage_path: dir.to_string_lossy().into_owned(),
        ..Config::default()
    };

    let _ = shutdown(); // ensure a clean slate (this is the only STATE test)
    assert_eq!(initialize(Arc::new(NullProviders), config), MbrcResult::Ok);

    a_read_reflects_the_in_memory_config();
    a_valid_write_persists_as_json(&dir);
    an_invalid_port_is_refused();
    let path = dir.join("core_settings.json");
    let original = std::fs::read(&path).unwrap();
    let invalid = serde_json::json!({"bind_address":"192.168.1.1:3000"});
    assert!(
        settings::write_settings_patch(&invalid)
            .unwrap_err()
            .contains("bind_address")
    );
    assert_eq!(std::fs::read(path).unwrap(), original);
    a_panel_payload_leaves_unknown_fields_alone(&dir);
    an_empty_blocked_log_queries_as_an_empty_array();
    listening_addresses_reports_the_port_the_core_is_bound_to();
    party_mode_switches_live_and_is_remembered(&dir);
    the_restart_status_compares_the_saved_settings_with_the_running_ones();
    the_party_mode_panel_round_trips_through_host_calls();
    the_power_list_round_trips_through_host_calls();

    shutdown_releases_the_core_after_queued_notifications();
}

/// A reload opens the same `mbrc.redb`, so nothing may still hold the old core.
fn shutdown_releases_the_core_after_queued_notifications() {
    let core = Arc::downgrade(&core_handle().expect("initialized"));
    for kind in [
        NotificationType::TrackChanged,
        NotificationType::PlayStateChanged,
    ] {
        assert_eq!(handle_notification(kind, None), MbrcResult::Ok);
    }
    assert_eq!(shutdown(), MbrcResult::Ok);
    assert!(core.upgrade().is_none(), "the old core is still alive");
    assert_eq!(
        handle_notification(NotificationType::TrackChanged, None),
        MbrcResult::NotInitialized
    );
}

fn a_read_reflects_the_in_memory_config() {
    let bytes = read_settings_bytes().expect("read settings");
    let echoed: Config = rmp_serde::from_slice(&bytes).unwrap();
    assert_eq!(echoed.port, 4321);
    assert_eq!(
        echoed.storage_path, "",
        "storage_path is skipped, not exposed"
    );
}

/// MessagePack in, JSON on disk.
fn a_valid_write_persists_as_json(dir: &std::path::Path) {
    let update = Config {
        port: 5555,
        filter_mode: crate::config::FilterMode::Specific,
        allowed_addresses: vec!["10.0.0.0/8".to_string()],
        ..Config::default()
    };
    write_settings_bytes(&rmp_serde::to_vec_named(&update).unwrap()).expect("write settings");
    let on_disk = std::fs::read_to_string(dir.join("core_settings.json")).unwrap();
    assert!(on_disk.contains("5555"));
    assert!(on_disk.contains("10.0.0.0/8"));
}

fn an_invalid_port_is_refused() {
    let bad = rmp_serde::to_vec_named(&Config {
        port: 0,
        ..Config::default()
    })
    .unwrap();
    assert!(write_settings_bytes(&bad).is_err());
}

/// The C# `CoreSettings` DTO carries 8 of [`Config`]'s fields, so saving from
/// the panel must leave every field it does not know about alone.
fn a_panel_payload_leaves_unknown_fields_alone(dir: &std::path::Path) {
    std::fs::write(
        dir.join("core_settings.json"),
        r#"{"port":3000,"bind_address":"127.0.0.1","tcp_keepalive_secs":99}"#,
    )
    .unwrap();
    let panel = serde_json::json!({
        "port": 6001,
        "filter_mode": "all",
        "base_ip": "",
        "last_octet_max": 254,
        "allowed_addresses": [],
        "search_source": 1,
        "update_firewall": false,
        "log_level": "debug",
    });
    write_settings_bytes(&rmp_serde::to_vec_named(&panel).unwrap()).expect("panel write");
    let saved: Config =
        serde_json::from_str(&std::fs::read_to_string(dir.join("core_settings.json")).unwrap())
            .unwrap();
    assert_eq!(saved.port, 6001, "the panel's own edit lands");
    assert_eq!(saved.log_level, crate::config::LogLevel::Debug);
    assert_eq!(saved.bind_address, "127.0.0.1", "not reset to the default");
    assert_eq!(saved.tcp_keepalive_secs, 99, "not reset to the default");
}

/// The switch applies at once, reads back through the settings the panel
/// sees, and is on disk for the next start.
fn party_mode_switches_live_and_is_remembered(dir: &std::path::Path) {
    set_party_mode(true).expect("switch on");
    assert!(core_handle().unwrap().party_mode.is_enabled());
    let read: Config = rmp_serde::from_slice(&read_settings_bytes().unwrap()).unwrap();
    assert!(read.party_mode_enabled);
    let on_disk: Config =
        serde_json::from_str(&std::fs::read_to_string(dir.join("core_settings.json")).unwrap())
            .unwrap();
    assert!(on_disk.party_mode_enabled);
    set_party_mode(false).expect("switch off");
}

fn the_restart_status_compares_the_saved_settings_with_the_running_ones() {
    let restart_needed = || -> bool {
        let status: crate::ffi::dtos::RestartStatus =
            rmp_serde::from_slice(&host_query(HostQueryType::RestartStatus, &[]).unwrap()).unwrap();
        status.needed
    };
    let running = core_handle().unwrap().config.clone();
    let write = |config: &Config| {
        write_settings_bytes(&rmp_serde::to_vec_named(config).unwrap()).expect("write");
    };
    write(&running);
    assert!(!restart_needed(), "the running settings, saved");
    write(&Config {
        log_level: crate::config::LogLevel::Trace,
        ..running.clone()
    });
    assert!(!restart_needed(), "the log level applies live");
    write(&Config {
        bind_address: "127.0.0.1".into(),
        ..running.clone()
    });
    assert!(restart_needed(), "the address is bound at start");
    write(&running);
}

fn party_status() -> crate::ffi::dtos::PartyModeStatus {
    rmp_serde::from_slice(&host_query(HostQueryType::PartyModeStatus, &[]).unwrap()).unwrap()
}

fn msgpack(value: serde_json::Value) -> Vec<u8> {
    rmp_serde::to_vec_named(&value).unwrap()
}

fn power_status() -> crate::ffi::dtos::PowerPanelStatus {
    rmp_serde::from_slice(&host_query(HostQueryType::PowerStatus, &[]).unwrap()).unwrap()
}

/// Ticking a paired browser lets it shut down; unticking or Cancel stops it.
fn the_power_list_round_trips_through_host_calls() {
    use crate::server::permissions::Principal;
    let core = core_handle().unwrap();
    let code = core.pairing.new_code();
    let lan = std::net::IpAddr::from([192, 168, 1, 30]);
    let token = core
        .pairing
        .redeem(&code, "Laptop", lan)
        .expect("redeem")
        .token
        .reveal()
        .to_owned();
    let browser = Principal::Paired(core.pairing.paired_id(&token, Some(lan)).unwrap());
    let key = browser.key().unwrap();
    let allow = |allowed: bool| {
        host_command(
            HostCommandType::SetPowerAllowed,
            &msgpack(serde_json::json!({ "key": key, "allowed": allowed })),
        )
    };
    let listed = |status: &crate::ffi::dtos::PowerPanelStatus| {
        status
            .devices
            .iter()
            .find(|d| d.key == key)
            .map(|d| d.allowed)
    };
    assert_eq!(listed(&power_status()), Some(false), "listed, not allowed");

    assert_eq!(allow(true), MbrcResult::Ok);
    assert_eq!(listed(&power_status()), Some(true));
    let shutdown = serde_json::json!({ "action": "shutdown", "minutes": 30 });
    let set = core
        .power
        .handle(&browser, "system_set_auto_shutdown", &shutdown, &|| Ok(()));
    assert!(set.unwrap().is_ok());
    assert_eq!(power_status().action, "shutdown");
    assert_eq!(
        host_command(HostCommandType::CancelAutoShutdown, &[]),
        MbrcResult::Ok
    );
    assert!(!power_status().timer_active);

    core.power
        .handle(&browser, "system_set_auto_shutdown", &shutdown, &|| Ok(()));
    assert_eq!(allow(false), MbrcResult::Ok);
    assert!(
        !power_status().timer_active,
        "unticking drops the timer it set"
    );
    assert_eq!(listed(&power_status()), Some(false));
    let legacy = msgpack(
        serde_json::json!({ "key": Principal::LegacyDevice("x".into()).key(), "allowed": true }),
    );
    assert_eq!(
        host_command(HostCommandType::SetPowerAllowed, &legacy),
        MbrcResult::InvalidArgument
    );
}

/// Every Party Mode control the panel has, driven through the FFI entry points.
fn the_party_mode_panel_round_trips_through_host_calls() {
    let code_for = |role: &str| {
        host_command(
            HostCommandType::GenerateWebPairingCode,
            &msgpack(serde_json::json!({ "role": role })),
        )
    };
    assert_eq!(code_for("dj"), MbrcResult::Ok);
    let status = party_status();
    assert_eq!(status.pairing_code_role, "dj");
    assert!(!status.pairing_code.is_empty());
    assert_eq!(code_for("admin"), MbrcResult::InvalidArgument);
    assert_eq!(
        host_command(HostCommandType::GenerateWebPairingCode, &[]),
        MbrcResult::Ok
    );
    assert_eq!(
        party_status().pairing_code_role,
        "host",
        "empty params mean Host"
    );

    let set_role = |key: &str, role: &str| {
        host_command(
            HostCommandType::SetPartyRole,
            &msgpack(serde_json::json!({ "key": key, "role": role })),
        )
    };
    assert_eq!(set_role("v4:phone", "dj"), MbrcResult::Ok);
    let phone = party_status()
        .devices
        .into_iter()
        .find(|d| d.key == "v4:phone")
        .expect("a promoted Android device is listed");
    assert_eq!(
        (
            serde_json::to_value(phone.kind).unwrap(),
            serde_json::to_value(phone.role).unwrap()
        ),
        (serde_json::json!("android"), serde_json::json!("dj")),
        "spelled as the settings windows match them"
    );
    assert!(phone.weaker_trust);
    assert_eq!(set_role("v4:phone", "guest"), MbrcResult::Ok);
    assert!(party_status().devices.iter().all(|d| d.key != "v4:phone"));
    assert_eq!(set_role("nobody", "dj"), MbrcResult::InvalidArgument);

    let clients = &core_handle().unwrap().clients;
    clients.identify(
        "a-browser",
        None,
        &crate::server::clients::Introduction {
            client_type: "web",
            ..Default::default()
        },
    );
    clients.identify(
        "a-phone",
        None,
        &crate::server::clients::Introduction {
            client_type: "android",
            ..Default::default()
        },
    );
    assert!(
        party_status().devices.is_empty(),
        "a role rests on a pairing, so an unpaired client has no row to give one to"
    );
    let seen: Vec<i64> = party_status().devices.iter().map(|d| d.last_seen).collect();
    assert!(
        seen.windows(2).all(|w| w[0] >= w[1]),
        "most recently seen first: {seen:?}"
    );

    let switch = |enabled: bool| {
        host_command(
            HostCommandType::SetPartyMode,
            &msgpack(serde_json::json!({ "enabled": enabled })),
        )
    };
    assert_eq!(switch(true), MbrcResult::Ok);
    assert!(party_status().enabled);
    assert_eq!(switch(false), MbrcResult::Ok);
    assert_eq!(
        host_command(HostCommandType::ClearPartyRefusals, &[]),
        MbrcResult::Ok
    );
}

/// `Some` holding an empty array, never `None`. Filling the log needs the
/// accept loop, so the non-empty path lives in the `blocked` unit tests and
/// this pins the dispatch arms.
fn an_empty_blocked_log_queries_as_an_empty_array() {
    let blocked = host_query(HostQueryType::RecentBlocked, &[]).expect("recent-blocked query");
    let entries: Vec<crate::ffi::dtos::BlockedConnection> =
        rmp_serde::from_slice(&blocked).unwrap();
    assert!(entries.is_empty());
    assert_eq!(
        host_command(HostCommandType::ClearBlockedLog, &[]),
        MbrcResult::Ok
    );
}

/// The bound port, not the one just written: a settings write does not
/// hot-reload. The address list is interface-dependent, so only the port is
/// pinned here.
fn listening_addresses_reports_the_port_the_core_is_bound_to() {
    let listening = host_query(HostQueryType::ListeningAddresses, &[]).expect("listening query");
    let info: crate::ffi::dtos::ListeningInfo = rmp_serde::from_slice(&listening).unwrap();
    assert_eq!(info.port, 4321);
}
