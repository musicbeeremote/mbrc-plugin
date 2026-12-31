//! V6 now-playing STATE domain: the current track and its facets.
//!
//! A composite `now_playing_state` read plus extended details, position,
//! structured lyrics (#113), and the granular writes (seek / rating / last.fm /
//! tag edit).
//!
//! The now-playing LIST (`now_playing_list` plus play / remove / move / search /
//! queue) lives in [`nowplaying_list`](super::nowplaying_list).

use serde::Serialize;
use serde_json::Value;

use mbrc_wire::v6::ErrorCode;

use super::spelling::V6Name;
use super::{
    Ctx, OpResult, V6Error, host_error, i32_saturating, opt_bool, reply, req_i64, req_str, track,
};
use crate::cover::store::CoverStore;
use crate::ffi::dtos::TagWriteOutcome;
use crate::nowplaying::{NowPlayingCache, PlayingSnapshot};
use crate::protocol::messages::{
    LastfmStatus, PlaybackPositionResponse, TrackDetails, TrackInfo, TrackTags,
};
use crate::providers::prelude::*;
use crate::providers::{RatingEdit, TrackRating};

/// The op names this domain serves (advertised in the handshake capabilities).
pub const OPS: &[&str] = &[
    "now_playing_state",
    "now_playing_details",
    "now_playing_position",
    "now_playing_lyrics",
    "now_playing_seek",
    "now_playing_set_rating",
    "now_playing_set_lfm",
];

/// Dispatch a `now_playing_*` state op. `None` if `op` is not in this domain.
pub fn dispatch(op: &str, data: &Value, ctx: &Ctx) -> Option<OpResult> {
    let Ctx {
        providers: p,
        now_playing,
        cover_store,
        ..
    } = *ctx;
    Some(match op {
        "now_playing_state" => state(data, p, now_playing, cover_store),
        "now_playing_details" => details(p, now_playing),
        "now_playing_position" => position(p),
        "now_playing_lyrics" => lyrics(p),
        "now_playing_seek" => seek(data, p),
        "now_playing_set_rating" => set_rating(data, p),
        "now_playing_set_lfm" => set_lfm(data, p),
        _ => return None,
    })
}

/// Composite now-playing state: the canonical current track (or `null`), the
/// position, and the last.fm status. `rating` lives on `track.rating`.
///
/// The track's `duration_ms` is the player's exact one, not the second-granular
/// value parsed from the tag (#112): two durations in one response is a seek bar
/// that drifts. `list_order` is opt-in, since only a client windowing the queue
/// needs it.
fn state(
    data: &Value,
    p: &dyn Providers,
    now_playing: Option<&NowPlayingCache>,
    store: Option<&CoverStore>,
) -> OpResult {
    let snapshot = PlayingSnapshot::read(now_playing, p).map_err(host_error)?;
    let playing = &snapshot.track;
    let tags = if playing.path.is_empty() {
        None
    } else {
        p.tracks_detailed_for_paths(vec![playing.path.clone()])
            .map_err(host_error)?
            .into_iter()
            .next()
            .map(|mut tags| {
                take_playing_tags(&mut tags, playing);
                tags
            })
    };
    let position = Position::of(&p.playback_position().map_err(host_error)?);
    let track = tags.as_ref().map(|tags| {
        let hash =
            track::playing_cover_hash(&track::Covers::new(store, p), tags, &snapshot.artwork);
        let images = store.map(CoverStore::artists);
        let mut track = track::Track::live(tags, hash, track::Credits::All(images));
        track.duration_ms = position.duration_ms.or(track.duration_ms);
        track
    });
    let list_order = if opt_bool(data, "include_list_order")?.unwrap_or(false) {
        current_list_order(p)?
    } else {
        None
    };
    if !snapshot.still_playing(&p.track_info().map_err(host_error)?) {
        return Err(V6Error::new(
            ErrorCode::StaleTrack,
            "the playing track changed during the read",
        ));
    }
    reply(&State {
        track,
        list_order,
        position,
        lfm_status: snapshot.lfm.v6_name(),
    })
}

