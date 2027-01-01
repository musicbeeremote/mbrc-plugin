//! V6 golden snapshot: for a fixed script of `(op, data)` requests driven at the
//! real V6 command dispatch against a populated fixture provider, snapshot the
//! exact response wire frame and diff it against a committed golden.
//!
//! Where the V4 goldens are an external oracle - the core must match what the
//! shipped clients and plugin put on the wire - V6 has no external client, so
//! this is a self-snapshot. It cannot prove correctness against a third party,
//! but rename or reorder a field, change an enum string or error shape, or alter
//! the capability list, and the committed frame stops matching.
//!
//! The frames are built exactly as the server builds them, so the golden is
//! byte-identical to the wire. Covers are omitted (`cover_store: None`) because
//! `cache_cover` re-encodes JPEG, making every `cover_hash` platform-dependent;
//! they have their own unit tests in `commands_v6::track`.
//!
//! Regenerate after an intended change:  `MBRC_BLESS=1 cargo test -p mbrc-core \
//!   --target i686-pc-windows-msvc --test v6_golden`

#![allow(clippy::unwrap_used)]

mod common;
mod harness;

use std::path::PathBuf;

use serde_json::{Value, json};

use mbrc_core::providers::prelude::*;
use mbrc_core::server::commands_v6;
use mbrc_core::server::permissions::{PartyMode, Principal};
use mbrc_wire::v6::{self, ErrorCode};

use common::FixtureProviders;

/// One scripted request and its human-readable name.
struct Case {
    name: &'static str,
    op: &'static str,
    data: Value,
}

fn case(name: &'static str, op: &'static str, data: Value) -> Case {
    Case { name, op, data }
}

/// A committed golden record: the op name plus the literal request/response wire
/// lines. Serialized one-per-line as JSON.
fn record(name: &str, request: &str, response: &str) -> String {
    serde_json::to_string(&json!({
        "name": name,
        "request": request,
        "response": response,
    }))
    .unwrap()
}

/// The domains and their scripts. Each becomes one `golden/v6/<file>` file.
fn suites() -> Vec<(&'static str, Vec<Case>)> {
    let page = json!({ "offset": 0, "limit": 100 });
    vec![
        (
            "system",
            vec![case("system_info", "system_info", json!({}))],
        ),
        ("player", player_cases()),
        (
            "track",
            vec![
                case(
                    "track_get",
                    "track_get",
                    json!({ "src": "C:\\Music\\s.mp3" }),
                ),
                case("cover_get_unknown", "cover_get", json!({ "hash": "0123" })),
            ],
        ),
        ("nowplaying", nowplaying_cases()),
        ("nowplaying_list", nowplaying_list_cases(&page)),
        ("library", library_cases(&page)),
        ("playlist", playlist_cases(&page)),
        ("tags", tag_cases()),
        ("podcast", podcast_cases(&page)),
        ("media", media_cases(&page)),
        ("errors", error_cases()),
    ]
}

fn playlist_cases(page: &Value) -> Vec<Case> {
    let url = "playlist://x";
    let version = format!(
        "{:016x}",
        mbrc_core::metadata_cache::ordered_fingerprint(&[r"C:\Music\a.mp3", r"C:\Music\b.mp3"])
    );
    vec![
        case("playlist_list", "playlist_list", page.clone()),
        case(
            "playlist_tracks",
            "playlist_tracks",
            json!({ "playlist_id": url, "offset": 0, "limit": 100, "totals": true }),
        ),
        case(
            "playlist_play",
            "playlist_play",
            json!({ "playlist_id": url }),
        ),
        case(
            "playlist_create",
            "playlist_create",
            json!({ "name": "New", "srcs": ["C:\\Music\\a.mp3"] }),
        ),
        case(
            "playlist_add_tracks",
            "playlist_add_tracks",
            json!({ "playlist_id": url, "srcs": ["C:\\Music\\c.mp3"] }),
        ),
        case(
            "playlist_remove_tracks",
            "playlist_remove_tracks",
            json!({ "playlist_id": url, "orders": [0], "version": version }),
        ),
        case(
            "playlist_move_tracks",
            "playlist_move_tracks",
            json!({ "playlist_id": url, "orders": [0], "to": 1, "version": version }),
        ),
        case(
            "playlist_set_tracks",
            "playlist_set_tracks",
            json!({ "playlist_id": url, "srcs": ["C:\\Music\\b.mp3"] }),
        ),
        case(
            "playlist_delete",
            "playlist_delete",
            json!({ "playlist_id": url }),
        ),
    ]
}

