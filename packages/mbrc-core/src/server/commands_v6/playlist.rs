//! V6 playlist domain: list playlists, read one's tracks, play one, and edit them.
//!
//! A playlist row carries two indices, as the now-playing list does: `order` is
//! its place in the playlist and the key a mutation takes, `position` its rank
//! in what was returned. They part only under a `query`, which is exactly when
//! a client would otherwise renumber what it must not.
//!
//! The host enumerates a whole playlist in one call because that is the only
//! shape its API offers, and tags are read for the served window alone, so the
//! cost of a page follows the page. `query` and `totals` are the two answers a
//! window cannot give, and each is opt-in for that reason: both read the
//! playlist's own tags, which the cache makes cheap after the first time.
//!
//! Edits (#115) key on `order` and are guarded by the playlist's `version`, a
//! hash of its ordered paths, so an edit made in MusicBee is caught as well as
//! one made by another client. The core computes the new list and writes it
//! whole; an auto playlist, whose contents are a rule, is refused.

use std::collections::{BTreeSet, HashMap};

use serde::Serialize;
use serde_json::Value;

use super::nowplaying_list::orders_highest_first;
use super::{
    Ctx, Empty, OpResult, Page, V6Error, host_error, opt_bool, opt_str, page_args, paged, reply,
    req_i64, req_str, req_str_array, track,
};
use crate::cover::store::CoverStore;
use crate::metadata_cache::{CachedTags, MetadataCache, ordered_fingerprint};
use crate::protocol::messages::PlaylistFiles;
use crate::providers::prelude::*;
use mbrc_wire::v6::ErrorCode;

/// The op names this domain serves (advertised in the handshake capabilities).
pub const OPS: &[&str] = &[
    "playlist_list",
    "playlist_play",
    "playlist_tracks",
    "playlist_create",
    "playlist_delete",
    "playlist_add_tracks",
    "playlist_remove_tracks",
    "playlist_move_tracks",
    "playlist_set_tracks",
];

/// Dispatch a `playlist_*` op. `None` if `op` is not in this domain.
pub fn dispatch(op: &str, data: &Value, ctx: &Ctx) -> Option<OpResult> {
    let Ctx {
        providers: p,
        metadata_cache: cache,
        cover_store: store,
        ..
    } = *ctx;
    Some(match op {
        "playlist_list" => list(data, p),
        "playlist_play" => play(data, ctx),
        "playlist_tracks" => tracks(data, p, cache, store),
        "playlist_create" => create(data, p, cache),
        "playlist_delete" => delete(data, p),
        "playlist_add_tracks" => add_tracks(data, p, cache),
        "playlist_remove_tracks" => remove_tracks(data, p),
        "playlist_move_tracks" => move_tracks(data, p),
        "playlist_set_tracks" => set_tracks(data, p, cache),
        _ => return None,
    })
}

fn list(data: &Value, p: &dyn Providers) -> OpResult {
    let (offset, limit) = page_args(data)?;
    let all = p.playlist_catalog().map_err(host_error)?;
    let total = all.len();
    let items = super::library::slice(all, offset, limit)
        .into_iter()
        .map(|pl| PlaylistRow {
            editable: editable(&pl.kind),
            playlist_id: pl.url,
            name: pl.name,
        })
        .collect();
    paged(total, offset, items)
}

#[derive(Serialize)]
struct PlaylistRow {
    playlist_id: String,
    name: String,
    editable: bool,
}

/// A playlist page: the rows, and what a client needs to edit what it shows.
#[derive(Serialize)]
struct PlaylistPage<'a> {
    #[serde(flatten)]
    page: Page<PlaylistItem<'a>>,
    name: String,
    version: String,
    editable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_duration_ms: Option<i64>,
}

/// A playlist row: the canonical track and its two indices.
#[derive(Serialize)]
struct PlaylistItem<'a> {
    #[serde(flatten)]
    track: track::Track<'a>,
    order: usize,
    position: usize,
}

/// The reply to an edit: the playlist's new `version`, and what changed.
#[derive(Serialize)]
struct Edited {
    version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    added: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    removed: Option<usize>,
}

impl Edited {
    fn version(version: String) -> Self {
        Self {
            version,
            added: None,
            removed: None,
        }
    }
}

/// The reply to `playlist_create`.
#[derive(Serialize)]
struct Created {
    playlist_id: String,
    name: String,
    version: String,
}

/// Whether a playlist of this host format holds a list the core can rewrite.
///
/// An auto playlist is a rule MusicBee evaluates, and a radio playlist a set of
/// streams. `Unknown` is what the host answers for a url it does not know.
fn editable(kind: &str) -> bool {
    matches!(
        kind,
        "Mbp" | "M3u" | "Xspf" | "Asx" | "Wpl" | "Pls" | "M3uAscii" | "AsxFile" | "M3uExtended"
    )
}

fn known(kind: &str) -> bool {
    editable(kind) || matches!(kind, "Auto" | "Radio")
}

/// The token a client echoes to say which contents it read.
fn version_of(paths: &[String]) -> String {
    format!("{:016x}", ordered_fingerprint(paths))
}

/// One playlist's tracks, as a `Page` of canonical tracks.
///
/// The two indices each row carries, and what `query` and `totals` cost, are
/// described on the module.
fn tracks(
    data: &Value,
    p: &dyn Providers,
    cache: Option<&MetadataCache>,
    store: Option<&CoverStore>,
) -> OpResult {
    let url = req_str(data, "playlist_id")?;
    let (offset, limit) = page_args(data)?;
    let needle = super::library::needle(data)?;
    let field = match opt_str(data, "query_field")? {
        None => QueryField::Any,
        Some(raw) => QueryField::parse(raw).ok_or_else(|| {
            V6Error::field(
                ErrorCode::InvalidField,
                "query_field",
                "query_field must be one of: any, title, artist, album",
            )
        })?,
    };
    let totals = opt_bool(data, "totals")?.unwrap_or(false);

    let files = p.playlist_files(url).map_err(host_error)?;
    let version = version_of(&files.paths);

    let whole = needle.is_some() || totals;
    let rows = if whole {
        selected(p, cache, &files.paths, needle.as_deref(), field)?
    } else {
        Vec::new()
    };
    let total = if whole { rows.len() } else { files.paths.len() };

    let start = (offset.max(0) as usize).min(total);
    let take = if limit > 0 { limit as usize } else { total };

    let window: Vec<String> = if whole {
        Vec::new()
    } else {
        files.paths[start..].iter().take(take).cloned().collect()
    };
    let window_tags = window_tags(p, cache, &window)?;
    let by_path: HashMap<&str, &CachedTags> =
        window_tags.iter().map(|t| (t.src.as_str(), t)).collect();
    let covers = track::Covers::new(store, p);
    let item = |t, order, position| PlaylistItem {
        track: track::Track::cached(t, covers.cached(t)),
        order,
        position,
    };
    let items: Vec<PlaylistItem<'_>> = if whole {
        rows[start..]
            .iter()
            .take(take)
            .enumerate()
            .map(|(i, (order, t))| item(t, *order, start + i))
            .collect()
    } else {
        window
            .iter()
            .enumerate()
            .filter_map(|(i, path)| Some(item(by_path.get(path.as_str())?, start + i, start + i)))
            .collect()
    };

    let total_duration_ms =
        totals.then(|| rows.iter().map(|(_, t)| t.duration_ms.unwrap_or(0)).sum());
    reply(&PlaylistPage {
        page: Page {
            total,
            offset,
            items,
        },
        editable: editable(&files.kind),
        name: files.name,
        version,
        total_duration_ms,
    })
}