/// The track's own duration is the player's exact one, matching `duration_ms` beside it.
#[derive(Serialize)]
struct State<'a> {
    track: Option<track::Track<'a>>,
    list_order: Option<i64>,
    #[serde(flatten)]
    position: Position,
    lfm_status: &'static str,
}

/// The position is never negative, and the duration is `null` when there is no
/// known length (nothing plays, or a stream).
#[derive(Serialize)]
struct Position {
    position_ms: i64,
    duration_ms: Option<i64>,
}

impl Position {
    fn of(pos: &PlaybackPositionResponse) -> Self {
        Self {
            position_ms: i64::from(pos.current.max(0)),
            duration_ms: (pos.total > 0).then_some(i64::from(pos.total)),
        }
    }
}

/// Lays what the player reports for the playing track over its library entry.
///
/// A stream's library entry is the station; the song playing on it is known
/// only to the player. An empty player field keeps the library's value. The
/// player's artist comes with the player's list of names, never the entry's.
fn take_playing_tags(tags: &mut TrackTags, playing: &TrackInfo) {
    if !playing.artist.is_empty() {
        tags.multi_artist.clone_from(&playing.multi_artist);
    }
    for (field, value) in [
        (&mut tags.artist, &playing.artist),
        (&mut tags.title, &playing.title),
        (&mut tags.album, &playing.album),
    ] {
        if !value.is_empty() {
            field.clone_from(value);
        }
    }
}

/// The playing track's absolute index in the now-playing list, or `None` when
/// nothing is playing.
///
/// Read off the forward play-order walk, whose first item is by definition the
/// current track and whose `position` is its storage index - one provider call,
/// and no new FFI surface.
fn current_list_order(p: &dyn Providers) -> Result<Option<i64>, V6Error> {
    Ok(p.now_playing_list_ordered(0, 1)
        .map_err(host_error)?
        .data
        .first()
        .map(|npt| npt.index as i64))
}

fn details(p: &dyn Providers, now_playing: Option<&NowPlayingCache>) -> OpResult {
    let d = match now_playing {
        Some(c) => c.track_details(),
        None => p.track_details().map_err(host_error)?,
    };
    reply(&Details::of(&d))
}

/// The details pane's fields: a count or size is a number, a date is ISO-8601
/// UTC, and each is `null` when unknown; text is `""` when unknown.
#[derive(Serialize)]
struct Details<'a> {
    track_count: Option<i64>,
    disc_count: Option<i64>,
    play_count: Option<i64>,
    skip_count: Option<i64>,
    channels: Option<i64>,
    sample_rate: Option<i64>,
    bitrate: Option<i64>,
    publisher: &'a str,
    comment: &'a str,
    grouping: &'a str,
    rating_album: Option<f64>,
    encoder: &'a str,
    kind: &'a str,
    format: &'a str,
    size: Option<i64>,
    date_modified: Option<&'a str>,
    last_played: Option<&'a str>,
}

impl<'a> Details<'a> {
    fn of(d: &'a TrackDetails) -> Self {
        let int = |s: &str| s.trim().parse::<i64>().ok();
        let iso = |s: &'a str| (!s.is_empty()).then_some(s);
        Self {
            track_count: int(&d.track_count),
            disc_count: int(&d.disc_count),
            play_count: int(&d.play_count),
            skip_count: int(&d.skip_count),
            channels: channel_count(&d.channels),
            sample_rate: sample_rate_hz(&d.sample_rate),
            bitrate: bitrate_kbps(&d.bitrate),
            publisher: &d.publisher,
            comment: &d.comment,
            grouping: &d.grouping,
            rating_album: crate::metadata_cache::parse_album_rating(&d.rating_album),
            encoder: &d.encoder,
            kind: &d.kind,
            format: &d.format,
            size: (d.size_bytes > 0).then_some(d.size_bytes),
            date_modified: iso(&d.date_modified_utc),
            last_played: iso(&d.last_played_utc),
        }
    }
}