/// The player domain. The setters echo the new canonical value, read back from
/// the fixture state, which locks their reply shape as well as the reads'.
fn player_cases() -> Vec<Case> {
    vec![
        case("player_status", "player_status", json!({})),
        case("player_output", "player_output", json!({})),
        case(
            "player_set_volume",
            "player_set_volume",
            json!({ "volume": 50 }),
        ),
        case(
            "player_set_mute",
            "player_set_mute",
            json!({ "muted": true }),
        ),
        case(
            "player_set_shuffle",
            "player_set_shuffle",
            json!({ "shuffle": "shuffle" }),
        ),
        case(
            "player_set_repeat",
            "player_set_repeat",
            json!({ "repeat": "all" }),
        ),
        case(
            "player_set_scrobbling_off",
            "player_set_scrobbling",
            json!({ "scrobbling": false }),
        ),
        case(
            "player_set_stop_after_current",
            "player_set_stop_after_current",
            json!({ "stop_after_current": true }),
        ),
        case(
            "player_set_output",
            "player_set_output",
            json!({ "device": "Speakers" }),
        ),
        case("player_play", "player_play", json!({})),
        case("player_pause", "player_pause", json!({})),
        case("player_play_pause", "player_play_pause", json!({})),
        case("player_stop", "player_stop", json!({})),
        case("player_next", "player_next", json!({})),
        case("player_previous", "player_previous", json!({})),
    ]
}

/// The now-playing state domain. Seek is a write, but its reply reads the
/// position back, so it locks `{position_ms, duration_ms}` rather than `{}`.
fn nowplaying_cases() -> Vec<Case> {
    vec![
        case("now_playing_state", "now_playing_state", json!({})),
        case("now_playing_details", "now_playing_details", json!({})),
        case("now_playing_position", "now_playing_position", json!({})),
        case("now_playing_lyrics", "now_playing_lyrics", json!({})),
        case(
            "now_playing_seek",
            "now_playing_seek",
            json!({ "position_ms": 30000 }),
        ),
        case(
            "now_playing_set_lfm",
            "now_playing_set_lfm",
            json!({ "src": r"C:\Music\s.mp3", "lfm_status": "love" }),
        ),
        case(
            "now_playing_set_rating",
            "now_playing_set_rating",
            json!({ "src": r"C:\Music\s.mp3", "rating": 4.5 }),
        ),
    ]
}

/// Tag editing by field (#225, #229): the field list, values, and the write
/// with its refusals.
fn tag_cases() -> Vec<Case> {
    let playing = r"C:\Music\s.mp3";
    vec![
        case("tag_fields", "tag_fields", json!({})),
        case("tag_values", "tag_values", json!({ "key": "genre" })),
        case(
            "now_playing_tags",
            "now_playing_tags",
            json!({ "keys": ["genre", "custom1", "custom2", "title"] }),
        ),
        case(
            "set_tag_multi_value",
            "now_playing_set_tag",
            json!({ "src": playing, "key": "custom2", "value": ["Bass", "Cello"] }),
        ),
        case(
            "set_tag_clear",
            "now_playing_set_tag",
            json!({ "src": playing, "key": "custom1", "value": "" }),
        ),
        case(
            "set_tag_stale_track",
            "now_playing_set_tag",
            json!({ "src": r"C:\Music\other.mp3", "key": "title", "value": "x" }),
        ),
        case(
            "set_tag_unknown_key",
            "now_playing_set_tag",
            json!({ "src": playing, "key": "Instruments", "value": "x" }),
        ),
    ]
}