/// The tags of a window of the playlist, a path the host cannot describe
/// standing in with its tags empty so it keeps its place.
fn window_tags(
    p: &dyn Providers,
    cache: Option<&MetadataCache>,
    window: &[String],
) -> Result<Vec<CachedTags>, V6Error> {
    if window.is_empty() {
        return Ok(Vec::new());
    }
    let mut tags = track::tags_for_paths(p, cache, window)?;
    let described: std::collections::HashSet<String> = tags.iter().map(|t| t.src.clone()).collect();
    tags.extend(
        window
            .iter()
            .filter(|path| !described.contains(path.as_str()))
            .map(|path| untagged_track(path)),
    );
    Ok(tags)
}

/// The whole playlist as `(order, tags)`, narrowed to a query when there is one.
///
/// The order each row keeps is its place in the playlist, not its place in the
/// answer: narrowing changes which rows are shown, never where they live.
fn selected(
    p: &dyn Providers,
    cache: Option<&MetadataCache>,
    paths: &[String],
    needle: Option<&str>,
    field: QueryField,
) -> Result<Vec<(usize, CachedTags)>, super::V6Error> {
    let tags = track::tags_for_paths(p, cache, paths)?;
    let by_path: HashMap<&str, &CachedTags> = tags.iter().map(|t| (t.src.as_str(), t)).collect();
    Ok(paths
        .iter()
        .enumerate()
        .map(|(order, path)| {
            let t = by_path
                .get(path.as_str())
                .copied()
                .cloned()
                .unwrap_or_else(|| untagged_track(path));
            (order, t)
        })
        .filter(|(_, t)| match needle {
            Some(n) => matches(t, n, field),
            None => true,
        })
        .collect())
}

/// Which of a row's names a search reads.
///
/// A string enum rather than a flag per field: a reader picks one column or
/// takes them all, and the two-column case has never been asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QueryField {
    Any,
    Title,
    Artist,
    Album,
}

impl QueryField {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "any" => Some(Self::Any),
            "title" => Some(Self::Title),
            "artist" => Some(Self::Artist),
            "album" => Some(Self::Album),
            _ => None,
        }
    }
}

/// Whether a track answers a search, in the column it was asked about.
fn matches(t: &CachedTags, needle: &str, field: QueryField) -> bool {
    let has = |s: &str| s.to_lowercase().contains(needle);
    match field {
        QueryField::Any => has(&t.title) || has(&t.artist) || has(&t.album),
        QueryField::Title => has(&t.title),
        QueryField::Artist => has(&t.artist),
        QueryField::Album => has(&t.album),
    }
}
/// A row for a path the host could not describe: a canonical track with its
/// tags empty.
///
/// One shape everywhere, so a client parses a page without a second case for a
/// row it cannot read, and the track holds its place rather than shifting every
/// `order` after it.
fn untagged_track(path: &str) -> CachedTags {
    CachedTags {
        src: path.to_string(),
        ..CachedTags::default()
    }
}

fn play(data: &Value, ctx: &Ctx) -> OpResult {
    let id = req_str(data, "playlist_id")?;
    if id.trim().is_empty() {
        return Err(V6Error::field(
            ErrorCode::InvalidField,
            "playlist_id",
            "Expected a playlist",
        ));
    }
    ctx.edit_queue(|| ctx.providers.play_playlist(id))?;
    reply(&Empty {})
}

mod mutation;
use mutation::{Mutation, VersionCheck};

/// A playlist the host knows, or `not_found`: nothing reaches a host write
/// with a url MusicBee has not listed as a playlist.
fn known_files(p: &dyn Providers, url: &str) -> Result<PlaylistFiles, V6Error> {
    let files = p.playlist_files(url).map_err(host_error)?;
    if !known(&files.kind) {
        return Err(V6Error::field(
            ErrorCode::NotFound,
            "playlist_id",
            "no playlist with this playlist_id",
        ));
    }
    Ok(files)
}

/// The tracks a request names, or `None` when it names none.
///
/// One of three ways: `srcs`; a library scope (`genre`, `artist`, `album`,
/// `query`) resolved as `library_queue` resolves it, banned tracks kept, so a
/// client never pulls an artist's paths only to send them back; or
/// `now_playing: true`, the whole queue. Naming two is refused rather than
/// guessed between.
fn named_tracks(
    data: &Value,
    p: &dyn Providers,
    cache: Option<&MetadataCache>,
) -> Result<Option<Vec<String>>, V6Error> {
    let by_paths = data.get("srcs").is_some();
    let by_scope = ["genre", "artist", "album"]
        .iter()
        .any(|f| data.get(f).is_some())
        || super::library::needle(data)?.is_some();
    let by_queue = opt_bool(data, "now_playing")?.unwrap_or(false);
    match (by_paths, by_scope, by_queue) {
        (false, false, false) => Ok(None),
        (true, false, false) => {
            let paths = req_str_array(data, "srcs")?;
            if paths
                .iter()
                .any(|path| path.trim().is_empty() || path.contains('\0'))
            {
                return Err(V6Error::field(
                    ErrorCode::InvalidField,
                    "srcs",
                    "invalid playlist source",
                ));
            }
            Ok(Some(paths))
        }
        (false, true, false) => super::library::scope_paths(data, p, cache).map(Some),
        (false, false, true) => p.now_playing_list_paths().map(Some).map_err(host_error),
        _ => Err(V6Error::new(
            ErrorCode::InvalidField,
            "name the tracks one way: srcs, a library scope, or now_playing",
        )),
    }
}

fn required_tracks(
    data: &Value,
    p: &dyn Providers,
    cache: Option<&MetadataCache>,
) -> Result<Vec<String>, V6Error> {
    named_tracks(data, p, cache)?.ok_or_else(|| {
        V6Error::field(
            ErrorCode::MissingField,
            "srcs",
            "name the tracks: srcs, a library scope, or now_playing",
        )
    })
}

/// Characters Windows refuses in a file name, which is what a playlist name becomes.
const RESERVED_IN_NAME: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

fn create(data: &Value, p: &dyn Providers, cache: Option<&MetadataCache>) -> OpResult {
    let name = req_str(data, "name")?.trim();
    if name.is_empty() || name.contains(RESERVED_IN_NAME) {
        return Err(V6Error::field(
            ErrorCode::InvalidField,
            "name",
            "name must not be blank or contain < > : \" / \\ | ? *",
        ));
    }
    let folder = opt_str(data, "folder")?.unwrap_or("");
    if !is_folder_under_root(folder) {
        return Err(V6Error::field(
            ErrorCode::InvalidField,
            "folder",
            "folder must be a relative path under the playlists root",
        ));
    }
    let paths = named_tracks(data, p, cache)?.unwrap_or_default();
    let requested_version = version_of(&paths);
    let url = p.create_playlist(folder, name, paths).map_err(host_error)?;
    let (name, version) = match known_files(p, &url) {
        Ok(files) => (files.name, version_of(&files.paths)),
        Err(error) => {
            tracing::warn!(?error, "created playlist could not be read back");
            (name.to_owned(), requested_version)
        }
    };
    reply(&Created {
        playlist_id: url,
        name,
        version,
    })
}

const SEPARATORS: [char; 2] = ['/', '\\'];

/// Whether `folder` names a place inside the playlists root.
///
/// The host joins it onto the root, so an absolute path, a drive or a `..`
/// segment would file the playlist somewhere else entirely.
fn is_folder_under_root(folder: &str) -> bool {
    if folder.is_empty() {
        return true;
    }
    if folder.starts_with(SEPARATORS) {
        return false;
    }
    folder.split(SEPARATORS).all(|segment| {
        !segment.trim().is_empty()
            && segment != "."
            && segment != ".."
            && !segment.contains(RESERVED_IN_NAME)
    })
}