/// The leading number of a value MusicBee writes with a unit, a comma or a dot
/// as its decimal mark: `44,1` of "44,1 kHz".
fn leading_number(raw: &str) -> Option<f64> {
    let digits: String = raw
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',')
        .collect();
    digits.replace(',', ".").parse().ok()
}

/// "320k", "184k VBR" or "1,411k" as kilobits per second; a VBR file reports its average.
///
/// A whole number, so a `,` or `.` in it can only group thousands.
fn bitrate_kbps(raw: &str) -> Option<i64> {
    let digits: String = raw
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',')
        .filter(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// "44.1 kHz" as hertz.
fn sample_rate_hz(raw: &str) -> Option<i64> {
    let value = leading_number(raw)?;
    let khz = raw.to_ascii_lowercase().contains("khz");
    Some((if khz { value * 1000.0 } else { value }).round() as i64)
}

/// "Stereo", "Joint Stereo" or "Mono" as a channel count; a number is taken as it
/// is, and a surround layout such as "5.1" counts its low-frequency channel.
fn channel_count(raw: &str) -> Option<i64> {
    if let Some(n) = leading_number(raw) {
        let whole = n.trunc();
        return Some(whole as i64 + i64::from(n > whole));
    }
    let lower = raw.to_ascii_lowercase();
    if lower.contains("stereo") {
        Some(2)
    } else if lower.contains("mono") {
        Some(1)
    } else {
        None
    }
}

fn position(p: &dyn Providers) -> OpResult {
    reply(&Position::of(&p.playback_position().map_err(host_error)?))
}

fn lyrics(p: &dyn Providers) -> OpResult {
    let raw = p.now_playing_synced_lyrics().map_err(host_error)?;
    reply(&parse_lyrics(&raw.lyrics))
}

fn seek(data: &Value, p: &dyn Providers) -> OpResult {
    let ms = req_i64(data, "position_ms")?;
    if ms < 0 {
        return Err(V6Error::new(
            ErrorCode::InvalidField,
            "position_ms must be >= 0",
        ));
    }
    p.set_position(i32_saturating(ms)).map_err(host_error)?;
    reply(&Position::of(&p.playback_position().map_err(host_error)?))
}

fn write_rating(data: &Value, p: &dyn Providers, edit: RatingEdit) -> Result<String, V6Error> {
    let src = req_str(data, "src")?;
    if src.trim().is_empty() {
        return Err(V6Error::field(
            ErrorCode::InvalidField,
            "src",
            "Expected a non-empty source",
        ));
    }
    if src.contains("://") || src.to_ascii_lowercase().ends_with(".cue") {
        return Err(V6Error::field(
            ErrorCode::PreconditionFailed,
            "src",
            "This source cannot identify an individual song. Edit it in MusicBee.",
        ));
    }
    let result = p.write_rating(src.to_owned(), edit).map_err(host_error)?;
    match result.outcome {
        TagWriteOutcome::StaleTrack => Err(V6Error::new(
            ErrorCode::StaleTrack,
            "The playing track changed. Refresh before editing.",
        )),
        TagWriteOutcome::Failed => Err(V6Error::new(ErrorCode::PreconditionFailed, result.reason)),
        TagWriteOutcome::Written => Ok(result.value),
    }
}

fn set_rating(data: &Value, p: &dyn Providers) -> OpResult {
    let value = match data.get("rating") {
        None => {
            return Err(V6Error::new(
                ErrorCode::MissingField,
                "missing required field: rating",
            ));
        }
        Some(Value::Null) => TrackRating::Unrated,
        Some(v) => v
            .as_f64()
            .and_then(TrackRating::from_number)
            .ok_or_else(|| {
                V6Error::field(
                    ErrorCode::InvalidField,
                    "rating",
                    "Expected 0 to 5 in half-star steps or null",
                )
            })?,
    };
    let back = write_rating(data, p, RatingEdit::Stars(value))?;
    rating_reply(value, &back)
}

fn rating_reply(requested: TrackRating, raw: &str) -> OpResult {
    let rating = TrackRating::from_tag(raw)
        .filter(|read| *read != TrackRating::Unrated || requested == TrackRating::Unrated)
        .ok_or_else(|| {
            V6Error::new(
                ErrorCode::Internal,
                "Invalid rating read back from MusicBee",
            )
        })?;
    reply(&Rating {
        rating: rating.number(),
    })
}

fn set_lfm(data: &Value, p: &dyn Providers) -> OpResult {
    let status = LastfmStatus::from_v6(req_str(data, "lfm_status")?)?;
    let back = write_rating(data, p, RatingEdit::Lastfm(status))?;
    let status: LastfmStatus = serde_json::from_value(Value::String(back))
        .map_err(|_| V6Error::new(ErrorCode::Internal, "Invalid Last.fm read-back"))?;
    reply(&LfmStatus {
        lfm_status: status.v6_name(),
    })
}

/// The rating read back after a write, `null` when cleared.
#[derive(Serialize)]
struct Rating {
    rating: Option<f64>,
}

#[derive(Serialize)]
struct LfmStatus {
    lfm_status: &'static str,
}

// ── helpers ─────────────────────────────────────────────────────────────────

/// Lyrics as a V6 reply: synced lines carry `at_ms`, plain lines do not.
#[derive(Serialize)]
struct Lyrics<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    lines: Vec<LyricLine<'a>>,
}