/// Both list views - full list order and up-next - whose items carry `order`,
/// `position` and `play_position`.
fn nowplaying_list_cases(page: &Value) -> Vec<Case> {
    vec![
        case("now_playing_list", "now_playing_list", page.clone()),
        case(
            "now_playing_list_up_next",
            "now_playing_list",
            json!({ "offset": 0, "limit": 100, "up_next": true }),
        ),
        case(
            "now_playing_list_play",
            "now_playing_list_play",
            json!({ "order": 0, "version": "0" }),
        ),
        case(
            "now_playing_list_remove",
            "now_playing_list_remove",
            json!({ "orders": [0], "version": "0" }),
        ),
        case(
            "now_playing_list_move",
            "now_playing_list_move",
            json!({ "orders": [0], "to": 0, "version": "0" }),
        ),
        case(
            "now_playing_list_clear",
            "now_playing_list_clear",
            json!({ "version": "0" }),
        ),
        case(
            "now_playing_list_play_match",
            "now_playing_list_play_match",
            json!({ "query": "song" }),
        ),
        case(
            "now_playing_queue",
            "now_playing_queue",
            json!({ "srcs": ["C:/Music/a.mp3"], "mode": "last" }),
        ),
    ]
}

/// Every browse level, each at the same page window.
fn library_cases(page: &Value) -> Vec<Case> {
    vec![
        case("library_genres", "library_genres", page.clone()),
        case("library_artists", "library_artists", page.clone()),
        case("library_albums", "library_albums", page.clone()),
        case("library_tracks", "library_tracks", page.clone()),
        case("library_folder", "library_folder", page.clone()),
        case(
            "library_folder_queue",
            "library_folder_queue",
            json!({"folder_id":"f","scope":"direct","version":"v","mode":"last"}),
        ),
        case(
            "library_radio",
            "library_radio",
            json!({ "offset": 0, "limit": 50 }),
        ),
        case(
            "library_artist_images",
            "library_artist_images",
            json!({ "artists": ["Artist"] }),
        ),
        case("library_play_all", "library_play_all", json!({})),
        case(
            "library_queue",
            "library_queue",
            json!({ "genre": "Rock", "mode": "last" }),
        ),
        case("library_changes_unindexed", "library_changes", json!({})),
    ]
}

/// Subscriptions and episodes, read and played.
fn podcast_cases(page: &Value) -> Vec<Case> {
    let id = json!("https://feed.example/rss");
    vec![
        case(
            "podcast_subscriptions",
            "podcast_subscriptions",
            page.clone(),
        ),
        case(
            "podcast_subscription",
            "podcast_subscription",
            json!({ "id": id }),
        ),
        case(
            "podcast_episodes",
            "podcast_episodes",
            json!({ "id": id, "offset": 0, "limit": 100 }),
        ),
        case(
            "podcast_episode",
            "podcast_episode",
            json!({ "id": id, "index": 0 }),
        ),
        case(
            "podcast_episode_play",
            "podcast_episode_play",
            json!({ "id": id, "index": 0, "mode": "now" }),
        ),
    ]
}

/// The other library categories; the fixture's only file is a video.
fn media_cases(page: &Value) -> Vec<Case> {
    let mut videos = page.clone();
    videos["source"] = json!("videos");
    vec![
        case("media_sources", "media_sources", json!({})),
        case("media_albums", "media_albums", videos.clone()),
        case("media_tracks", "media_tracks", videos),
        case(
            "media_queue",
            "media_queue",
            json!({ "source": "videos", "mode": "last" }),
        ),
    ]
}

