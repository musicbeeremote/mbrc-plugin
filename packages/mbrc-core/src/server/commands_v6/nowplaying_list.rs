//! V6 now-playing LIST domain: the play queue.
//!
//! Per #118 §7 this is ONE canonical list, with no `client_type` fork - the V4
//! ordered/sequential and album-drop quirks dissolve - plus play / remove / move
//! / clear / play-a-match and queueing. Mutations key on `order`, guarded by the list
//! `version`; removal takes a batch of them (#110).
//!
//! Two views, selected by `up_next`: the default FULL list in list order,
//! already-played tracks included, and the shuffle-aware play order from the
//! current track, which drops them. Every item carries three indices:
//!
//! - `order`, the absolute storage index, and the key every mutation consumes.
//! - `position`, the 0-based rank within the presented window.
//! - `play_position`, the rank in shuffle play order (0 = current), or -1 for an
//!   already-played track.
//!
//! One view that is both play order and keeps already-played is impossible:
//! `GetNextIndex` is forward-only, so a played track's play order is
//! unrecoverable - hence the -1 rather than a reordered full list.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use serde_json::Value;

use super::{
    Ctx, Empty, OpResult, Page, V6Error, host_error, opt_bool, page_args, reply, req_i64, req_str,
    track,
};
use crate::cover::store::CoverStore;
use crate::metadata_cache::MetadataCache;
use crate::nowplaying::NowPlayingCache;
use crate::protocol::messages::NowPlayingOrder;
use crate::providers::prelude::*;
use mbrc_wire::v6::ErrorCode;

/// The op names this domain serves (advertised in the handshake capabilities).
pub const OPS: &[&str] = &[
    "now_playing_list",
    "now_playing_list_play",
    "now_playing_list_remove",
    "now_playing_list_move",
    "now_playing_list_clear",
    "now_playing_list_play_match",
    "now_playing_queue",
];

/// Dispatch a now-playing-list op. `None` if `op` is not in this domain.
pub fn dispatch(op: &str, data: &Value, ctx: &Ctx) -> Option<OpResult> {
    let Ctx {
        providers: p,
        now_playing,
        cover_store,
        metadata_cache: cache,
        ..
    } = *ctx;
    if !OPS.contains(&op) {
        return None;
    }
    let _guard = now_playing.map(NowPlayingCache::lock_queue);
    Some(match op {
        "now_playing_list" => list(data, p, now_playing, cover_store, cache),
        "now_playing_list_play" => play(data, p, now_playing),
        "now_playing_list_remove" => remove(data, p, now_playing),
        "now_playing_list_move" => move_items(data, p, now_playing),
        "now_playing_list_clear" => clear(data, p, now_playing),
        "now_playing_list_play_match" => play_match(data, p, now_playing),
        _ => return None,
    })
}

/// The now-playing queue as a `Page` of canonical tracks.
///
/// The two views and the three per-item indices are described on the module.
///
/// Under `up_next`, `total` is the length of the play order rather than what the
/// host's ordered page reports, which counts only the window it served: a client
/// paging that view was told it held everything after its first page.
fn list(
    data: &Value,
    p: &dyn Providers,
    now_playing: Option<&NowPlayingCache>,
    store: Option<&CoverStore>,
    cache: Option<&MetadataCache>,
) -> OpResult {
    let (offset, limit) = page_args(data)?;
    let up_next = opt_bool(data, "up_next")?.unwrap_or(false);
    let totals = opt_bool(data, "totals")?.unwrap_or(false);
    let version = list_version(now_playing);
    let page = if up_next {
        p.now_playing_list_ordered(offset as i32, limit as i32)
    } else {
        p.now_playing_list(offset as i32, limit as i32)
    }
    .map_err(host_error)?;

    let order = p.now_playing_list_order().map_err(host_error)?;
    let play_rank = play_ranks(&order);
    let total = if up_next {
        order.slots.len()
    } else {
        page.total.max(0) as usize
    };

    // A path the library cannot resolve (a queued external file) falls back to
    // its basic fields.
    let paths: Vec<String> = page
        .data
        .iter()
        .map(|t| t.path.clone())
        .filter(|p| !p.is_empty())
        .collect();
    let by_path = track::tags_by_path(p, cache, &paths)?;

    let covers = track::Covers::new(store, p);
    let items = page
        .data
        .iter()
        .enumerate()
        .map(|(i, npt)| {
            let track = match by_path.get(npt.path.as_str()) {
                Some(t) => track::Track::cached(t, covers.cached(t)),
                None => track::Track::basic(npt),
            };
            let rank = offset + i as i64;
            // The up-next walk carries each storage index in `index`; in list
            // order the display rank already is that index.
            let order = if up_next { npt.index as i64 } else { rank };
            let play_position = if up_next {
                rank
            } else {
                play_rank.get(&(order as i32)).copied().unwrap_or(-1)
            };
            QueueItem {
                track,
                order,
                position: rank,
                play_position,
            }
        })
        .collect();
    let total_duration_ms = if totals {
        Some(run_time_ms(p, cache, up_next, &order)?)
    } else {
        None
    };
    ensure_current(&version, now_playing)?;
    reply(&QueuePage {
        page: Page {
            total,
            offset,
            items,
        },
        version,
        total_duration_ms,
    })
}

/// A queue row: the canonical track and its three indices.
#[derive(Serialize)]
struct QueueItem<'a> {
    #[serde(flatten)]
    track: track::Track<'a>,
    order: i64,
    position: i64,
    play_position: i64,
}

#[derive(Serialize)]
struct QueuePage<'a> {
    #[serde(flatten)]
    page: Page<QueueItem<'a>>,
    version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_duration_ms: Option<i64>,
}