#[derive(Serialize)]
struct LyricLine<'a> {
    text: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    at_ms: Option<i64>,
}

impl Lyrics<'_> {
    fn none() -> Self {
        Self {
            kind: "none",
            lines: Vec::new(),
        }
    }
}

/// Parse lyrics (possibly LRC-timestamped) into structured V6 lines:
/// `{ type: "synced"|"plain"|"none", lines: [{ text, at_ms? }] }`.
fn parse_lyrics(raw: &str) -> Lyrics<'_> {
    let text = raw.trim();
    if text.is_empty() {
        return Lyrics::none();
    }
    let mut lines = Vec::new();
    let mut any_synced = false;
    for line in text.lines() {
        let (at_ms, content) = strip_lrc_prefix(line);
        if at_ms.is_some() {
            any_synced = true;
        }
        // Skip empty lines and pure LRC metadata tags (`[ti:...]`, `[ar:...]`).
        if at_ms.is_none() && (content.is_empty() || is_metadata_tag(content)) {
            continue;
        }
        lines.push(LyricLine {
            text: content,
            at_ms,
        });
    }
    if lines.is_empty() {
        return Lyrics::none();
    }
    Lyrics {
        kind: if any_synced { "synced" } else { "plain" },
        lines,
    }
}

/// Strip leading LRC time tags from a line, returning the first tag's ms (if any)
/// and the remaining text.
fn strip_lrc_prefix(line: &str) -> (Option<i64>, &str) {
    let mut rest = line.trim_start();
    let mut first_ms = None;
    while let Some(stripped) = rest.strip_prefix('[') {
        let Some(end) = stripped.find(']') else { break };
        match lrc_time_ms(&stripped[..end]) {
            Some(ms) => {
                first_ms.get_or_insert(ms);
                rest = stripped[end + 1..].trim_start();
            }
            None => break, // a non-time tag (metadata / lyric text) - leave it
        }
    }
    (first_ms, rest.trim())
}

/// Parses an LRC time tag `mm:ss`, `mm:ss.xx`, or `mm:ss.xxx` to milliseconds.
///
/// The arithmetic is checked, like `parse_duration_ms`: a pathological timestamp
/// such as `[9999999999999:00]` overflows i64, and a wrapped negative `at_ms`
/// would reach the client as a real position.
fn lrc_time_ms(tag: &str) -> Option<i64> {
    let (mm, rest) = tag.split_once(':')?;
    let minutes: i64 = mm.trim().parse().ok()?;
    if minutes < 0 {
        return None;
    }
    let (sec, frac) = match rest.find(['.', ':']) {
        Some(i) => (&rest[..i], &rest[i + 1..]),
        None => (rest, ""),
    };
    let seconds: i64 = sec.trim().parse().ok()?;
    if !(0..60).contains(&seconds) {
        return None;
    }
    let frac_ms = if frac.is_empty() {
        0
    } else {
        let digits: String = frac
            .chars()
            .take_while(char::is_ascii_digit)
            .take(3)
            .collect();
        if digits.is_empty() {
            return None;
        }
        let val: i64 = digits.parse().ok()?;
        match digits.len() {
            1 => val * 100,
            2 => val * 10,
            _ => val,
        }
    };
    minutes
        .checked_mul(60)?
        .checked_add(seconds)?
        .checked_mul(1000)?
        .checked_add(frac_ms)
}