/// One case per rejection the envelope can produce: an op nobody serves, a
/// required field left out, and a field of the wrong type.
fn error_cases() -> Vec<Case> {
    vec![
        case("unknown_op", "no_such_op", json!({})),
        case("missing_field", "track_get", json!({})),
        case(
            "invalid_field",
            "library_tracks",
            json!({ "offset": "nope" }),
        ),
    ]
}

/// Build the exact response wire line for one request, mirroring `session_v6`.
fn response_frame(providers: &dyn Providers, id: u64, op: &str, data: &Value) -> String {
    match commands_v6::dispatch(op, data, &commands_v6::Ctx::new(providers)) {
        Some(Ok(v)) => v6::response_ok(id, v),
        Some(Err(e)) => v6::response_error(id, e.code, &e.message),
        None => v6::response_error(id, ErrorCode::UnknownOp, &format!("unknown op: {op}")),
    }
}

/// The handshake exchange, exactly as the server answers it.
fn handshake_record() -> String {
    let request = v6::handshake_request("golden-client", v6::ClientType::Android, false);
    let response = v6::response_ok(
        0,
        json!({
            "server_version": v6::PROTOCOL_VERSION,
            "capabilities": commands_v6::capabilities(),
            "permissions": PartyMode::default().permissions(&Principal::Anonymous),
        }),
    );
    record("handshake", &request, &response)
}

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
        .join("v6")
}

/// Generate every domain's golden content (filename -> file body).
fn generate() -> Vec<(String, String)> {
    let mut files = Vec::new();

    // Handshake stands alone (session-level, not an op).
    files.push(("handshake.jsonl".to_string(), handshake_record() + "\n"));

    files.push(("session.jsonl".into(), session_records()));
    for (domain, cases) in suites() {
        let body: String = cases
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let id = (i + 1) as u64;
                let request = v6::request(id, c.op, c.data.clone());
                let mut host = FixtureProviders::default();
                let tracks: &[&str] = match (domain, c.name) {
                    ("tags", "set_tag_stale_track") => &[r"C:\Music\other.mp3"],
                    ("playlist", _) => &[r"C:\Music\a.mp3", r"C:\Music\b.mp3", r"C:\Music\c.mp3"],
                    ("nowplaying_list", _) => &["C:/Music/a.mp3"],
                    _ => &[],
                };
                host.extra_tracks
                    .extend(tracks.iter().copied().map(String::from));
                let response = response_frame(&host, id, c.op, &c.data);
                record(c.name, &request, &response) + "\n"
            })
            .collect();
        files.push((format!("{domain}.jsonl"), body));
    }
    files
}

#[test]
fn v6_wire_matches_golden() {
    let bless = std::env::var_os("MBRC_BLESS").is_some();
    let dir = golden_dir();
    if bless {
        std::fs::create_dir_all(&dir).unwrap();
    }

    let mut mismatches: Vec<String> = Vec::new();
    let files = generate();
    assert_success_coverage(&files);
    for (file, body) in files {
        let path = dir.join(&file);
        if bless {
            std::fs::write(&path, &body).unwrap();
            continue;
        }
        match std::fs::read_to_string(&path) {
            // Normalize the container's line endings: the frames are single JSON
            // lines, so a CRLF checkout (Windows autocrlf) must not fail the diff.
            Ok(committed) if committed.replace("\r\n", "\n") == body => {}
            Ok(committed) => mismatches.push(format!(
                "--- {file} DRIFT ---\nexpected (committed):\n{committed}\nactual (generated):\n{body}"
            )),
            Err(_) => mismatches.push(format!(
                "--- {file} MISSING ---\nno committed golden; run with MBRC_BLESS=1 to create it.\ngenerated:\n{body}"
            )),
        }
    }

    assert!(
        mismatches.is_empty(),
        "V6 wire goldens drifted (re-bless with MBRC_BLESS=1 if intended):\n\n{}",
        mismatches.join("\n")
    );
}