/// Deletes any playlist the host knows, auto playlists included: removing a
/// rule is a thing a user can mean, where rewriting its tracks is not.
fn delete(data: &Value, p: &dyn Providers) -> OpResult {
    let url = req_str(data, "playlist_id")?;
    let check = VersionCheck::optional(data)?;
    mutation::delete(p, url, check)?;
    reply(&Empty {})
}

fn add_tracks(data: &Value, p: &dyn Providers, cache: Option<&MetadataCache>) -> OpResult {
    let url = req_str(data, "playlist_id")?;
    let check = VersionCheck::optional(data)?;
    let paths = required_tracks(data, p, cache)?;
    let edit = Mutation::begin(p, url)?.editable(check)?;
    let added = paths.len();
    let version = edit.append(paths)?;
    reply(&Edited {
        added: Some(added),
        ..Edited::version(version)
    })
}

/// Refuses an order past the end of a playlist of `len` tracks.
fn check_in_range(highest: i32, len: usize, field: &str) -> Result<(), V6Error> {
    if highest as usize >= len {
        return Err(V6Error::field(
            ErrorCode::InvalidField,
            field,
            format!("order {highest} is past the end of a {len}-track playlist"),
        ));
    }
    Ok(())
}

fn remove_tracks(data: &Value, p: &dyn Providers) -> OpResult {
    let url = req_str(data, "playlist_id")?;
    let orders = orders_highest_first(data, "orders")?;
    let check = VersionCheck::indexed(data)?;
    let edit = Mutation::begin(p, url)?.editable(check)?;
    check_in_range(orders[0], edit.paths().len(), "orders")?;
    let gone: BTreeSet<usize> = orders.iter().map(|&o| o as usize).collect();
    let kept = edit
        .paths()
        .iter()
        .enumerate()
        .filter(|(i, _)| !gone.contains(i))
        .map(|(_, path)| path.clone())
        .collect();
    let version = edit.replace(kept)?;
    reply(&Edited {
        removed: Some(orders.len()),
        ..Edited::version(version)
    })
}

fn move_tracks(data: &Value, p: &dyn Providers) -> OpResult {
    let url = req_str(data, "playlist_id")?;
    let mut from = orders_highest_first(data, "orders")?;
    from.reverse();
    let to = req_i64(data, "to")?;
    let check = VersionCheck::indexed(data)?;
    let edit = Mutation::begin(p, url)?.editable(check)?;
    let len = edit.paths().len();
    check_in_range(from[from.len() - 1], len, "orders")?;
    let room = len - from.len();
    if !(0..=room as i64).contains(&to) {
        return Err(V6Error::field(
            ErrorCode::InvalidField,
            "to",
            format!("to must be 0..={room} when moving {} tracks", from.len()),
        ));
    }
    let paths = moved_to(edit.paths().to_vec(), &from, to as usize);
    let version = edit.replace(paths)?;
    reply(&Edited::version(version))
}

/// The list with the slots in `from` lifted out, keeping their own order, and
/// put back so the first of them lands at `to`.
fn moved_to(paths: Vec<String>, from: &[i32], to: usize) -> Vec<String> {
    let lifted: BTreeSet<usize> = from.iter().map(|&o| o as usize).collect();
    let (moved, mut rest): (Vec<_>, Vec<_>) = paths
        .into_iter()
        .enumerate()
        .partition(|(i, _)| lifted.contains(i));
    let tail = rest.split_off(to);
    rest.into_iter()
        .chain(moved)
        .chain(tail)
        .map(|(_, path)| path)
        .collect()
}

