//! Integration test: one V6 request gets one answer, whichever transport carries it.
//!
//! The protocol says a WebSocket is the TCP socket transport exactly and that
//! HTTP-RPC carries the same `data` and error object. These tests send the same
//! requests over all three to the real server and compare what comes back.

#![allow(clippy::unwrap_used)]

mod harness;

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use mbrc_core::config::Config;
use mbrc_core::server;
use mbrc_core::state::Core;
use mbrc_core::web::auth::PairingId;

use harness::{WsClient, connect, http_op, read_line_raw, send, start_core};

/// Requests whose answers do not depend on the transport, after a handshake.
const REQUESTS: &[&str] = &[
    r#"{"id":1,"kind":"request","op":"player_status","data":{}}"#,
    r#"{"id":2,"kind":"request","op":"no_such_op","data":{}}"#,
    r#"{"id":3,"kind":"request","op":"track_details","data":{"src":"\\\\evil\\share\\a.mp3"}}"#,
    r#"{"id":4,"kind":"request","op":"ping","data":{"n":1}}"#,
    r#"{"id":5,"kind":"request","data":{}}"#,
    r#"{"id":6,"kind":"request","op":"system_auto_shutdown","data":{}}"#,
    r#"{"id":7,"kind":"request","op":"pair","data":{}}"#,
    r#"{"id":0,"kind":"request","op":"player_status","data":{}}"#,
    r#"{"id":8,"kind":"request","op":"handshake","data":{}}"#,
    "not json",
    r#"{"id":9,"kind":"request","op":"player_next","data":{}}"#,
    r#"{"id":10,"kind":"request","op":"library_folder","data":{}}"#,
];

fn handshake(client_id: &str) -> String {
    format!(
        r#"{{"id":0,"kind":"request","op":"handshake","data":{{"protocol_version":6,"client_id":"{client_id}","client_type":"web"}}}}"#
    )
}

fn start(
    config: impl Fn(u16) -> Config,
    prepare: impl Fn(&Core),
) -> (u16, Arc<Core>, server::NetHandle) {
    start_core(|port| {
        let core = harness::null_core(config(port));
        prepare(&core);
        core
    })
}

/// The replies to `requests` on a fresh handshaked TCP socket, as written.
fn over_tcp(port: u16, requests: &[&str]) -> Vec<String> {
    let (mut writer, mut reader) = connect(port, Duration::from_secs(5));
    send(&mut writer, &handshake("tcp-client"));
    read_line_raw(&mut reader);
    requests
        .iter()
        .map(|request| {
            send(&mut writer, request);
            read_line_raw(&mut reader)
        })
        .collect()
}

/// The replies to `requests` on a fresh handshaked WebSocket, as written.
fn over_ws(port: u16, token: Option<&str>, requests: &[&str]) -> Vec<String> {
    let mut ws = WsClient::open(port, token);
    ws.round_trip(&handshake("ws-client"));
    requests
        .iter()
        .map(|request| ws.round_trip(request))
        .collect()
}

/// What HTTP-RPC answers for a socket request, as the socket would frame it.
fn over_http_framed(port: u16, request: &str) -> Value {
    let request: Value = serde_json::from_str(request).unwrap();
    let op = request["op"].as_str().unwrap();
    let (status, body) = http_op(port, op, &request["data"].to_string(), "");
    let body: Value = serde_json::from_str(&body).unwrap_or_else(|e| panic!("{status}: {e}"));
    let mut framed = json!({ "id": request["id"], "kind": "response" });
    match body.get("error") {
        Some(error) if !status.starts_with("HTTP/1.1 2") => framed["error"] = error.clone(),
        _ => framed["data"] = body,
    }
    framed
}

#[test]
fn a_websocket_answers_every_request_byte_for_byte_as_tcp_does() {
    let (port, _, net) = start(Config::for_test, |_| {});

    let tcp = over_tcp(port, REQUESTS);
    let ws = over_ws(port, None, REQUESTS);
    net.stop();

    for ((request, tcp), ws) in REQUESTS.iter().zip(&tcp).zip(&ws) {
        assert_eq!(tcp, ws, "{request}");
    }
}