fn session_records() -> String {
    use mbrc_core::config::Config;
    use mbrc_core::metadata_cache::CachedTags;
    use std::time::{Duration, Instant};

    let dir = harness::test_dir::TestDir::new("v6-session-golden");
    let (port, core, _net) = harness::start_core(|port| {
        harness::null_core(Config {
            storage_path: dir.to_string_lossy().into_owned(),
            web_auth_required: true,
            ..Config::for_test(port)
        })
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !core.metadata_cache.is_validated() || core.is_reconciling() {
        assert!(Instant::now() < deadline);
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
    let (mut writer, mut reader) = harness::connect(port, Duration::from_secs(5));
    harness::send(
        &mut writer,
        &v6::handshake_request("golden-client", v6::ClientType::Android, false),
    );
    harness::read_frame(&mut reader);
    let mut body = String::new();
    let mut id = 0;
    let mut exchange = |op: &str, mut data: Value| {
        id += 1;
        harness::send(&mut writer, &v6::request(id, op, data.clone()));
        let mut reply = loop {
            let frame = harness::read_frame(&mut reader);
            if frame["id"] == id {
                break frame;
            }
        };
        assert!(reply.get("error").is_none(), "{op}: {}", reply["error"]);
        if op == "pair" {
            data["code"] = json!("123456");
            assert!(!reply["data"]["token"].as_str().unwrap().is_empty());
            reply["data"]["token"] = json!("fixture-token");
        }
        if op == "library_changes" {
            assert!(reply["data"]["cursor"].is_string());
            reply["data"]["cursor"] = json!("fixture-cursor");
        }
        let name = if op == "library_folder" && data.get("folder_id").is_some() {
            "library_folder_drive"
        } else {
            op
        };
        body.push_str(&record(
            name,
            &v6::request(id, op, data),
            &reply.to_string(),
        ));
        body.push('\n');
        reply["data"].take()
    };
    exchange("pair", json!({"code":core.pairing.new_code().to_string()}));
    exchange("ping", json!({"n":1}));
    exchange("system_auto_shutdown", json!({}));
    exchange("system_set_auto_shutdown", json!({"action":"cancel"}));
    let hash = "a".repeat(40);
    exchange("cover_get", json!({"hash":hash,"client_hash":hash}));
    exchange("library_changes", json!({}));
    let root = exchange("library_folder", json!({}));
    let folder = exchange(
        "library_folder",
        json!({"folder_id":root["items"][0]["folder_id"]}),
    );
    exchange(
        "library_folder_queue",
        json!({"folder_id":root["items"][0]["folder_id"], "version":folder["version"], "scope":"direct","mode":"last"}),
    );
    assert_eq!(root["library_id"], folder["library_id"]);
    body.replace(folder["version"].as_str().unwrap(), "fixture-drive-version")
        .replace(root["version"].as_str().unwrap(), "fixture-root-version")
        .replace(root["library_id"].as_str().unwrap(), "fixture-library")
        .replace(
            root["items"][0]["folder_id"].as_str().unwrap(),
            "fixture-drive",
        )
}

fn assert_success_coverage(files: &[(String, String)]) {
    let mut covered = std::collections::HashSet::new();
    for (_, body) in files {
        for line in body.lines() {
            let case: Value = serde_json::from_str(line).unwrap();
            let response: Value = serde_json::from_str(case["response"].as_str().unwrap()).unwrap();
            if response.get("error").is_none() {
                let request: Value =
                    serde_json::from_str(case["request"].as_str().unwrap()).unwrap();
                covered.insert(request["op"].as_str().unwrap().to_owned());
            }
        }
    }
    for op in commands_v6::capabilities()["ops"].as_array().unwrap() {
        assert!(
            covered.contains(op.as_str().unwrap()),
            "missing success for {op}"
        );
    }
}