/// How long the view runs, in milliseconds: the whole queue, or everything left
/// to play under `up_next`.
///
/// Opt-in because it is the answer a window cannot give: it reads the tags of
/// the whole list, which the cache makes cheap after the first time. The paths
/// come from the view that was asked for, so the sum describes what the client
/// is looking at rather than a longer list it cannot see. A track the host
/// reports no duration for counts as nothing; there is no better guess.
fn run_time_ms(
    p: &dyn Providers,
    cache: Option<&MetadataCache>,
    up_next: bool,
    order: &NowPlayingOrder,
) -> Result<i64, V6Error> {
    let paths = if up_next {
        order.paths.clone()
    } else {
        p.now_playing_list_paths().map_err(host_error)?
    };
    Ok(track::tags_for_paths(p, cache, &paths)?
        .iter()
        .map(|t| t.duration_ms.unwrap_or(0))
        .sum())
}

/// The version a page is served with, and the one a mutation is checked against.
///
/// `"0"` without a cache, which is the test and no-runtime path: a server that
/// cannot track changes reports the same version forever, so a client's guard
/// never fires spuriously.
fn list_version(now_playing: Option<&NowPlayingCache>) -> String {
    now_playing.map_or_else(|| "0".to_owned(), NowPlayingCache::list_token)
}

/// Checks the required `version` against the queue's, then runs the mutation.
///
/// A client whose queue moved since it read the `version` is refused
/// `stale_list` rather than mutating a slot that no longer holds what it saw.
/// The bump is here, not left to MusicBee's asynchronous notification, which a
/// mutate-then-read would outrun.
fn guarded(
    data: &Value,
    now_playing: Option<&NowPlayingCache>,
    mutate: impl FnOnce() -> crate::providers::HostResult<()>,
) -> OpResult {
    check_version(data, now_playing)?;
    apply_batch(now_playing, std::iter::once_with(mutate))
}

/// Refuses `stale_list` when the request carries a `version` the queue has moved past.
fn check_version(data: &Value, now_playing: Option<&NowPlayingCache>) -> Result<(), V6Error> {
    ensure_current(req_str(data, "version")?, now_playing)
}

fn ensure_current(version: &str, now_playing: Option<&NowPlayingCache>) -> Result<(), V6Error> {
    if version != list_version(now_playing) {
        return Err(V6Error::new(
            ErrorCode::StaleList,
            "the now-playing list changed; re-read it and retry",
        ));
    }
    Ok(())
}

fn bump_version(now_playing: Option<&NowPlayingCache>) {
    if let Some(cache) = now_playing {
        cache.bump_list_version();
    }
}

/// Storage index to shuffle play rank, for the list-order view.
///
/// The walk's ordinal is the play rank; a track missing from it has been played
/// and gets -1 at the call site.
fn play_ranks(order: &NowPlayingOrder) -> HashMap<i32, i64> {
    order
        .slots
        .iter()
        .enumerate()
        .map(|(rank, position)| (*position, rank as i64))
        .collect()
}

/// The queue's length, once the request's `version` is known to be current.
fn current_len(
    data: &Value,
    p: &dyn Providers,
    now_playing: Option<&NowPlayingCache>,
) -> Result<usize, V6Error> {
    check_version(data, now_playing)?;
    let len = p.now_playing_list_paths().map_err(host_error)?.len();
    check_version(data, now_playing)?;
    Ok(len)
}

/// `order` as a storage slot of a `len`-track queue, or `invalid_field` on
/// `field`; the one bounds rule play, remove and move share.
fn slot_within(field: &str, order: i64, len: usize) -> Result<i32, V6Error> {
    usize::try_from(order)
        .ok()
        .filter(|&o| o < len)
        .and_then(|o| i32::try_from(o).ok())
        .ok_or_else(|| {
            V6Error::field(
                ErrorCode::InvalidField,
                field,
                format!("order {order} is outside a {len}-track queue"),
            )
        })
}

fn play(data: &Value, p: &dyn Providers, now_playing: Option<&NowPlayingCache>) -> OpResult {
    let order = req_i64(data, "order")?;
    let slot = slot_within("order", order, current_len(data, p, now_playing)?)?;
    guarded(data, now_playing, || p.play_list_item(slot))
}

/// Removes every slot in `orders` (#110), highest first so an earlier removal
/// never shifts a slot still to go.
///
/// The whole batch is checked before anything is removed. A host failure part
/// way through still moves the version: some slots may already be gone.
fn remove(data: &Value, p: &dyn Providers, now_playing: Option<&NowPlayingCache>) -> OpResult {
    let orders = orders_highest_first(data, "orders")?;
    slot_within(
        "orders",
        orders[0].into(),
        current_len(data, p, now_playing)?,
    )?;
    apply_batch(
        now_playing,
        orders.into_iter().map(|order| p.remove_list_item(order)),
    )
}

fn apply_batch(
    cache: Option<&NowPlayingCache>,
    steps: impl Iterator<Item = crate::providers::HostResult<()>>,
) -> OpResult {
    use crate::providers::HostError;
    let result = steps.enumerate().try_for_each(|(index, step)| {
        step.map_err(|error| {
            if index > 0 || matches!(error, HostError::Failed(_)) {
                HostError::QueueUncertain
            } else {
                error
            }
        })
    });
    bump_version(cache);
    result.map_err(host_error)?;
    reply(&Empty {})
}