#[test]
fn under_party_mode_a_websocket_is_refused_in_the_same_words_as_tcp() {
    let (port, _, net) = start(Config::for_test, |core| core.party_mode.set_enabled(true));

    let tcp = over_tcp(port, REQUESTS);
    let ws = over_ws(port, None, REQUESTS);
    net.stop();

    assert!(tcp[10].contains("forbidden"), "{}", tcp[10]);
    for ((request, tcp), ws) in REQUESTS.iter().zip(&tcp).zip(&ws) {
        assert_eq!(tcp, ws, "{request}");
    }
}

/// Every op HTTP-RPC offers answers with the `data` or error object the socket
/// frames, Party Mode's refusal included.
#[test]
fn http_carries_the_socket_s_data_and_error_objects() {
    let requests = [
        REQUESTS[0],
        REQUESTS[2],
        REQUESTS[5],
        REQUESTS[10],
        REQUESTS[11],
    ];
    for party_mode in [false, true] {
        let (port, _, net) = start(Config::for_test, |core| {
            core.party_mode.set_enabled(party_mode);
        });

        let tcp = over_tcp(port, &requests);
        let http: Vec<Value> = requests.iter().map(|r| over_http_framed(port, r)).collect();
        net.stop();

        for ((request, tcp), http) in requests.iter().zip(&tcp).zip(&http) {
            let tcp: Value = serde_json::from_str(tcp).unwrap();
            assert_eq!(&tcp, http, "party mode {party_mode}: {request}");
        }
    }
}

/// An unknown op is the same error on every transport, its message included.
#[test]
fn http_names_an_unknown_op_in_the_socket_s_words() {
    let (port, _, net) = start(Config::for_test, |_| {});

    let tcp: Value = serde_json::from_str(&over_tcp(port, &[REQUESTS[1]])[0]).unwrap();
    let http = over_http_framed(port, REQUESTS[1]);
    net.stop();

    assert_eq!(tcp["error"]["message"], "unknown op: no_such_op");
    assert_eq!(tcp, http);
}

/// A browser paired through `POST /api/pair`, as the token its cookie carries
/// and the id the panel unpairs it by.
fn paired_browser(core: &Core) -> (String, PairingId) {
    let code = core.pairing.new_code();
    let paired = core
        .pairing
        .redeem(&code, "browser", "127.0.0.1".parse().unwrap())
        .unwrap();
    (paired.token.reveal().to_owned(), paired.id)
}

/// The panel's unpair has to reach an open WebSocket as it reaches a TCP
/// socket, or the browser keeps its role until it reloads.
#[test]
fn a_websocket_unpaired_while_open_is_closed_on_its_next_frame() {
    for config in [Config::for_test, with_pairing] {
        let (port, core, net) = start(config, |_| {});
        let (token, id) = paired_browser(&core);
        let mut ws = WsClient::open(port, Some(&token));
        ws.round_trip(&handshake("ws-client"));
        let before = ws.round_trip(REQUESTS[0]);

        assert!(core.pairing.revoke(&id));
        let after: Value = serde_json::from_str(&ws.round_trip(REQUESTS[0])).unwrap();
        let closed = ws.recv().is_none();
        net.stop();

        assert!(!before.contains("error"), "{before}");
        assert_eq!(after["error"]["code"], "pairing_required", "{after}");
        assert!(closed, "the socket stayed open");
    }
}

fn with_pairing(port: u16) -> Config {
    Config {
        web_auth_required: true,
        ..Config::for_test(port)
    }
}

/// Under pairing a WebSocket is only upgraded for a paired browser, so it is
/// paired, but the server still requires pairing and must say so as TCP does.
#[test]
fn under_pairing_a_websocket_handshake_says_pairing_is_required() {
    let (port, core, net) = start(with_pairing, |_| {});
    let (token, _) = paired_browser(&core);
    let mut ws = WsClient::open(port, Some(&token));
    let reply: Value = serde_json::from_str(&ws.round_trip(&handshake("ws-client"))).unwrap();
    net.stop();

    assert_eq!(reply["data"]["pairing_required"], true, "{reply}");
    assert_eq!(reply["data"]["paired"], true, "{reply}");
}