/// A whole-line LRC metadata tag like `[ti:Song]` / `[ar:Artist]` (a known key
/// before the colon), which is not lyric text.
fn is_metadata_tag(line: &str) -> bool {
    const KEYS: &[&str] = &[
        "ti", "ar", "al", "au", "by", "re", "ve", "offset", "length", "la", "lang", "tool", "id",
    ];
    let inner = match line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        Some(inner) => inner,
        None => return false,
    };
    match inner.split_once(':') {
        Some((key, _)) => KEYS.contains(&key.trim().to_ascii_lowercase().as_str()),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::protocol::messages::Lyrics;
    use crate::providers::MockProviders;

    fn parsed(raw: &str) -> Value {
        super::super::to_json(&parse_lyrics(raw))
    }

    fn run(op: &str, data: Value, m: &MockProviders) -> OpResult {
        dispatch(op, &data, &Ctx::new(m)).expect("now_playing op should be recognized")
    }

    #[test]
    fn parse_lyrics_synced_plain_and_none() {
        let synced = parsed("[00:12.34] hello\n[00:15.90]world");
        assert_eq!(synced["type"], "synced");
        assert_eq!(synced["lines"][0]["at_ms"], 12_340);
        assert_eq!(synced["lines"][0]["text"], "hello");
        assert_eq!(synced["lines"][1]["at_ms"], 15_900);

        let plain = parsed("line one\nline two");
        assert_eq!(plain["type"], "plain");
        assert_eq!(plain["lines"][1]["text"], "line two");
        assert!(plain["lines"][0].get("at_ms").is_none());

        assert_eq!(parsed("")["type"], "none");
        assert_eq!(parsed("   \n  ")["type"], "none");
    }

    /// The spec promises `lines` on every reply, so a client never checks for it.
    #[test]
    fn no_lyrics_still_carry_an_empty_lines() {
        for raw in ["", "[ti:Song][ar:Artist]"] {
            assert_eq!(parsed(raw), json!({ "type": "none", "lines": [] }), "{raw}");
        }
    }

    #[test]
    fn parse_lyrics_skips_metadata_tags() {
        let v = parsed("[ti:Song][ar:Artist]\n[00:01.00] real line");
        assert_eq!(v["type"], "synced");
        assert_eq!(v["lines"].as_array().unwrap().len(), 1);
        assert_eq!(v["lines"][0]["text"], "real line");
    }

    #[test]
    fn state_rejects_a_switch_during_live_reads_and_reseeds_on_retry() {
        let reads = std::sync::atomic::AtomicUsize::new(0);
        let m = std::sync::Arc::new(MockProviders {
            read_track: Some(Box::new(move || {
                let n = reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Ok(TrackInfo {
                    path: if n < 2 { "a.mp3" } else { "b.mp3" }.into(),
                    ..Default::default()
                })
            })),
            ..Default::default()
        });
        let cache = NowPlayingCache::new(m.clone());
        let result = state(&json!({}), m.as_ref(), Some(&cache), None);
        assert_eq!(result.unwrap_err().code, ErrorCode::StaleTrack);
        state(&json!({}), m.as_ref(), Some(&cache), None).unwrap();
        assert_eq!(cache.track_info().path, "b.mp3");
    }

    #[test]
    fn state_builds_typed_track_position_lfm() {
        let m = MockProviders {
            track_info: TrackInfo {
                path: "a.mp3".into(),
                ..Default::default()
            },
            tracks_detailed: vec![TrackTags {
                src: "a.mp3".into(),
                title: "A".into(),
                duration: "3:00".into(),
                ..Default::default()
            }],
            position: PlaybackPositionResponse {
                current: 42_000,
                total: 180_000,
            },
            lfm_rating: LastfmStatus::Love,
            ..Default::default()
        };
        let out = run("now_playing_state", json!({}), &m).unwrap();
        assert_eq!(out["track"]["title"], "A");
        assert_eq!(out["track"]["duration_ms"], 180_000);
        assert_eq!(out["position_ms"], 42_000);
        assert_eq!(out["duration_ms"], 180_000);
        assert_eq!(out["lfm_status"], "love");
        // Not asked for, so not paid for.
        assert!(out["list_order"].is_null());
    }

    /// The player trims nothing while the library read does, so the two display
    /// strings can differ for one file; the names must survive that.
    #[test]
    fn a_playing_file_keeps_its_individual_artists() {
        let m = MockProviders {
            track_info: TrackInfo {
                path: "a.mp3".into(),
                artist: "Gadiel feat. Yandel ".into(),
                multi_artist: "Gadiel\0Yandel".into(),
                ..Default::default()
            },
            tracks_detailed: vec![TrackTags {
                src: "a.mp3".into(),
                artist: "Gadiel feat. Yandel".into(),
                multi_artist: "Gadiel\0Yandel".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let out = run("now_playing_state", json!({}), &m).unwrap();
        assert_eq!(out["track"]["artist"], json!(["Gadiel", "Yandel"]));
    }

    /// The tag string is second-granular, the player's own duration is not, and
    /// a response carrying both must not disagree with itself (#112).
    #[test]
    fn the_playing_track_takes_the_exact_duration_not_the_parsed_one() {
        let m = MockProviders {
            track_info: TrackInfo {
                path: "a.mp3".into(),
                ..Default::default()
            },
            tracks_detailed: vec![TrackTags {
                src: "a.mp3".into(),
                duration: "3:00".into(), // parses to 180_000
                ..Default::default()
            }],
            position: PlaybackPositionResponse {
                current: 1_000,
                total: 180_345,
            },
            ..Default::default()
        };
        let out = run("now_playing_state", json!({}), &m).unwrap();
        assert_eq!(out["track"]["duration_ms"], 180_345);
        assert_eq!(out["duration_ms"], out["track"]["duration_ms"]);
    }

    /// #118 §7 windows the queue around the current track from the client side,
    /// which needs the current track's absolute index to window *from*.
    #[test]
    fn list_order_is_returned_only_when_asked_for() {
        let m = MockProviders {
            track_info: TrackInfo {
                path: "a.mp3".into(),
                ..Default::default()
            },
            now_playing_list_ordered: crate::protocol::messages::Page {
                total: 1,
                offset: 0,
                limit: 1,
                data: vec![crate::protocol::messages::NowPlayingListTrack {
                    path: "a.mp3".into(),
                    index: 17,
                    ..Default::default()
                }],
            },
            ..Default::default()
        };
        let out = run(
            "now_playing_state",
            json!({ "include_list_order": true }),
            &m,
        )
        .unwrap();
        assert_eq!(out["list_order"], 17);
    }

    #[test]
    fn list_order_is_null_when_the_queue_is_empty() {
        let m = MockProviders::default();
        let out = run(
            "now_playing_state",
            json!({ "include_list_order": true }),
            &m,
        )
        .unwrap();
        assert!(out["list_order"].is_null());
    }

    /// A station's library entry names the station; the song comes from the player.
    #[test]
    fn a_stream_shows_the_song_playing_not_the_station() {
        let station = "http://radio.example/stream.pls";
        let m = MockProviders {
            track_info: TrackInfo {
                path: station.into(),
                artist: "AC/DC".into(),
                title: "You Shook Me All Night Long".into(),
                album: "ROCK ANTENNE".into(),
                ..Default::default()
            },
            tracks_detailed: vec![TrackTags {
                src: station.into(),
                title: "ROCK ANTENNE".into(),
                genre: "Rock".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let out = run("now_playing_state", json!({}), &m).unwrap();
        assert_eq!(out["track"]["artist"], json!(["AC/DC"]));
        assert_eq!(out["track"]["artist_display"], "AC/DC");
        assert_eq!(out["track"]["title"], "You Shook Me All Night Long");
        assert_eq!(out["track"]["album"], "ROCK ANTENNE");
        assert_eq!(out["track"]["genre"], json!(["Rock"]));
    }

    #[test]
    fn state_track_is_null_when_nothing_playing() {
        let m = MockProviders::default(); // empty path
        let out = run("now_playing_state", json!({}), &m).unwrap();
        assert!(out["track"].is_null());
    }

    #[test]
    fn details_parses_numeric_fields() {
        let m = MockProviders {
            track_details: TrackDetails {
                play_count: "17".into(),
                bitrate: "320".into(),
                publisher: "Label".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let out = run("now_playing_details", json!({}), &m).unwrap();
        assert_eq!(out["play_count"], 17);
        assert_eq!(out["bitrate"], 320);
        assert_eq!(out["publisher"], "Label");
    }

    /// A size is bytes and a date is ISO, not MusicBee's text in the PC's locale
    /// ("7,4 MB", "11/05/2013 09:23"), which a client cannot read reliably.
    #[test]
    fn details_types_sizes_dates_and_the_album_rating() {
        let m = MockProviders {
            track_details: TrackDetails {
                size: "7,4 MB".into(),
                size_bytes: 7_759_462,
                date_modified: "11/05/2013 09:23".into(),
                date_modified_utc: "2013-05-11T07:23:00Z".into(),
                last_played: "Unknown".into(),
                rating_album: "4,5".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let out = run("now_playing_details", json!({}), &m).unwrap();
        assert_eq!(out["size"], 7_759_462);
        assert_eq!(out["date_modified"], "2013-05-11T07:23:00Z");
        assert!(out["last_played"].is_null());
        assert_eq!(out["rating_album"], 4.5);
        assert!(out.get("composer").is_none(), "composer is on the track");
    }

    /// MusicBee writes these with units, so a plain integer parse read them all as null.
    #[test]
    fn details_read_the_audio_format_from_musicbee_text() {
        assert_eq!(bitrate_kbps("320k"), Some(320));
        assert_eq!(bitrate_kbps("184k VBR"), Some(184));
        assert_eq!(bitrate_kbps("1,411k"), Some(1411));
        assert_eq!(bitrate_kbps("1.411k"), Some(1411));
        assert_eq!(sample_rate_hz("44.1 kHz"), Some(44_100));
        assert_eq!(sample_rate_hz("44,1 kHz"), Some(44_100));
        assert_eq!(sample_rate_hz("48000"), Some(48_000));
        assert_eq!(channel_count("Joint Stereo"), Some(2));
        assert_eq!(channel_count("Mono"), Some(1));
        assert_eq!(channel_count("6"), Some(6));
        assert_eq!(channel_count("5.1"), Some(6));
        assert_eq!(bitrate_kbps(""), None);
        assert_eq!(channel_count(""), None);
    }

    #[test]
    fn details_of_a_stream_have_no_size() {
        let m = MockProviders {
            track_details: TrackDetails {
                size_bytes: -1,
                ..Default::default()
            },
            ..Default::default()
        };
        let out = run("now_playing_details", json!({}), &m).unwrap();
        assert!(out["size"].is_null());
        assert!(out["rating_album"].is_null());
    }

    #[test]
    fn seek_sets_and_reads_back() {
        let m = MockProviders {
            position: PlaybackPositionResponse {
                current: 5_000,
                total: 200_000,
            },
            ..Default::default()
        };
        let out = run("now_playing_seek", json!({ "position_ms": 5000 }), &m).unwrap();
        assert_eq!(out["position_ms"], 5_000);
        assert!(m.recorded().contains(&"set_position(5000)".to_string()));
    }

    fn playing(path: &str) -> MockProviders {
        MockProviders {
            track_info: TrackInfo {
                path: path.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn unavailable_or_invalid_readback_does_not_confirm_a_clear() {
        for raw in ["", "bad", "6"] {
            let error = rating_reply(TrackRating::Bomb, raw).unwrap_err();
            assert_eq!(error.code, ErrorCode::Internal);
        }
    }

    #[test]
    fn set_rating_formats_and_clears() {
        for (rating, stored) in [
            (json!(0.0), "0"),
            (json!(0.5), "0.5"),
            (json!(5.0), "5"),
            (json!(4.0), "4"),
            (json!(3.5), "3.5"),
            (Value::Null, ""),
        ] {
            let m = playing("song.mp3");
            let out = run(
                "now_playing_set_rating",
                json!({"src":"song.mp3","rating":rating}),
                &m,
            )
            .unwrap();
            assert_eq!(out["rating"], rating);
            assert_eq!(m.recorded(), [format!("write_rating(song.mp3,{stored})")]);
        }
    }

    #[test]
    fn both_rating_edits_require_the_displayed_file_and_never_retarget() {
        for (op, mut data) in [
            ("now_playing_set_rating", json!({"rating":4})),
            ("now_playing_set_lfm", json!({"lfm_status":"ban"})),
        ] {
            let m = playing("new.mp3");
            assert_eq!(
                run(op, data.clone(), &m).unwrap_err().code,
                ErrorCode::MissingField
            );
            for (src, code) in [
                ("", ErrorCode::InvalidField),
                ("old.mp3", ErrorCode::StaleTrack),
                ("https://radio", ErrorCode::PreconditionFailed),
                ("album.CUE", ErrorCode::PreconditionFailed),
            ] {
                data["src"] = json!(src);
                assert_eq!(run(op, data.clone(), &m).unwrap_err().code, code);
            }
            assert!(m.recorded().is_empty());
            data["src"] = json!("old.mp3");
            let empty = playing("");
            assert_eq!(
                run(op, data, &empty).unwrap_err().code,
                ErrorCode::StaleTrack
            );
            assert!(empty.recorded().is_empty());
        }
    }

    #[test]
    fn missing_or_invalid_rating_never_writes() {
        let m = playing("song.mp3");
        let op = "now_playing_set_rating";
        let err = run(op, json!({"src":"song.mp3"}), &m).unwrap_err();
        assert_eq!(err.code, ErrorCode::MissingField);
        for rating in [json!(-1), json!(5.5), json!(3.25), json!("0"), json!(false)] {
            let err = run(op, json!({"src":"song.mp3","rating":rating}), &m).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidField);
        }
        assert!(m.recorded().is_empty());
    }

    #[test]
    fn set_lfm_maps_status_and_rejects_bad() {
        let m = playing("song.mp3");
        for status in ["love", "ban", "normal"] {
            let out = run(
                "now_playing_set_lfm",
                json!({"src":"song.mp3","lfm_status":status}),
                &m,
            )
            .unwrap();
            assert_eq!(out["lfm_status"], status);
        }
        let bad = run("now_playing_set_lfm", json!({ "lfm_status": "meh" }), &m).unwrap_err();
        assert_eq!(bad.code, ErrorCode::InvalidField);
    }

    #[test]
    fn lyrics_op_parses_provider_text() {
        let m = MockProviders {
            lyrics: Lyrics {
                status: 200,
                lyrics: "[00:01.00] hi".into(),
            },
            ..Default::default()
        };
        let out = run("now_playing_lyrics", json!({}), &m).unwrap();
        assert_eq!(out["type"], "synced");
        assert_eq!(out["lines"][0]["text"], "hi");
    }

    #[test]
    fn unknown_op_is_not_in_this_domain() {
        let m = MockProviders::default();
        assert!(dispatch("player_status", &json!({}), &Ctx::new(&m)).is_none());
    }

    #[test]
    fn every_advertised_op_dispatches() {
        let m = MockProviders::default();
        for op in OPS {
            assert!(
                dispatch(op, &json!({ "position_ms": 0, "rating": 0, "lfm_status": "normal", "tag": "x", "value": "y" }), &Ctx::new(&m)).is_some(),
                "advertised op {op} is not dispatched"
            );
        }
    }
}