/// The slots named by `field`, validated and sorted descending.
///
/// A repeated order is refused rather than collapsed: removing slot 5 twice
/// removes two different tracks, so the request cannot mean what it says.
pub(super) fn orders_highest_first(data: &Value, field: &str) -> Result<Vec<i32>, V6Error> {
    let invalid = |message: String| V6Error::field(ErrorCode::InvalidField, field, message);
    let raw = match data.get(field) {
        None => return Err(super::missing_field(field)),
        Some(Value::Array(raw)) if !raw.is_empty() => raw,
        Some(_) => return Err(invalid(format!("{field} must be a non-empty array"))),
    };
    let mut orders = raw
        .iter()
        .map(|v| {
            v.as_i64()
                .filter(|o| (0..=i64::from(i32::MAX)).contains(o))
                .map(|o| o as i32)
                .ok_or_else(|| invalid(format!("{field} must hold non-negative integers")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    orders.sort_unstable_by(|a, b| b.cmp(a));
    if orders.windows(2).any(|w| w[0] == w[1]) {
        return Err(invalid(format!("{field} must not repeat")));
    }
    Ok(orders)
}

/// Lifts the slots in `orders` out, keeping their own order, and puts them back
/// so the first lands at `to`, the shape `playlist_move_tracks` takes.
///
/// MusicBee moves one slot per call, so a batch is one call per slot that has to
/// move. A host failure part way through still moves the version.
fn move_items(data: &Value, p: &dyn Providers, now_playing: Option<&NowPlayingCache>) -> OpResult {
    let mut orders = orders_highest_first(data, "orders")?;
    orders.reverse();
    let to = req_i64(data, "to")?;
    let len = current_len(data, p, now_playing)?;
    slot_within("orders", orders[orders.len() - 1].into(), len)?;
    let room = len - orders.len();
    if !(0..=room as i64).contains(&to) {
        return Err(V6Error::field(
            ErrorCode::InvalidField,
            "to",
            format!("to must be 0..={room} when moving {} tracks", orders.len()),
        ));
    }
    let moves = single_moves(len, &orders, to as usize);
    let moves = crate::server::shared_handlers::moves_around_playing(
        &moves,
        crate::server::shared_handlers::playing_index(p),
        len as i32,
    );
    check_version(data, now_playing)?;
    apply_batch(
        now_playing,
        moves
            .into_iter()
            .map(|(from, to)| p.move_list_item(from, to)),
    )
}

/// The one-slot moves, each `(from, to)` with `to` the slot it lands in, that
/// lift `orders` (ascending) out of a `len`-slot list and put them back so the
/// first lands at `to`.
///
/// Each lifted slot goes in right after the one placed before it, the first
/// before the `to`-th slot that stays, so the slots that stay never reorder.
fn single_moves(len: usize, orders: &[i32], to: usize) -> Vec<(i32, i32)> {
    let lifted: HashSet<i32> = orders.iter().copied().collect();
    let mut slots: Vec<i32> = (0..len as i32).collect();
    let mut moves = Vec::new();
    let mut placed: Option<i32> = None;
    for &item in orders {
        let Some(from) = slots.iter().position(|&s| s == item) else {
            continue;
        };
        slots.remove(from);
        let dest = match placed {
            Some(prev) => slots.iter().position(|&s| s == prev).map_or(0, |i| i + 1),
            None => slots
                .iter()
                .enumerate()
                .filter(|(_, s)| !lifted.contains(s))
                .nth(to)
                .map_or(slots.len(), |(i, _)| i),
        };
        slots.insert(dest, item);
        if from != dest {
            moves.push((from as i32, dest as i32));
        }
        placed = Some(item);
    }
    moves
}

/// Empties the queue. Takes the same optional `version` as the other mutations,
/// so a client that read a list and means to discard *that* list says so.
fn clear(data: &Value, p: &dyn Providers, now_playing: Option<&NowPlayingCache>) -> OpResult {
    guarded(data, now_playing, || p.clear_list())
}

fn play_match(data: &Value, p: &dyn Providers, now_playing: Option<&NowPlayingCache>) -> OpResult {
    let query = req_str(data, "query")?;
    apply_batch(now_playing, std::iter::once_with(|| p.search_list(query)))
}

#[cfg(test)]
mod tests {
    use super::super::dispatch;
    use super::super::spelling::V6Name;
    use crate::protocol::messages::QueueType;
    use serde_json::json;

    use super::*;
    use crate::protocol::messages::NowPlayingListTrack;
    use crate::protocol::messages::Page;
    use crate::protocol::messages::TrackTags;
    use crate::providers::MockProviders;

    /// The play order as the host reports it: storage index and path per step.
    fn order(steps: &[(&str, i32)]) -> NowPlayingOrder {
        NowPlayingOrder {
            slots: steps.iter().map(|(_, i)| *i).collect(),
            paths: steps.iter().map(|(p, _)| (*p).to_string()).collect(),
        }
    }

    /// A host whose queue holds `len` tracks.
    fn queue_of(len: usize) -> MockProviders {
        MockProviders {
            now_playing_list_paths: (0..len).map(|i| format!("{i}.mp3")).collect(),
            ..Default::default()
        }
    }

    fn npt(path: &str, position: i32) -> NowPlayingListTrack {
        NowPlayingListTrack {
            path: path.into(),
            title: format!("title-{position}"),
            index: position,
            ..Default::default()
        }
    }

    #[test]
    fn list_emits_canonical_tracks_with_order() {
        let m = MockProviders {
            now_playing_list: Page {
                total: 2,
                offset: 0,
                limit: 0,
                data: vec![npt("a.mp3", 0), npt("b.mp3", 1)],
            },
            // Forward play order = only b remains upcoming (storage index 1),
            // so a (storage 0) is already played -> play_position -1.
            now_playing_list_order: order(&[("b.mp3", 1)]),
            tracks_detailed: vec![TrackTags {
                src: "a.mp3".into(),
                title: "Resolved A".into(),
                duration: "3:00".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let out = dispatch("now_playing_list", &json!({}), &Ctx::new(&m))
            .unwrap()
            .unwrap();
        assert_eq!(out["total"], 2);
        // Default view sources the FULL list (storage order).
        assert!(m.recorded().contains(&"now_playing_list".to_string()));
        // First item resolved to full tags; order == position == storage index 0.
        assert_eq!(out["items"][0]["title"], "Resolved A");
        assert_eq!(out["items"][0]["duration_ms"], 180_000);
        assert_eq!(out["items"][0]["order"], 0);
        assert_eq!(out["items"][0]["position"], 0);
        assert_eq!(out["items"][0]["play_position"], -1); // already played
        // Second item unresolved -> basic-field fallback; order == position == 1.
        assert_eq!(out["items"][1]["title"], "title-1");
        assert_eq!(out["items"][1]["src"], "b.mp3");
        assert_eq!(out["items"][1]["order"], 1);
        assert_eq!(out["items"][1]["position"], 1);
        assert_eq!(out["items"][1]["play_position"], 0); // next up
    }

    #[test]
    fn up_next_uses_ordered_source_with_index_order() {
        // The ordered (shuffle) source carries the true storage index in
        // `position`; those become `order` while `position` is the display rank.
        let m = MockProviders {
            now_playing_list_ordered: Page {
                total: 2,
                offset: 0,
                limit: 0,
                data: vec![npt("x.mp3", 5), npt("y.mp3", 2)],
            },
            now_playing_list_order: order(&[("x.mp3", 5), ("y.mp3", 2)]),
            ..Default::default()
        };
        let out = dispatch(
            "now_playing_list",
            &json!({ "up_next": true }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        assert!(
            m.recorded()
                .contains(&"now_playing_list_ordered".to_string())
        );
        // order = the (non-contiguous) storage index; position = the rank;
        // play_position == the rank (up-next IS the play order).
        assert_eq!(out["items"][0]["order"], 5);
        assert_eq!(out["items"][0]["position"], 0);
        assert_eq!(out["items"][0]["play_position"], 0);
        assert_eq!(out["items"][1]["order"], 2);
        assert_eq!(out["items"][1]["position"], 1);
        assert_eq!(out["items"][1]["play_position"], 1);
    }

    /// The host's ordered page counts what it served, so a limited up-next page
    /// used to report its own size as the total and a client stopped paging.
    #[test]
    fn up_next_counts_the_whole_play_order_not_the_page() {
        let m = MockProviders {
            now_playing_list_ordered: Page {
                total: 2,
                offset: 0,
                limit: 2,
                data: vec![npt("x.mp3", 5), npt("y.mp3", 2)],
            },
            now_playing_list_order: order(&[("x.mp3", 5), ("y.mp3", 2), ("z.mp3", 7)]),
            ..Default::default()
        };
        let out = dispatch(
            "now_playing_list",
            &json!({ "up_next": true, "limit": 2 }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        assert_eq!(out["total"], 3);
        assert_eq!(out["items"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn default_view_offsets_order_position_and_play_position() {
        // A page at offset 5: order/position are the absolute storage indices
        // (offset + i), and play_position is looked up by that order.
        let m = MockProviders {
            now_playing_list: Page {
                total: 20,
                offset: 5,
                limit: 2,
                data: vec![npt("f.mp3", 5), npt("g.mp3", 6)],
            },
            // Play order: g (storage 6) is current, f (storage 5) is next.
            now_playing_list_order: order(&[("g.mp3", 6), ("f.mp3", 5)]),
            ..Default::default()
        };
        let out = dispatch(
            "now_playing_list",
            &json!({ "offset": 5, "limit": 2 }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        assert_eq!(out["offset"], 5);
        assert_eq!(out["items"][0]["order"], 5); // offset + 0
        assert_eq!(out["items"][0]["position"], 5);
        assert_eq!(out["items"][0]["play_position"], 1); // storage 5 -> play rank 1
        assert_eq!(out["items"][1]["order"], 6); // offset + 1
        assert_eq!(out["items"][1]["position"], 6);
        assert_eq!(out["items"][1]["play_position"], 0); // storage 6 -> current
    }

    /// The mutations key on `order` - the value the list items carry - so a
    /// client passes back exactly what it read.
    #[test]
    fn play_remove_move_call_providers() {
        let m = queue_of(5);
        dispatch(
            "now_playing_list_play",
            &json!({ "order": 3, "version": "0" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        dispatch(
            "now_playing_list_remove",
            &json!({ "orders": [2], "version": "0" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        dispatch(
            "now_playing_list_move",
            &json!({ "orders": [1], "to": 3, "version": "0" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        let calls = m.recorded();
        assert!(calls.contains(&"play_list_item(3)".to_string()));
        assert!(calls.contains(&"remove_list_item(2)".to_string()));
        assert!(calls.iter().any(|c| c.starts_with("move_list_item")));
    }

    #[test]
    fn queue_maps_mode_and_passes_srcs() {
        let m = MockProviders {
            track_paths: vec!["x.mp3".into(), "y.mp3".into()],
            ..Default::default()
        };
        dispatch(
            "now_playing_queue",
            &json!({ "srcs": ["x.mp3", "y.mp3"], "mode": "now" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        assert!(m.recorded().iter().any(|c| c.starts_with("queue")));
    }

    /// A misspelled mode used to queue to `next` silently; a closed enum's
    /// unknown value is rejected, not coerced (#118 §2.1).
    #[test]
    fn queue_without_a_mode_queues_nothing() {
        let m = MockProviders {
            track_paths: vec!["x.mp3".into()],
            ..Default::default()
        };
        let err = dispatch(
            "now_playing_queue",
            &json!({ "srcs": ["x.mp3"] }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::MissingField);
        assert_eq!(err.field.as_deref(), Some("mode"));
        assert!(!m.recorded().iter().any(|c| c.starts_with("queue")));
    }

    #[test]
    fn queue_unknown_mode_is_invalid_field() {
        let m = MockProviders::default();
        let err = dispatch(
            "now_playing_queue",
            &json!({ "srcs": ["x.mp3"], "mode": "nowish" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidField);
        assert!(!m.recorded().iter().any(|c| c.starts_with("queue")));
    }

    #[test]
    fn queue_missing_srcs_is_missing_field() {
        let m = MockProviders::default();
        let err = dispatch("now_playing_queue", &json!({}), &Ctx::new(&m))
            .unwrap()
            .unwrap_err();
        assert_eq!(err.code, mbrc_wire::v6::ErrorCode::MissingField);
    }

    #[test]
    fn play_bad_order_is_invalid_or_missing() {
        let m = MockProviders::default();
        let err = dispatch("now_playing_list_play", &json!({}), &Ctx::new(&m))
            .unwrap()
            .unwrap_err();
        assert_eq!(err.code, mbrc_wire::v6::ErrorCode::MissingField);
    }

    #[test]
    fn play_refuses_an_order_outside_the_queue_like_remove_and_move() {
        let m = queue_of(3);
        for order in [-1, 3, i64::from(i32::MAX) + 1] {
            let err = dispatch(
                "now_playing_list_play",
                &json!({ "order": order, "version": "0" }),
                &Ctx::new(&m),
            )
            .unwrap()
            .unwrap_err();
            assert_eq!(
                err.code,
                mbrc_wire::v6::ErrorCode::InvalidField,
                "order {order}"
            );
        }
        assert!(!m.recorded().iter().any(|c| c.starts_with("play_list_item")));
    }

    /// `add-all` is the V4 wire spelling, parsed by the V4 codec and present in
    /// the shipped goldens. V6 is snake_case (#118 §4), and accepting the V4
    /// spelling here would let it leak back in unnoticed.
    #[test]
    fn the_v4_queue_spelling_is_not_accepted_by_v6() {
        assert!(QueueType::from_v6("add-all").is_err());
    }

    /// The sum covers the whole queue, not the page: a client showing how long
    /// the queue runs is not asking about the rows it happens to have read.
    #[test]
    fn the_run_time_sums_the_whole_queue_and_only_when_asked() {
        let m = MockProviders {
            now_playing_list: Page {
                total: 2,
                offset: 0,
                limit: 1,
                data: vec![npt("a.mp3", 0)],
            },
            now_playing_list_paths: vec!["a.mp3".into(), "b.mp3".into()],
            tracks_detailed: vec![
                TrackTags {
                    src: "a.mp3".into(),
                    duration: "3:00".into(),
                    ..Default::default()
                },
                TrackTags {
                    src: "b.mp3".into(),
                    duration: "1:30".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let out = dispatch(
            "now_playing_list",
            &json!({ "limit": 1, "totals": true }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        assert_eq!(out["total_duration_ms"], 270_000);

        let out = dispatch("now_playing_list", &json!({ "limit": 1 }), &Ctx::new(&m))
            .unwrap()
            .unwrap();
        assert!(out["total_duration_ms"].is_null());
    }

    /// Up next drops the tracks already played, so its run time must come from
    /// the same walk its `total` does rather than from the whole queue.
    #[test]
    fn the_up_next_run_time_covers_the_walk_rather_than_the_queue() {
        let m = MockProviders {
            now_playing_list_order: order(&[("b.mp3", 1)]),
            now_playing_list_paths: vec!["a.mp3".into(), "b.mp3".into()],
            tracks_detailed: vec![
                TrackTags {
                    src: "a.mp3".into(),
                    duration: "3:00".into(),
                    ..Default::default()
                },
                TrackTags {
                    src: "b.mp3".into(),
                    duration: "1:30".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let out = dispatch(
            "now_playing_list",
            &json!({ "up_next": true, "totals": true }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        assert_eq!(out["total_duration_ms"], 90_000);
    }

    /// The page carries the version its `order`s belong to, so a client can
    /// hand it back and be told the list moved.
    #[test]
    fn the_page_carries_the_list_version() {
        let providers: std::sync::Arc<dyn Providers> =
            std::sync::Arc::new(MockProviders::default());
        let cache = NowPlayingCache::new(providers);
        let m = MockProviders::default();
        let page_version = || {
            dispatch(
                "now_playing_list",
                &json!({}),
                &Ctx {
                    now_playing: Some(&cache),
                    ..Ctx::new(&m)
                },
            )
            .unwrap()
            .unwrap()["version"]
                .clone()
        };

        let before = page_version();
        assert!(before.is_string(), "{before}");
        assert_eq!(before, json!(cache.list_token()));
        cache.bump_list_version();
        assert_ne!(page_version(), before);
    }

    /// The count restarts with MusicBee, so a version a client kept across a
    /// restart must not match the new queue at the same count.
    #[test]
    fn a_version_from_before_a_restart_never_matches() {
        let providers: std::sync::Arc<dyn Providers> =
            std::sync::Arc::new(MockProviders::default());
        let before = NowPlayingCache::new(std::sync::Arc::clone(&providers));
        let after = NowPlayingCache::new(providers);
        assert_eq!(before.list_version(), after.list_version());
        assert_ne!(before.list_token(), after.list_token());
    }

    /// The guard is what makes the version worth carrying: without it a remove
    /// racing a queue change deletes whatever now sits at that index.
    #[test]
    fn a_mutation_against_a_stale_version_is_refused() {
        let providers: std::sync::Arc<dyn Providers> =
            std::sync::Arc::new(MockProviders::default());
        let cache = NowPlayingCache::new(providers);
        let read = cache.list_token();
        cache.bump_list_version();
        let m = queue_of(5);

        let err = dispatch(
            "now_playing_list_remove",
            &json!({ "orders": [2], "version": read }),
            &Ctx {
                now_playing: Some(&cache),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::StaleList);
        assert!(
            !m.recorded()
                .iter()
                .any(|c| c.starts_with("remove_list_item"))
        );
    }

    #[test]
    fn play_rejects_a_queue_changed_during_lookup() {
        let (m, cache) = queue_changing_during_lookup();
        let data = json!({ "order": 1, "version": cache.list_token() });
        let err = play(&data, &m, Some(&cache)).unwrap_err();
        assert_eq!(err.code, ErrorCode::StaleList);
        assert_eq!(m.recorded(), ["now_playing_list_paths"]);
    }

    #[test]
    fn a_mutation_with_the_current_version_runs_and_bumps_it() {
        let providers: std::sync::Arc<dyn Providers> =
            std::sync::Arc::new(MockProviders::default());
        let cache = NowPlayingCache::new(providers);
        let m = queue_of(5);

        dispatch(
            "now_playing_list_remove",
            &json!({ "orders": [2], "version": cache.list_token() }),
            &Ctx {
                now_playing: Some(&cache),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap();
        assert!(m.recorded().contains(&"remove_list_item(2)".to_string()));
        // Bumped by the mutation itself: MusicBee's notification is async, and a
        // read in between would otherwise serve a version already spent.
        assert_eq!(cache.list_version(), 1);
    }

    /// An `order` only means what the client read while the queue is unchanged,
    /// so no mutation runs without the `version` it was read at.
    #[test]
    fn a_mutation_without_a_version_is_refused_and_touches_nothing() {
        let m = queue_of(5);
        for (op, data) in [
            ("now_playing_list_play", json!({ "order": 1 })),
            ("now_playing_list_remove", json!({ "orders": [2] })),
            ("now_playing_list_move", json!({ "orders": [1], "to": 3 })),
            ("now_playing_list_clear", json!({})),
        ] {
            let err = dispatch(op, &data, &Ctx::new(&m)).unwrap().unwrap_err();
            assert_eq!(err.code, ErrorCode::MissingField, "{op}");
            assert_eq!(err.field.as_deref(), Some("version"), "{op}");
        }
        assert!(
            m.recorded().iter().all(|c| !c.contains("list")),
            "{:?}",
            m.recorded()
        );
    }

    #[test]
    fn a_single_interrupted_edit_invalidates_the_queue_and_requests_a_refresh() {
        let cache = NowPlayingCache::new(std::sync::Arc::new(MockProviders::default()));
        let version = cache.list_token();
        let err = guarded(&json!({"version":version}), Some(&cache), || {
            Err(crate::providers::HostError::Failed("interrupted".into()))
        })
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::QueueUncertain);
        assert_ne!(cache.list_token(), version);
    }

    #[test]
    fn clearing_empties_the_queue_and_bumps_the_version() {
        let providers: std::sync::Arc<dyn Providers> =
            std::sync::Arc::new(MockProviders::default());
        let cache = NowPlayingCache::new(providers);
        let m = MockProviders::default();

        let data = dispatch(
            "now_playing_list_clear",
            &json!({ "version": cache.list_token() }),
            &Ctx {
                now_playing: Some(&cache),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(data, json!({}));
        assert!(m.recorded().contains(&"clear_list()".to_string()));
        assert_eq!(cache.list_version(), 1);
    }

    /// Discarding a queue is the mutation a client is least able to undo, so it
    /// takes the same guard as removing one track.
    #[test]
    fn clearing_against_a_stale_version_is_refused() {
        let providers: std::sync::Arc<dyn Providers> =
            std::sync::Arc::new(MockProviders::default());
        let cache = NowPlayingCache::new(providers);
        let read = cache.list_token();
        cache.bump_list_version();
        let m = MockProviders::default();

        let err = dispatch(
            "now_playing_list_clear",
            &json!({ "version": read }),
            &Ctx {
                now_playing: Some(&cache),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::StaleList);
        assert!(m.recorded().is_empty());
    }

    fn removals(m: &MockProviders) -> Vec<String> {
        m.recorded()
            .into_iter()
            .filter(|c| c.starts_with("remove_list_item"))
            .collect()
    }

    fn remove_err(m: &MockProviders, data: Value) -> V6Error {
        dispatch("now_playing_list_remove", &data, &Ctx::new(m))
            .unwrap()
            .unwrap_err()
    }

    /// Removing slot 1 first would shift slots 3 and 5 down by one, and the batch
    /// would delete the tracks after the ones the client picked.
    #[test]
    fn a_batch_removes_the_highest_order_first() {
        let m = queue_of(6);
        dispatch(
            "now_playing_list_remove",
            &json!({ "orders": [1, 5, 3], "version": "0" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            removals(&m),
            [
                "remove_list_item(5)",
                "remove_list_item(3)",
                "remove_list_item(1)"
            ]
        );
    }

    #[test]
    fn a_batch_reaching_past_the_end_removes_nothing() {
        let m = queue_of(3);
        let err = remove_err(&m, json!({ "orders": [0, 3], "version": "0" }));
        assert_eq!(err.code, ErrorCode::InvalidField);
        assert!(removals(&m).is_empty());
    }

    #[test]
    fn a_repeated_order_is_refused() {
        let m = queue_of(6);
        let err = remove_err(&m, json!({ "orders": [2, 4, 2] }));
        assert_eq!(err.code, ErrorCode::InvalidField);
        assert!(removals(&m).is_empty());
    }

    #[test]
    fn a_removal_needs_at_least_one_valid_order() {
        let m = queue_of(6);
        assert_eq!(remove_err(&m, json!({})).code, ErrorCode::MissingField);
        for bad in [json!([]), json!([-1]), json!(["2"]), json!(2)] {
            let err = remove_err(&m, json!({ "orders": bad }));
            assert_eq!(err.code, ErrorCode::InvalidField, "orders: {bad}");
        }
        assert!(removals(&m).is_empty());
    }

    /// The slots removed before the host refused are gone, so a client holding
    /// the old version must not be allowed to aim at them again.
    #[test]
    fn a_batch_the_host_refuses_part_way_still_moves_the_version() {
        let providers: std::sync::Arc<dyn Providers> =
            std::sync::Arc::new(MockProviders::default());
        let cache = NowPlayingCache::new(providers);
        let m = MockProviders {
            refuse_remove_at: Some(2),
            ..queue_of(6)
        };

        let err = dispatch(
            "now_playing_list_remove",
            &json!({ "orders": [2, 4], "version": cache.list_token() }),
            &Ctx {
                now_playing: Some(&cache),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::QueueUncertain);
        assert_eq!(removals(&m), ["remove_list_item(4)"]);
        assert_eq!(cache.list_version(), 1);
    }

    #[test]
    fn unknown_op_is_not_in_this_domain() {
        let m = MockProviders::default();
        assert!(super::dispatch("player_status", &json!({}), &Ctx::new(&m)).is_none());
    }

    #[test]
    fn every_advertised_op_dispatches() {
        let m = MockProviders::default();
        let data = json!({ "order": 0, "orders": [0], "to": 0, "query": "q", "srcs": ["a"] });
        for op in OPS {
            assert!(
                dispatch(op, &data, &Ctx::new(&m)).is_some(),
                "advertised op {op} is not dispatched"
            );
        }
    }

    /// Applies `moves` the way MusicBee does: lift one slot, land it at `to`.
    fn applied(len: usize, moves: &[(i32, i32)]) -> Vec<i32> {
        let mut slots: Vec<i32> = (0..len as i32).collect();
        for &(from, to) in moves {
            let item = slots.remove(from as usize);
            slots.insert(to as usize, item);
        }
        slots
    }

    /// Every batch of a five-slot queue, to every destination, lands where the
    /// playlist move would put it.
    #[test]
    fn a_queue_move_lands_where_a_playlist_move_would() {
        let len = 5;
        for mask in 1u32..(1 << len) {
            let orders: Vec<i32> = (0..len as i32).filter(|i| mask & (1 << i) != 0).collect();
            for to in 0..=len - orders.len() {
                let (mut moved, mut rest): (Vec<i32>, Vec<i32>) =
                    (0..len as i32).partition(|i| orders.contains(i));
                let tail = rest.split_off(to);
                rest.append(&mut moved);
                rest.extend(tail);
                assert_eq!(
                    applied(len, &single_moves(len, &orders, to)),
                    rest,
                    "{orders:?} to {to}"
                );
            }
        }
    }

    #[test]
    fn a_queue_move_skips_a_slot_already_in_place() {
        assert!(single_moves(5, &[2], 2).is_empty());
        assert_eq!(single_moves(5, &[0], 3), [(0, 3)]);
    }

    #[test]
    fn a_queue_move_past_the_end_or_the_room_left_moves_nothing() {
        let m = queue_of(5);
        for (data, field) in [
            (json!({ "orders": [5], "to": 0, "version": "0" }), "orders"),
            (json!({ "orders": [0, 1], "to": 4, "version": "0" }), "to"),
            (json!({ "orders": [0], "to": -1, "version": "0" }), "to"),
        ] {
            let err = dispatch("now_playing_list_move", &data, &Ctx::new(&m))
                .unwrap()
                .unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidField, "{data}");
            assert_eq!(err.field.as_deref(), Some(field), "{data}");
        }
        assert!(!m.recorded().iter().any(|c| c.starts_with("move_list_item")));
    }

    /// MusicBee takes a moved track for the playing one when its move call
    /// names the playing index, and Next then skips the track asked to play next.
    #[test]
    fn a_track_moved_to_play_next_reaches_the_host_without_the_playing_index() {
        let mut m = queue_of(9);
        m.now_playing_list_ordered = Page {
            data: vec![npt("2.mp3", 2)],
            ..Default::default()
        };
        let data = json!({ "orders": [8], "to": 3, "version": "0" });
        dispatch("now_playing_list_move", &data, &Ctx::new(&m))
            .unwrap()
            .unwrap();
        let moves: Vec<String> = m
            .recorded()
            .into_iter()
            .filter(|c| c.starts_with("move_list_item"))
            .collect();
        assert_eq!(moves, ["move_list_item(8,4)", "move_list_item(3,4)"]);
    }

    fn queue_changing_during_lookup() -> (MockProviders, std::sync::Arc<NowPlayingCache>) {
        use std::sync::Arc;
        let cache = Arc::new(NowPlayingCache::new(Arc::new(MockProviders::default())));
        let changed = cache.clone();
        let mut m = queue_of(3);
        m.on_list_paths = Some(Box::new(move || changed.bump_list_version()));
        (m, cache)
    }

    #[test]
    fn remove_should_refuse_stale_slot() {
        let (m, c) = queue_changing_during_lookup();
        let result = remove(
            &json!({"orders":[1],"version":c.list_token()}),
            &m,
            Some(&c),
        );
        assert_eq!(result.unwrap_err().code, ErrorCode::StaleList);
        assert_eq!(m.recorded(), ["now_playing_list_paths"]);
    }

    #[test]
    fn move_should_refuse_stale_slot() {
        let (m, c) = queue_changing_during_lookup();
        let result = move_items(
            &json!({"orders":[1],"to":0,"version":c.list_token()}),
            &m,
            Some(&c),
        );
        assert_eq!(result.unwrap_err().code, ErrorCode::StaleList);
        assert_eq!(m.recorded(), ["now_playing_list_paths"]);
    }

    #[test]
    fn page_must_not_claim_later_version() {
        let (mut m, c) = queue_changing_during_lookup();
        m.now_playing_list = Page {
            total: 3,
            offset: 0,
            limit: 0,
            data: vec![npt("0.mp3", 0)],
        };

        let result = dispatch(
            "now_playing_list",
            &json!({"totals":true}),
            &Ctx {
                now_playing: Some(&c),
                ..Ctx::new(&m)
            },
        )
        .unwrap();
        assert_eq!(result.unwrap_err().code, ErrorCode::StaleList);
    }

    #[test]
    fn invalid_queue_plans_never_change_the_queue_or_version() {
        let c = NowPlayingCache::new(std::sync::Arc::new(MockProviders::default()));
        let m = MockProviders {
            track_paths: vec!["a".into(), "b".into(), " ".into()],
            ..queue_of(2)
        };
        let token = c.list_token();
        for data in [
            json!({"srcs":[],"mode":"now"}),
            json!({"srcs":["a"," "],"mode":"now"}),
            json!({"srcs":["a"],"mode":"next","play":"a"}),
            json!({"srcs":["a"],"mode":"last","play":"a"}),
            json!({"srcs":["a"],"mode":"now","play":"b"}),
            json!({"srcs":["a"],"mode":"add_all","play":"b"}),
        ] {
            let error = dispatch(
                "now_playing_queue",
                &data,
                &Ctx {
                    now_playing: Some(&c),
                    ..Ctx::new(&m)
                },
            )
            .unwrap()
            .unwrap_err();
            assert_eq!(error.code, ErrorCode::InvalidField);
        }
        assert_eq!(token, c.list_token());
        assert!(
            m.recorded()
                .iter()
                .all(|call| call == "track_paths" || call.starts_with("media_paths("))
        );
    }

    #[test]
    fn both_replacement_modes_preserve_duplicates_and_honor_the_target() {
        for mode in ["now", "add_all"] {
            let m = MockProviders {
                track_paths: vec!["a".into(), "b".into()],
                ..Default::default()
            };
            dispatch(
                "now_playing_queue",
                &json!({"mode":mode,"srcs":["a","b","a"],"play":"b"}),
                &Ctx::new(&m),
            )
            .unwrap()
            .unwrap();
            assert_eq!(
                m.recorded()
                    .into_iter()
                    .filter(|call| call.starts_with("queue("))
                    .collect::<Vec<_>>(),
                ["queue(AddAndPlay,[a,b,a],b)"]
            );
        }
    }

    #[test]
    fn uncertain_replacement_invalidates_the_snapshot_without_replaying() {
        let c = NowPlayingCache::new(std::sync::Arc::new(MockProviders::default()));
        let m = MockProviders {
            track_paths: vec!["a".into()],
            queue_error: Some(crate::providers::HostError::QueueUncertain),
            ..Default::default()
        };
        let token = c.list_token();
        let err = dispatch(
            "now_playing_queue",
            &json!({"srcs":["a"],"mode":"now"}),
            &Ctx {
                now_playing: Some(&c),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::QueueUncertain);
        assert_ne!(token, c.list_token());
        assert_eq!(
            m.recorded()
                .into_iter()
                .filter(|call| call.starts_with("queue("))
                .collect::<Vec<_>>(),
            ["queue(PlayNow,[a],)"]
        );
    }

    #[test]
    fn replace_must_invalidate_queue_before_a_host_notification() {
        let c = NowPlayingCache::new(std::sync::Arc::new(MockProviders::default()));
        let m = MockProviders {
            track_paths: vec!["a.mp3".into()],
            ..queue_of(2)
        };
        let token = c.list_token();
        dispatch(
            "now_playing_queue",
            &json!({"srcs":["a.mp3"],"mode":"now"}),
            &Ctx {
                now_playing: Some(&c),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap();
        assert_ne!(token, c.list_token());
    }

    #[test]
    fn legacy_removal_invalidates_a_v6_edit() {
        use crate::server::commands;
        let cache = NowPlayingCache::new(std::sync::Arc::new(MockProviders::default()));
        let m = queue_of(3);
        let token = cache.list_token();
        let legacy = commands::Ctx::new(&m, crate::protocol::version::ProtocolVersion::V4)
            .with_now_playing(&cache);
        commands::dispatch(&legacy, "nowplayinglistremove", &json!(1))
            .unwrap()
            .unwrap();
        let result = remove(&json!({"version":token,"orders":[0]}), &m, Some(&cache));
        assert_eq!(result.unwrap_err().code, ErrorCode::StaleList);
        assert_eq!(m.recorded(), ["remove_list_item(1)"]);
    }

    #[test]
    fn two_clients_cannot_remove_the_same_version_twice() {
        let cache = NowPlayingCache::new(std::sync::Arc::new(MockProviders::default()));
        let m = queue_of(3);
        let data = json!({"version":cache.list_token(),"orders":[0]});
        let start = std::sync::Barrier::new(2);
        let edit = || {
            start.wait();
            dispatch(
                "now_playing_list_remove",
                &data,
                &Ctx {
                    now_playing: Some(&cache),
                    ..Ctx::new(&m)
                },
            )
            .unwrap()
        };
        std::thread::scope(|scope| {
            let first = scope.spawn(edit);
            let second = edit();
            let results = [first.join().unwrap(), second];
            assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
            assert_eq!(
                results.into_iter().find_map(Result::err).unwrap().code,
                ErrorCode::StaleList
            );
        });
    }
}