#[test]
fn indexed_folder_pages_match_across_transports() {
    use harness::test_dir::TestDir;
    use mbrc_core::metadata_cache::CachedTags;
    let dir = TestDir::new("folders-v6");
    let (port, core, net) = start(
        |port| Config {
            storage_path: dir.to_string_lossy().into_owned(),
            ..Config::for_test(port)
        },
        |_| {},
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !core.metadata_cache.is_validated() || core.is_reconciling() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    let paths = vec![r"D:\Song.mp3".to_string()];
    core.metadata_cache.replace_track_index(&paths);
    core.metadata_cache.put_track_tags(&[CachedTags {
        src: paths[0].clone(),
        title: "Song".into(),
        ..Default::default()
    }]);
    core.metadata_cache.record_changes(Some(&paths), &[]);
    let root = REQUESTS[11];
    let response = over_http_framed(port, root);
    let id = &response["data"]["items"][0]["folder_id"];
    assert!(id.is_string(), "{response}");
    let drive =
        json!({"id":11,"kind":"request","op":"library_folder","data":{"folder_id":id}}).to_string();
    let requests = [root, drive.as_str()];
    let tcp = over_tcp(port, &requests);
    assert_eq!(tcp, over_ws(port, None, &requests));
    assert_eq!(serde_json::from_str::<Value>(&tcp[0]).unwrap(), response);
    let page = over_http_framed(port, &drive);
    assert_eq!(serde_json::from_str::<Value>(&tcp[1]).unwrap(), page);
    assert_eq!(page["data"]["items"][0]["track"]["title"], "Song");
    net.stop();
}

fn get(port: u16, path: &str, headers: &str) -> (String, String) {
    harness::http(
        port,
        &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{headers}Connection: close\r\n\r\n"),
    )
}

fn status(port: u16, headers: &str) -> Value {
    serde_json::from_str(&get(port, "/api/pair/status", headers).1).unwrap()
}

#[test]
fn optional_pairing_requires_a_new_upgrade_to_elevate_anonymous_access() {
    use mbrc_core::server::permissions::{Principal, Role};
    let (port, core, net) = start(Config::for_test, |core| core.party_mode.set_enabled(true));
    let initial = status(port, "");
    assert!(initial.get("server_id").is_none());
    assert_eq!(initial["paired"], false);
    let mut anonymous = WsClient::open(port, None);
    anonymous.round_trip(&handshake("before"));
    let (token, id) = paired_browser(&core);
    let headers = format!("Authorization: Bearer {token}\r\n");
    core.party_mode
        .assign_role(&Principal::Paired(id.clone()), Role::Dj);
    assert_eq!(status(port, &headers)["paired"], true);
    let request = json!({"id":7,"kind":"request","op":"pair","data":{"code":"123456"}});
    let refused: Value = serde_json::from_str(&anonymous.round_trip(&request.to_string())).unwrap();
    assert_eq!(refused["error"]["code"], "not_allowed");
    let mut elevated = WsClient::with_headers(port, &headers);
    let reply: Value = serde_json::from_str(&elevated.round_trip(&handshake("after"))).unwrap();
    assert_eq!(reply["data"]["permissions"]["role"], "dj");
    let denied: Value = serde_json::from_str(&anonymous.round_trip(REQUESTS[10])).unwrap();
    assert_eq!(denied["error"]["code"], "forbidden");
    assert!(core.pairing.revoke(&id));
    assert_eq!(status(port, &headers)["paired"], false);
    net.stop();
}

#[test]
fn native_pairing_selects_the_installation_and_rechecks_socket_permissions() {
    use mbrc_core::server::permissions::{Principal, Role};
    let dir = harness::test_dir::TestDir::new("native-pair");
    let (other, _, other_net) = start(Config::for_test, |_| {});
    let (port, core, net) = start(
        |port| Config {
            storage_path: dir.to_string_lossy().into_owned(),
            ..with_pairing(port)
        },
        |core| core.party_mode.set_enabled(true),
    );
    let expected = core.server.id.as_deref().unwrap();
    let code = core.pairing.new_code_for(Role::Guest);
    let first = status(other, "");
    assert_eq!(first["paired"], false);
    assert_eq!(first["auth_required"], false);
    assert_ne!(first["server_id"], expected);
    let selected = [other, port]
        .into_iter()
        .find(|&p| {
            let s = status(p, "");
            s["protocol_version"] == 6 && s["server_id"] == expected
        })
        .unwrap();
    other_net.stop();
    let body = json!({"code":code,"label":"Android"}).to_string();
    let (_, response) = harness::http(
        selected,
        &format!(
            "POST /api/pair HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ),
    );
    let paired: Value = serde_json::from_str(&response).unwrap();
    let token = paired["token"].as_str().unwrap();
    let headers = format!("Authorization: Bearer {token}\r\n");
    assert_eq!(status(port, &headers)["paired"], true);
    assert!(
        http_op(port, "player_status", "{}", &headers)
            .0
            .contains(" 200 ")
    );
    assert!(get(port, "/api/cover/now-playing", "").0.contains(" 401 "));
    assert!(
        get(port, "/api/cover/now-playing", &headers)
            .0
            .contains(" 404 ")
    );
    let mut ws = WsClient::with_headers(port, &headers);
    let reply: Value = serde_json::from_str(&ws.round_trip(&handshake("native"))).unwrap();
    assert_eq!(reply["data"]["server_id"], expected);
    assert_eq!(reply["data"]["permissions"]["role"], "guest");
    ws.round_trip(REQUESTS[0]);
    let id = core.pairing.paired_id(token, None).unwrap();
    core.party_mode
        .assign_role(&Principal::Paired(id.clone()), Role::Dj);
    let event = ws.receive_matching(|frame| frame["event"] == "permissions_changed");
    let event: Value = serde_json::from_str(&event).unwrap();
    assert_eq!(event["data"]["role"], "dj", "{event}");
    drop(ws);
    let mut replacement = WsClient::with_headers(port, &headers);
    let mut reconnect: Value = serde_json::from_str(&handshake("native")).unwrap();
    reconnect["data"]["client_token"] = reply["data"]["client_token"].clone();
    let reply: Value =
        serde_json::from_str(&replacement.round_trip(&reconnect.to_string())).unwrap();
    assert_eq!(reply["data"]["permissions"]["role"], "dj");
    assert!(core.pairing.revoke(&id));
    assert_eq!(status(port, &headers)["paired"], false);
    assert!(
        replacement
            .round_trip(REQUESTS[0])
            .contains("pairing_required")
    );
    assert!(replacement.recv().is_none());
    net.stop();
}

#[test]
fn websocket_accepts_ordered_replacement_with_duplicates_and_selected_start() {
    let dir = harness::test_dir::TestDir::new("ws-replace");
    let (port, core, net) = start(
        |port| Config {
            storage_path: dir.to_string_lossy().into_owned(),
            ..Config::for_test(port)
        },
        |_| {},
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !core.metadata_cache.is_validated() || core.is_reconciling() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    let paths = vec!["a.mp3".into(), "b.mp3".into()];
    core.metadata_cache.replace_track_index(&paths);
    core.metadata_cache.record_changes(Some(&paths), &[]);
    let req=json!({"id":1,"kind":"request","op":"now_playing_queue","data":{"mode":"add_all","srcs":["a.mp3","b.mp3","a.mp3"],"play":"b.mp3"}}).to_string();
    let reply: Value = serde_json::from_str(&over_ws(port, None, &[&req])[0]).unwrap();
    net.stop();
    assert_eq!(reply["data"], json!({}), "{reply}");
}