fn set_tracks(data: &Value, p: &dyn Providers, cache: Option<&MetadataCache>) -> OpResult {
    let url = req_str(data, "playlist_id")?;
    let check = VersionCheck::optional(data)?;
    let paths = required_tracks(data, p, cache)?;
    let edit = Mutation::begin(p, url)?.editable(check)?;
    reply(&Edited::version(edit.replace(paths)?))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::protocol::messages::{Page, PlaylistEntry, PlaylistFiles, Track, TrackTags};
    use crate::providers::MockProviders;

    #[test]
    fn list_maps_the_provider_page() {
        let m = MockProviders {
            playlist_catalog: Page {
                total: 1,
                data: vec![PlaylistEntry {
                    url: "playlist://x".into(),
                    name: "X".into(),
                    kind: "Mbp".into(),
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        let out = dispatch("playlist_list", &json!({}), &Ctx::new(&m))
            .unwrap()
            .unwrap();
        assert_eq!(out["total"], 1);
        assert_eq!(out["items"][0]["playlist_id"], "playlist://x");
        assert_eq!(out["items"][0]["name"], "X");
    }

    #[test]
    fn play_calls_the_provider() {
        let m = MockProviders::default();
        let out = dispatch(
            "playlist_play",
            &json!({ "playlist_id": "playlist://x" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap();
        assert_eq!(out, json!({}));
        assert!(
            m.recorded()
                .contains(&"play_playlist(playlist://x)".to_string())
        );
    }

    #[test]
    fn play_missing_playlist_id_is_missing_field() {
        let m = MockProviders::default();
        let err = dispatch("playlist_play", &json!({}), &Ctx::new(&m))
            .unwrap()
            .unwrap_err();
        assert_eq!(err.code, mbrc_wire::v6::ErrorCode::MissingField);
    }

    fn files(paths: &[&str]) -> MockProviders {
        MockProviders {
            playlist_files: PlaylistFiles {
                name: "My Playlist".into(),
                paths: paths.iter().map(|p| (*p).to_string()).collect(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn cache_at(name: &str) -> crate::test_dir::InTestDir<MetadataCache> {
        use crate::store::Db;
        let dir = crate::test_dir::TestDir::new(name);
        let cache = MetadataCache::new(Db::open(dir.to_str().unwrap()));
        cache.reconcile(&[], 1);
        dir.holding(cache)
    }

    fn tracks_of(m: &MockProviders, data: Value, cache: Option<&MetadataCache>) -> Value {
        dispatch(
            "playlist_tracks",
            &data,
            &Ctx {
                metadata_cache: cache,
                ..Ctx::new(m)
            },
        )
        .unwrap()
        .unwrap()
    }

    #[test]
    fn tracks_carry_their_playlist_order_and_the_name() {
        let m = files(&["/a.mp3", "/b.mp3", "/c.mp3"]);
        let out = tracks_of(&m, json!({ "playlist_id": "playlist://x" }), None);
        assert_eq!(out["total"], 3);
        assert_eq!(out["name"], "My Playlist");
        assert_eq!(out["items"][0]["order"], 0);
        assert_eq!(out["items"][2]["order"], 2);
    }

    /// `order` is the position in the playlist, not in the page, so a mutation
    /// keyed on it means the same thing whatever window read it.
    #[test]
    fn order_is_absolute_across_pages() {
        let m = files(&["/a.mp3", "/b.mp3", "/c.mp3", "/d.mp3"]);
        let out = tracks_of(
            &m,
            json!({ "playlist_id": "p", "offset": 2, "limit": 2 }),
            None,
        );
        assert_eq!(out["total"], 4, "total is the playlist, not the page");
        assert_eq!(out["offset"], 2);
        assert_eq!(out["items"].as_array().unwrap().len(), 2);
        assert_eq!(out["items"][0]["order"], 2);
        assert_eq!(out["items"][1]["order"], 3);
    }

    #[test]
    fn an_offset_past_the_end_is_an_empty_page_not_an_error() {
        let m = files(&["/a.mp3"]);
        let out = tracks_of(&m, json!({ "playlist_id": "p", "offset": 99 }), None);
        assert_eq!(out["total"], 1);
        assert!(out["items"].as_array().unwrap().is_empty());
    }

    #[test]
    fn an_empty_playlist_pages_to_nothing() {
        let m = files(&[]);
        let out = tracks_of(&m, json!({ "playlist_id": "p" }), None);
        assert_eq!(out["total"], 0);
        assert!(out["items"].as_array().unwrap().is_empty());
        assert_eq!(out["name"], "My Playlist");
    }

    /// Moving a track without changing the set is exactly the edit a version has
    /// to notice, so the token cannot be order-independent.
    #[test]
    fn the_version_follows_the_order_not_just_the_set() {
        let same = files(&["/a.mp3", "/b.mp3"]);
        let moved = files(&["/b.mp3", "/a.mp3"]);
        let longer = files(&["/a.mp3", "/b.mp3", "/c.mp3"]);
        let v = |m: &MockProviders| {
            tracks_of(m, json!({ "playlist_id": "p" }), None)["version"].clone()
        };
        assert_ne!(v(&same), v(&moved), "a move must change the version");
        assert_ne!(v(&same), v(&longer));
        assert_eq!(
            v(&same),
            v(&files(&["/a.mp3", "/b.mp3"])),
            "and it is stable"
        );
    }

    /// The version describes the whole playlist, so paging through one does not
    /// hand out a different token per page.
    #[test]
    fn the_version_does_not_depend_on_the_window() {
        let m = files(&["/a.mp3", "/b.mp3", "/c.mp3"]);
        let first = tracks_of(&m, json!({ "playlist_id": "p", "limit": 1 }), None);
        let second = tracks_of(
            &m,
            json!({ "playlist_id": "p", "offset": 2, "limit": 1 }),
            None,
        );
        assert_eq!(first["version"], second["version"]);
    }

    /// The cache answers the page, so a warm playlist costs the host nothing.
    #[test]
    fn a_warm_page_asks_the_host_for_nothing() {
        let cache = cache_at("mbrc-playlist-warm");
        cache.put_track_tags(&[CachedTags {
            src: "/a.mp3".into(),
            title: "Cached Title".into(),
            duration_ms: Some(225_000),
            ..CachedTags::default()
        }]);

        let m = files(&["/a.mp3"]);
        let out = tracks_of(&m, json!({ "playlist_id": "p" }), Some(&cache));

        assert_eq!(out["items"][0]["title"], "Cached Title");
        assert_eq!(
            out["items"][0]["duration_ms"], 225_000,
            "a cached row answers a whole track, duration included"
        );
        assert!(
            !m.recorded()
                .iter()
                .any(|c| c.starts_with("tracks_detailed_for_paths")),
            "the host was asked despite a warm cache: {:?}",
            m.recorded()
        );
    }

    /// A cold path is read from the host and filed, so the next read is warm.
    #[test]
    fn a_cold_page_asks_the_host_and_files_what_it_learns() {
        let cache = cache_at("mbrc-playlist-cold");
        let mut m = files(&["/a.mp3"]);
        m.tracks_detailed = vec![TrackTags {
            src: "/a.mp3".into(),
            title: "From The Host".into(),
            duration: "3:45".into(),
            ..Default::default()
        }];

        let out = tracks_of(&m, json!({ "playlist_id": "p" }), Some(&cache));
        assert_eq!(out["items"][0]["title"], "From The Host");
        assert_eq!(out["items"][0]["duration_ms"], 225_000);
        assert_eq!(
            cache.track_tags("/a.mp3").map(|t| t.title),
            Some("From The Host".to_string()),
            "what the host answered was not filed"
        );
    }

    /// Only the misses are asked for: a page half in the cache does not re-read
    /// the half that was already known.
    #[test]
    fn only_the_misses_reach_the_host() {
        let cache = cache_at("mbrc-playlist-mixed");
        cache.put_track_tags(&[CachedTags {
            src: "/a.mp3".into(),
            title: "Known".into(),
            ..CachedTags::default()
        }]);
        let mut m = files(&["/a.mp3", "/b.mp3"]);
        m.tracks_detailed = vec![TrackTags {
            src: "/b.mp3".into(),
            title: "Fetched".into(),
            ..Default::default()
        }];

        tracks_of(&m, json!({ "playlist_id": "p" }), Some(&cache));
        assert!(
            m.recorded()
                .contains(&"tracks_detailed_for_paths(1)".to_string()),
            "expected exactly one path fetched, got {:?}",
            m.recorded()
        );
    }

    /// A path the host cannot describe is still a row: it holds its place in the
    /// playlist rather than shifting every `order` after it.
    #[test]
    fn a_track_with_no_tags_keeps_its_place() {
        let m = files(&["/a.mp3", "/gone.mp3", "/c.mp3"]);
        let out = tracks_of(&m, json!({ "playlist_id": "p" }), None);
        assert_eq!(out["items"].as_array().unwrap().len(), 3);
        assert_eq!(out["items"][2]["order"], 2);
        let row = &out["items"][1];
        assert_eq!(row["src"], "/gone.mp3");
        assert_eq!(row["title"], "", "an unreadable row is still a whole track");
        assert!(row["duration_ms"].is_null());
        assert!(
            row.get("year").is_some(),
            "every canonical field is present"
        );
    }

    /// A narrowed list shows fewer rows, and each still says where it lives.
    #[test]
    fn a_query_narrows_the_playlist_without_moving_what_is_left() {
        let cache = cache_at("mbrc-playlist-query");
        cache.put_track_tags(&[
            CachedTags {
                src: "/a.mp3".into(),
                title: "Queens".into(),
                ..CachedTags::default()
            },
            CachedTags {
                src: "/b.mp3".into(),
                title: "Maniac".into(),
                ..CachedTags::default()
            },
            CachedTags {
                src: "/c.mp3".into(),
                artist: "Queen".into(),
                ..CachedTags::default()
            },
        ]);
        let m = files(&["/a.mp3", "/b.mp3", "/c.mp3"]);

        let out = tracks_of(
            &m,
            json!({ "playlist_id": "p", "query": "queen" }),
            Some(&cache),
        );
        assert_eq!(out["total"], 2, "the total is what the query selected");
        assert_eq!(
            out["items"][0]["order"], 0,
            "still the first track of the playlist"
        );
        assert_eq!(
            out["items"][1]["order"], 2,
            "and this one is still the third"
        );
        assert_eq!(out["items"][0]["position"], 0);
        assert_eq!(
            out["items"][1]["position"], 1,
            "but it is the second row shown"
        );
    }

    #[test]
    fn a_query_is_trimmed_and_a_blank_one_reads_the_whole_playlist() {
        let cache = cache_at("mbrc-playlist-query-blank");
        cache.put_track_tags(&[
            CachedTags {
                src: "/a.mp3".into(),
                title: "Queen of Hearts".into(),
                ..CachedTags::default()
            },
            CachedTags {
                src: "/b.mp3".into(),
                title: "Maniac".into(),
                ..CachedTags::default()
            },
        ]);
        let m = files(&["/a.mp3", "/b.mp3"]);
        let blank = tracks_of(
            &m,
            json!({ "playlist_id": "p", "query": "  " }),
            Some(&cache),
        );
        assert_eq!(blank["total"], 2);
        let padded = tracks_of(
            &m,
            json!({ "playlist_id": "p", "query": " queen " }),
            Some(&cache),
        );
        assert_eq!(padded["total"], 1);
    }

    /// A search matches a title, an artist or an album, and ignores case.
    #[test]
    fn a_query_reads_the_three_names_a_row_shows() {
        let cache = cache_at("mbrc-playlist-query-fields");
        cache.put_track_tags(&[
            CachedTags {
                src: "/a.mp3".into(),
                title: "Nothing".into(),
                ..CachedTags::default()
            },
            CachedTags {
                src: "/b.mp3".into(),
                artist: "CARAVAN".into(),
                ..CachedTags::default()
            },
            CachedTags {
                src: "/c.mp3".into(),
                album: "caravan palace".into(),
                ..CachedTags::default()
            },
        ]);
        let m = files(&["/a.mp3", "/b.mp3", "/c.mp3"]);
        let out = tracks_of(
            &m,
            json!({ "playlist_id": "p", "query": "Caravan" }),
            Some(&cache),
        );
        assert_eq!(out["total"], 2);
    }

    /// A named column reads only that column, so a word in one does not answer
    /// a search of another.
    #[test]
    fn a_named_field_searches_only_that_field() {
        let cache = cache_at("mbrc-playlist-field");
        cache.put_track_tags(&[
            CachedTags {
                src: "/a.mp3".into(),
                title: "Caravan".into(),
                artist: "Someone".into(),
                album: "Elsewhere".into(),
                ..CachedTags::default()
            },
            CachedTags {
                src: "/b.mp3".into(),
                title: "Something".into(),
                artist: "Caravan Palace".into(),
                album: "Elsewhere".into(),
                ..CachedTags::default()
            },
            CachedTags {
                src: "/c.mp3".into(),
                title: "Something".into(),
                artist: "Someone".into(),
                album: "Caravan Sessions".into(),
                ..CachedTags::default()
            },
        ]);
        let m = files(&["/a.mp3", "/b.mp3", "/c.mp3"]);
        let hits = |f: &str| {
            let out = tracks_of(
                &m,
                json!({ "playlist_id": "p", "query": "caravan", "query_field": f }),
                Some(&cache),
            );
            out["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i["order"].as_i64().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(hits("title"), vec![0]);
        assert_eq!(hits("artist"), vec![1]);
        assert_eq!(hits("album"), vec![2]);
        assert_eq!(hits("any"), vec![0, 1, 2]);
    }

    /// An unnamed field is every field, so a client that never asks is unchanged.
    #[test]
    fn no_field_named_searches_them_all() {
        let cache = cache_at("mbrc-playlist-field-default");
        cache.put_track_tags(&[CachedTags {
            src: "/a.mp3".into(),
            album: "Panic".into(),
            ..CachedTags::default()
        }]);
        let m = files(&["/a.mp3"]);
        let out = tracks_of(
            &m,
            json!({ "playlist_id": "p", "query": "panic" }),
            Some(&cache),
        );
        assert_eq!(out["total"], 1);
    }

    #[test]
    fn an_unknown_query_field_is_refused_rather_than_ignored() {
        let m = files(&["/a.mp3"]);
        let err = dispatch(
            "playlist_tracks",
            &json!({ "playlist_id": "p", "query": "x", "query_field": "genre" }),
            &Ctx::new(&m),
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(err.code, mbrc_wire::v6::ErrorCode::InvalidField);
        assert_eq!(err.field.as_deref(), Some("query_field"));
    }

    #[test]
    fn totals_sum_the_durations_of_what_the_page_counts() {
        let cache = cache_at("mbrc-playlist-totals");
        cache.put_track_tags(&[
            CachedTags {
                src: "/a.mp3".into(),
                duration_ms: Some(200_000),
                ..CachedTags::default()
            },
            CachedTags {
                src: "/b.mp3".into(),
                duration_ms: Some(100_000),
                ..CachedTags::default()
            },
        ]);
        let m = files(&["/a.mp3", "/b.mp3"]);

        let out = tracks_of(
            &m,
            json!({ "playlist_id": "p", "totals": true }),
            Some(&cache),
        );
        assert_eq!(out["total_duration_ms"], 300_000);
    }

    /// The total describes what the list holds, so narrowing it narrows both.
    #[test]
    fn a_narrowed_total_duration_counts_only_the_rows_left() {
        let cache = cache_at("mbrc-playlist-totals-query");
        cache.put_track_tags(&[
            CachedTags {
                src: "/a.mp3".into(),
                title: "Keep".into(),
                duration_ms: Some(200_000),
                ..CachedTags::default()
            },
            CachedTags {
                src: "/b.mp3".into(),
                title: "Drop".into(),
                duration_ms: Some(100_000),
                ..CachedTags::default()
            },
        ]);
        let m = files(&["/a.mp3", "/b.mp3"]);

        let out = tracks_of(
            &m,
            json!({ "playlist_id": "p", "totals": true, "query": "keep" }),
            Some(&cache),
        );
        assert_eq!(out["total"], 1);
        assert_eq!(out["total_duration_ms"], 200_000);
    }

    /// Reading a page must not pay for what the page did not ask about.
    #[test]
    fn a_plain_page_reads_only_its_own_window() {
        let mut m = files(&["/a.mp3", "/b.mp3", "/c.mp3", "/d.mp3"]);
        m.tracks_detailed = vec![];
        tracks_of(&m, json!({ "playlist_id": "p", "limit": 2 }), None);
        assert!(
            m.recorded()
                .contains(&"tracks_detailed_for_paths(2)".to_string()),
            "a plain page read more than its window: {:?}",
            m.recorded()
        );
    }

    #[test]
    fn tracks_missing_playlist_id_is_missing_field() {
        let m = files(&[]);
        let err = dispatch("playlist_tracks", &json!({}), &Ctx::new(&m))
            .unwrap()
            .unwrap_err();
        assert_eq!(err.code, mbrc_wire::v6::ErrorCode::MissingField);
    }

    // ── edits (#115) ────────────────────────────────────────────────────────

    const URL: &str = "C:/mb/Playlists/Mix.mbp";

    /// A playlist the host reports as a plain `.mbp`, holding `paths`.
    fn mbp(paths: &[&str]) -> MockProviders {
        let mut m = files(paths);
        m.playlist_files.kind = "Mbp".into();
        m
    }

    fn edit(m: &MockProviders, op: &str, data: Value) -> OpResult {
        dispatch(op, &data, &Ctx::new(m)).unwrap()
    }

    fn written(m: &MockProviders) -> Vec<String> {
        m.written_playlist
            .lock()
            .unwrap()
            .clone()
            .expect("nothing was written")
    }

    fn writes(m: &MockProviders) -> usize {
        m.recorded()
            .iter()
            .filter(|c| c.starts_with("set_playlist_files") || c.starts_with("append_to_playlist"))
            .count()
    }

    fn version(m: &MockProviders) -> Value {
        tracks_of(m, json!({ "playlist_id": URL }), None)["version"].clone()
    }

    #[test]
    fn unrelated_playlist_can_commit_while_an_edit_is_pending() {
        let first = mbp(&["a"]);
        let second = mbp(&["b"]);
        let _held = Mutation::begin(&first, "one.mbp").unwrap();
        edit(
            &second,
            "playlist_add_tracks",
            json!({"playlist_id": "two.mbp", "srcs": ["c"]}),
        )
        .unwrap();
        assert_eq!(written(&second), ["b", "c"]);
        assert_eq!(writes(&first), 0);
    }

    #[test]
    fn malformed_sources_do_not_clear_a_playlist() {
        let m = mbp(&["a"]);
        for source in ["", " ", "a\0b"] {
            let err = edit(
                &m,
                "playlist_set_tracks",
                json!({"playlist_id": URL, "srcs": [source]}),
            )
            .unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidField);
        }
        assert_eq!(writes(&m), 0);
    }

    #[test]
    fn incomplete_snapshot_cannot_be_decoded_as_an_empty_playlist() {
        let missing = json!({"kind": "Mbp", "name": "Test"});
        assert!(serde_json::from_value::<PlaylistFiles>(missing).is_err());
    }

    #[test]
    fn swapping_tracks_sixty_four_slots_apart_invalidates_the_version() {
        let mut m = mbp(&[]);
        m.playlist_files.paths = (0..65).map(|i| i.to_string()).collect();
        let token = version(&m);
        m.playlist_files.paths.swap(0, 64);
        let err = edit(
            &m,
            "playlist_remove_tracks",
            json!({"playlist_id": URL, "version": token, "orders": [0]}),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::StaleList);
        assert_eq!(writes(&m), 0);
    }

    #[test]
    fn concurrent_removals_from_one_version_commit_once() {
        let m = mbp(&["a", "b", "a"]);
        let token = version(&m);
        let barrier = std::sync::Barrier::new(2);
        let run = |order: usize| {
            let data = json!({"playlist_id": URL, "version": token, "orders": [order]});
            barrier.wait();
            edit(&m, "playlist_remove_tracks", data)
        };
        let (first, last) = std::thread::scope(|scope| {
            let first = scope.spawn(|| run(0));
            let last = run(2);
            (first.join().unwrap(), last)
        });
        let (success, failure, expected) = if first.is_ok() {
            (first, last, ["b", "a"])
        } else {
            (last, first, ["a", "b"])
        };
        assert_eq!(failure.unwrap_err().code, ErrorCode::StaleList);
        assert_eq!(success.unwrap()["version"], version(&m));
        assert_eq!(written(&m), expected);
        assert_eq!(writes(&m), 1);
    }

    #[test]
    fn external_change_after_planning_prevents_replacement() {
        let m = mbp(&["a"]);
        let edit = Mutation::begin(&m, URL)
            .unwrap()
            .editable(VersionCheck::optional(&json!({})).unwrap())
            .unwrap();
        *m.written_playlist.lock().unwrap() = Some(vec!["external".into()]);
        assert_eq!(edit.replace(vec![]).unwrap_err().code, ErrorCode::StaleList);
        assert_eq!(written(&m), ["external"]);
        assert_eq!(writes(&m), 0);
    }

    #[test]
    fn stale_delete_leaves_the_playlist_intact() {
        let m = mbp(&["a"]);
        let err = edit(
            &m,
            "playlist_delete",
            json!({"playlist_id": URL, "version": "old"}),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::StaleList);
        assert!(
            !m.recorded()
                .iter()
                .any(|c| c.starts_with("delete_playlist"))
        );
    }

    #[test]
    fn unversioned_delete_does_not_need_a_readable_playlist() {
        let mut m = mbp(&[]);
        m.fail_playlist_reads = true;
        edit(&m, "playlist_delete", json!({"playlist_id": URL})).unwrap();
        assert!(m.recorded().contains(&format!("delete_playlist({URL})")));
    }

    #[test]
    fn versioned_delete_needs_a_readable_playlist() {
        let mut m = mbp(&[]);
        m.fail_playlist_reads = true;
        let err = edit(
            &m,
            "playlist_delete",
            json!({"playlist_id": URL, "version": "old"}),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::Internal);
        assert!(!m.recorded().contains(&format!("delete_playlist({URL})")));
    }

    #[test]
    fn reevaluated_auto_playlist_can_be_deleted_with_an_old_version() {
        let mut m = mbp(&["a", "b"]);
        m.playlist_files.kind = "Auto".into();
        edit(
            &m,
            "playlist_delete",
            json!({"playlist_id": URL, "version": "old"}),
        )
        .unwrap();
        assert!(m.recorded().contains(&format!("delete_playlist({URL})")));
    }

    #[test]
    fn respelled_paths_after_a_write_are_the_same_tracks() {
        let mut m = mbp(&["C:\\a.mp3"]);
        m.stored_playlist_separator = Some('\\');
        let out = edit(
            &m,
            "playlist_add_tracks",
            json!({"playlist_id": URL, "srcs": ["C:/b.mp3"]}),
        )
        .unwrap();
        assert_eq!(written(&m), ["C:\\a.mp3", "C:\\b.mp3"]);
        assert_eq!(out["version"], version(&m));
    }

    #[test]
    fn created_playlist_is_reported_when_it_cannot_be_read_back() {
        for kind in ["Mbp", "Unknown"] {
            let mut m = mbp(&[]);
            m.playlist_files.kind = kind.into();
            m.fail_playlist_reads = kind == "Mbp";
            let out = edit(&m, "playlist_create", json!({"name": "New", "srcs": ["a"]})).unwrap();
            assert_eq!(out["playlist_id"], "/New.mbp");
            assert_eq!(out["name"], "New");
            assert_eq!(out["version"], version_of(&["a".into()]));
        }
    }

    #[test]
    fn incomplete_replacement_is_reported_without_replay() {
        let mut m = mbp(&["a"]);
        m.playlist_write_limit = Some(1);
        let err = edit(
            &m,
            "playlist_set_tracks",
            json!({"playlist_id": URL, "srcs": ["b", "a"]}),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::PreconditionFailed);
        assert_eq!(written(&m), ["b"]);
        assert_eq!(writes(&m), 1);
    }

    #[test]
    fn list_marks_auto_and_unknown_playlists_read_only() {
        let entry = |kind: &str| PlaylistEntry {
            url: format!("{kind}.x"),
            name: kind.into(),
            kind: kind.into(),
        };
        let m = MockProviders {
            playlist_catalog: Page {
                total: 4,
                data: vec![entry("Mbp"), entry("Auto"), entry("Radio"), entry("M3u")],
                ..Default::default()
            },
            ..Default::default()
        };
        let out = dispatch("playlist_list", &json!({}), &Ctx::new(&m))
            .unwrap()
            .unwrap();
        let editable: Vec<bool> = out["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["editable"].as_bool().unwrap())
            .collect();
        assert_eq!(editable, [true, false, false, true]);
    }

    #[test]
    fn tracks_say_whether_the_playlist_can_be_edited() {
        assert_eq!(
            tracks_of(&mbp(&["/a"]), json!({ "playlist_id": URL }), None)["editable"],
            true
        );
        let mut auto = mbp(&["/a"]);
        auto.playlist_files.kind = "Auto".into();
        assert_eq!(
            tracks_of(&auto, json!({ "playlist_id": URL }), None)["editable"],
            false
        );
    }

    /// A batch is one host write, whatever its size: `Playlist_RemoveAt` cost a
    /// host call per slot.
    #[test]
    fn remove_writes_the_list_without_the_named_orders_once() {
        let m = mbp(&["/a", "/b", "/c", "/d", "/e"]);
        let out = edit(
            &m,
            "playlist_remove_tracks",
            json!({ "playlist_id": URL, "orders": [3, 1], "version": version(&m) }),
        )
        .unwrap();
        assert_eq!(written(&m), ["/a", "/c", "/e"]);
        assert_eq!(writes(&m), 1);
        assert_eq!(out["removed"], 2);
    }

    /// Two slots holding one track are two entries; removing one keeps the other.
    #[test]
    fn remove_keeps_the_other_copy_of_a_duplicate() {
        let m = mbp(&["/a", "/b", "/a"]);
        edit(
            &m,
            "playlist_remove_tracks",
            json!({ "playlist_id": URL, "orders": [2], "version": version(&m) }),
        )
        .unwrap();
        assert_eq!(written(&m), ["/a", "/b"]);
    }

    /// The reply carries the token the next read will serve, so a client edits
    /// again without reading the playlist first.
    #[test]
    fn an_edit_replies_the_version_the_next_read_serves() {
        let m = mbp(&["/a", "/b", "/c"]);
        let out = edit(
            &m,
            "playlist_remove_tracks",
            json!({ "playlist_id": URL, "orders": [0], "version": version(&m) }),
        )
        .unwrap();
        assert_eq!(out["version"], version(&m));
    }

    #[test]
    fn a_stale_version_is_refused_and_nothing_is_written() {
        let m = mbp(&["/a", "/b"]);
        let err = edit(
            &m,
            "playlist_remove_tracks",
            json!({ "playlist_id": URL, "orders": [0], "version": "0000000000000000" }),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::StaleList);
        assert_eq!(writes(&m), 0);
    }

    #[test]
    fn the_version_that_was_read_is_accepted() {
        let m = mbp(&["/a", "/b"]);
        let v = version(&m);
        edit(
            &m,
            "playlist_remove_tracks",
            json!({ "playlist_id": URL, "orders": [0], "version": v }),
        )
        .unwrap();
        assert_eq!(written(&m), ["/b"]);
    }

    #[test]
    fn an_order_past_the_end_is_refused_before_anything_is_written() {
        let m = mbp(&["/a", "/b"]);
        let err = edit(
            &m,
            "playlist_remove_tracks",
            json!({ "playlist_id": URL, "orders": [0, 2], "version": version(&m) }),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidField);
        assert_eq!(err.field.as_deref(), Some("orders"));
        assert_eq!(writes(&m), 0);
    }

    /// An auto playlist is a rule, not a list; writing paths to it would replace the rule.
    /// An `order` only means what the client read while the playlist is unchanged.
    #[test]
    fn an_edit_that_names_orders_needs_the_version_they_were_read_at() {
        let m = mbp(&["/a", "/b", "/c"]);
        for (op, data) in [
            (
                "playlist_remove_tracks",
                json!({ "playlist_id": URL, "orders": [0] }),
            ),
            (
                "playlist_move_tracks",
                json!({ "playlist_id": URL, "orders": [0], "to": 1 }),
            ),
        ] {
            let err = edit(&m, op, data).unwrap_err();
            assert_eq!(err.code, ErrorCode::MissingField, "{op}");
            assert_eq!(err.field.as_deref(), Some("version"), "{op}");
        }
        assert_eq!(writes(&m), 0);
    }

    #[test]
    fn an_auto_playlist_is_refused_as_a_failed_precondition() {
        let mut m = mbp(&["/a"]);
        m.playlist_files.kind = "Auto".into();
        for (op, data) in [
            (
                "playlist_remove_tracks",
                json!({ "playlist_id": URL, "orders": [0], "version": "x" }),
            ),
            (
                "playlist_add_tracks",
                json!({ "playlist_id": URL, "srcs": ["/b"] }),
            ),
            (
                "playlist_set_tracks",
                json!({ "playlist_id": URL, "srcs": ["/b"] }),
            ),
            (
                "playlist_move_tracks",
                json!({ "playlist_id": URL, "orders": [0], "to": 0, "version": "x" }),
            ),
        ] {
            assert_eq!(
                edit(&m, op, data).unwrap_err().code,
                ErrorCode::PreconditionFailed,
                "{op}"
            );
        }
        assert_eq!(writes(&m), 0);
    }

    /// The host names the format of a url it does not know `Unknown`.
    #[test]
    fn a_url_the_host_does_not_know_is_not_found() {
        let mut m = mbp(&[]);
        m.playlist_files.kind = "Unknown".into();
        let err = edit(
            &m,
            "playlist_add_tracks",
            json!({ "playlist_id": "C:/nope.mbp", "srcs": ["/a"] }),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
    }

    fn moved(paths: &[&str], from: &[i64], to: i64) -> Vec<String> {
        let m = mbp(paths);
        edit(
            &m,
            "playlist_move_tracks",
            json!({ "playlist_id": URL, "orders": from, "to": to, "version": version(&m) }),
        )
        .unwrap();
        written(&m)
    }

    #[test]
    fn a_track_moved_down_lands_at_to() {
        assert_eq!(
            moved(&["a", "b", "c", "d", "e"], &[0], 3),
            ["b", "c", "d", "a", "e"]
        );
    }

    /// The direction `Playlist_MoveFiles` lands one slot short.
    #[test]
    fn a_track_moved_up_lands_at_to() {
        assert_eq!(
            moved(&["a", "b", "c", "d", "e"], &[3], 1),
            ["a", "d", "b", "c", "e"]
        );
    }

    #[test]
    fn tracks_moved_together_keep_their_own_order_and_land_first_at_to() {
        assert_eq!(
            moved(&["a", "b", "c", "d", "e"], &[4, 1], 0),
            ["b", "e", "a", "c", "d"]
        );
        assert_eq!(
            moved(&["a", "b", "c", "d", "e"], &[0, 1], 3),
            ["c", "d", "e", "a", "b"]
        );
    }

    #[test]
    fn a_to_past_the_room_left_is_refused() {
        let m = mbp(&["a", "b", "c"]);
        let err = edit(
            &m,
            "playlist_move_tracks",
            json!({ "playlist_id": URL, "orders": [0, 1], "to": 2, "version": version(&m) }),
        )
        .unwrap_err();
        assert_eq!(err.field.as_deref(), Some("to"));
        assert_eq!(writes(&m), 0);
    }

    #[test]
    fn add_appends_the_paths_and_counts_them() {
        let m = mbp(&["/a"]);
        let out = edit(
            &m,
            "playlist_add_tracks",
            json!({ "playlist_id": URL, "srcs": ["/b", "/c"] }),
        )
        .unwrap();
        assert_eq!(written(&m), ["/a", "/b", "/c"]);
        assert_eq!(out["added"], 2);
        assert_eq!(out["version"], version(&m));
    }

    /// An album is resolved where the library is, so a client never pulls its
    /// paths only to send them back.
    #[test]
    fn add_resolves_a_library_scope_on_the_server() {
        let mut m = mbp(&[]);
        m.album_tracks = ["/x/1.mp3", "/x/2.mp3"]
            .iter()
            .map(|src| Track {
                src: (*src).into(),
                artist: "X".into(),
                album: "Album".into(),
                album_artist: "X".into(),
                ..Default::default()
            })
            .collect();
        let out = edit(
            &m,
            "playlist_add_tracks",
            json!({ "playlist_id": URL, "artist": "X", "album": "Album" }),
        )
        .unwrap();
        assert_eq!(out["added"], 2);
        assert_eq!(written(&m), ["/x/1.mp3", "/x/2.mp3"]);
    }

    /// A playlist outlasts a ban, so a scope adds the banned tracks that
    /// `library_queue` leaves out.
    #[test]
    fn a_scope_adds_banned_tracks_to_a_playlist() {
        let mut m = mbp(&[]);
        m.album_tracks = ["/x/1.mp3", "/x/2.mp3"]
            .iter()
            .map(|src| Track {
                src: (*src).into(),
                album_artist: "X".into(),
                ..Default::default()
            })
            .collect();
        m.excluded_paths = vec!["/x/1.mp3".into()];

        edit(
            &m,
            "playlist_add_tracks",
            json!({ "playlist_id": URL, "album": "Album" }),
        )
        .unwrap();

        assert_eq!(written(&m), ["/x/1.mp3", "/x/2.mp3"]);
        assert!(!m.recorded().iter().any(|c| c == "excluded_paths"));
    }

    /// Once every track's tags are cached, an artist scope is answered from the
    /// cache, which indexes banned tracks too.
    #[test]
    fn a_cached_artist_scope_adds_banned_tracks_to_a_playlist() {
        use crate::metadata_cache::CachedTags;
        use crate::store::Db;

        let dir = crate::test_dir::TestDir::new("v6-playlist-banned-scope");
        let cache = MetadataCache::new(Db::open(dir.to_str().unwrap()));
        cache.reconcile(&[], 1);
        let paths = ["/x/1.mp3".to_string(), "/x/2.mp3".to_string()];
        cache.replace_track_index(&paths);
        cache.put_track_tags(&paths.clone().map(|src| CachedTags {
            src,
            artist: "X".into(),
            album: "Album".into(),
            album_artist: "X".into(),
            ..CachedTags::default()
        }));
        assert!(cache.tags_complete());
        let mut m = mbp(&[]);
        m.excluded_paths = vec!["/x/1.mp3".into()];

        dispatch(
            "playlist_add_tracks",
            &json!({ "playlist_id": URL, "artist": "X" }),
            &Ctx {
                metadata_cache: Some(&cache),
                ..Ctx::new(&m)
            },
        )
        .unwrap()
        .unwrap();

        assert_eq!(written(&m), paths);
        assert!(!m.recorded().iter().any(|c| c == "excluded_paths"));
    }

    #[test]
    fn add_from_now_playing_takes_the_whole_queue() {
        let mut m = mbp(&[]);
        m.now_playing_list_paths = vec!["/q1".into(), "/q2".into(), "/q3".into()];
        edit(
            &m,
            "playlist_add_tracks",
            json!({ "playlist_id": URL, "now_playing": true }),
        )
        .unwrap();
        assert_eq!(written(&m), ["/q1", "/q2", "/q3"]);
    }

    #[test]
    fn tracks_named_two_ways_are_refused_rather_than_guessed_between() {
        let m = mbp(&[]);
        let err = edit(
            &m,
            "playlist_add_tracks",
            json!({ "playlist_id": URL, "srcs": ["/a"], "now_playing": true }),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidField);
    }

    /// A cleared search box is no scope, so it cannot add the whole library.
    #[test]
    fn a_blank_query_names_no_tracks() {
        let m = mbp(&[]);
        let err = edit(
            &m,
            "playlist_add_tracks",
            json!({ "playlist_id": URL, "query": "  " }),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::MissingField);
        assert_eq!(writes(&m), 0);
    }

    #[test]
    fn create_replies_the_playlist_id_name_and_version() {
        let mut m = mbp(&[]);
        m.playlist_files.name = "Road Trip".into();
        let out = edit(
            &m,
            "playlist_create",
            json!({ "name": "Road Trip", "folder": "Trips", "srcs": ["/a", "/b"] }),
        )
        .unwrap();
        assert_eq!(out["playlist_id"], "Trips/Road Trip.mbp");
        assert_eq!(out["name"], "Road Trip");
        assert_eq!(out["version"], version_of(&["/a".into(), "/b".into()]));
        assert!(
            m.recorded()
                .contains(&"create_playlist(Trips, Road Trip, 2)".to_string())
        );
    }

    #[test]
    fn saving_the_queue_creates_a_playlist_of_it() {
        let mut m = mbp(&[]);
        m.now_playing_list_paths = vec!["/q1".into(), "/q2".into()];
        edit(
            &m,
            "playlist_create",
            json!({ "name": "Tonight", "now_playing": true }),
        )
        .unwrap();
        assert_eq!(written(&m), ["/q1", "/q2"]);
    }

    #[test]
    fn create_without_tracks_makes_an_empty_playlist() {
        let m = mbp(&[]);
        edit(&m, "playlist_create", json!({ "name": "Empty" })).unwrap();
        assert!(
            m.recorded()
                .contains(&"create_playlist(, Empty, 0)".to_string())
        );
    }

    #[test]
    fn create_refuses_a_name_windows_cannot_file() {
        let m = mbp(&[]);
        for name in ["", "   ", "a/b", "a\\b", "what?"] {
            let err = edit(&m, "playlist_create", json!({ "name": name })).unwrap_err();
            assert_eq!(err.field.as_deref(), Some("name"), "{name:?}");
        }
        assert!(
            !m.recorded()
                .iter()
                .any(|c| c.starts_with("create_playlist"))
        );
    }

    #[test]
    fn set_replaces_the_contents_in_the_order_sent() {
        let m = mbp(&["/a", "/b"]);
        edit(
            &m,
            "playlist_set_tracks",
            json!({ "playlist_id": URL, "srcs": ["/c", "/a"] }),
        )
        .unwrap();
        assert_eq!(written(&m), ["/c", "/a"]);
    }

    #[test]
    fn delete_asks_the_host() {
        let m = mbp(&[]);
        assert_eq!(
            edit(&m, "playlist_delete", json!({ "playlist_id": URL })).unwrap(),
            json!({})
        );
        assert!(m.recorded().contains(&format!("delete_playlist({URL})")));
    }

    /// Delete reaches the host only for a url the host itself listed as a playlist.
    #[test]
    fn deleting_a_url_the_host_does_not_know_is_not_found_and_deletes_nothing() {
        let mut m = mbp(&[]);
        m.playlist_files.kind = "Unknown".into();
        let err = edit(
            &m,
            "playlist_delete",
            json!({ "playlist_id": "C:/Windows/win.ini" }),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
        assert!(
            !m.recorded()
                .iter()
                .any(|c| c.starts_with("delete_playlist"))
        );
    }

    #[test]
    fn an_auto_playlist_can_still_be_deleted() {
        let mut m = mbp(&[]);
        m.playlist_files.kind = "Auto".into();
        edit(&m, "playlist_delete", json!({ "playlist_id": URL })).unwrap();
        assert!(m.recorded().contains(&format!("delete_playlist({URL})")));
    }

    #[test]
    fn a_folder_outside_the_playlists_root_is_refused() {
        let m = mbp(&[]);
        for folder in [
            "..", "a/../..", "..\\x", "C:\\Temp", "C:", "/abs", "\\abs", "a//b", "a/?",
        ] {
            let err = edit(
                &m,
                "playlist_create",
                json!({ "name": "N", "folder": folder }),
            )
            .unwrap_err();
            assert_eq!(err.field.as_deref(), Some("folder"), "{folder:?}");
        }
        assert!(
            !m.recorded()
                .iter()
                .any(|c| c.starts_with("create_playlist"))
        );
    }

    #[test]
    fn a_nested_folder_under_the_root_is_accepted() {
        let m = mbp(&[]);
        for folder in ["", "Trips", "Trips\\Summer", "Trips/Summer 2026"] {
            edit(
                &m,
                "playlist_create",
                json!({ "name": "N", "folder": folder }),
            )
            .unwrap();
        }
    }

    #[test]
    fn a_write_the_host_refuses_is_a_failed_precondition() {
        let mut m = mbp(&["/a"]);
        m.refuse_playlist_writes = true;
        let err = edit(
            &m,
            "playlist_set_tracks",
            json!({ "playlist_id": URL, "srcs": ["/b"] }),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::PreconditionFailed);
    }

    #[test]
    fn unknown_op_is_not_in_this_domain() {
        let m = MockProviders::default();
        assert!(dispatch("library_genres", &json!({}), &Ctx::new(&m)).is_none());
    }

    #[test]
    fn every_advertised_op_dispatches() {
        let m = MockProviders::default();
        for op in OPS {
            assert!(
                dispatch(op, &json!({ "playlist_id": "x" }), &Ctx::new(&m)).is_some(),
                "advertised op {op} is not dispatched"
            );
        }
    }
}
