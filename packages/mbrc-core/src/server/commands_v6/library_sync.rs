//! `library_changes`: what moved in the library since a client last read it.
//!
//! For a client that keeps its own copy of the library (#15). It reads the
//! whole library once, keeps the opaque `cursor` the last page hands out, and
//! from then on asks only for what moved after it. The cursor is withheld until
//! the last page, so a client cannot store one that skips the rest of a read.
//! The change log behind it is [`crate::library_changes`].

use serde::Serialize;
use serde_json::Value;

use mbrc_wire::v6::ErrorCode;

use super::{OpResult, V6Error, opt_str, page_limit, reply, track};
use crate::cover::store::CoverStore;
use crate::library_changes::{Change, ChangePage, Continuation, Cursor, ReadFrom};
use crate::metadata_cache::{CachedTags, MetadataCache};
use crate::providers::prelude::*;

pub fn changes(
    data: &Value,
    p: &dyn Providers,
    store: Option<&CoverStore>,
    cache: Option<&MetadataCache>,
) -> OpResult {
    let since = cursor_arg(data)?;
    let after = continuation_arg(data)?;
    let limit = page_limit(data)? as usize;

    let from = match (&after, &since) {
        (Some(after), _) => ReadFrom::Resume(after),
        (None, Some(since)) => ReadFrom::Since(since),
        (None, None) => ReadFrom::Start,
    };
    let page = cache
        .filter(|c| c.is_validated())
        .and_then(|c| c.changes().read(from, limit));
    let (Some(cache), Some(page)) = (cache, page) else {
        return Err(V6Error::new(
            ErrorCode::Unavailable,
            "the library index is being built; retry on library_changed",
        ));
    };

    let ChangePage::Changes {
        head,
        total,
        changes,
        next,
    } = page
    else {
        return reply(&Changes {
            resync: true,
            total: 0,
            items: Vec::new(),
            next: None,
            cursor: None,
        });
    };
    let tags = live_tags(&changes, p, cache)?;
    reply(&Changes {
        resync: false,
        total,
        items: items(&changes, &tags, &track::Covers::new(store, p)),
        next: next.as_ref().map(Continuation::token),
        cursor: next.is_none().then(|| head.token()),
    })
}

/// A page of `library_changes`; `next` and `cursor` are `null`, never absent.
#[derive(Serialize)]
struct Changes<'a> {
    resync: bool,
    total: u64,
    items: Vec<Item<'a>>,
    next: Option<String>,
    cursor: Option<String>,
}

/// One change in a read: the track as it is now, or the `src` that went.
#[derive(Serialize)]
#[serde(tag = "change", rename_all = "lowercase")]
enum Item<'a> {
    Upsert { track: Box<track::Track<'a>> },
    Delete { src: &'a str },
}

/// The page's changes as wire items, each upsert carrying the canonical track.
///
/// A path the host no longer describes is left out: it was removed after the
/// pass that filed it, and the next pass files that.
fn items<'a>(
    changes: &'a [Change],
    tags: &'a [CachedTags],
    covers: &track::Covers<'_>,
) -> Vec<Item<'a>> {
    let by_path: std::collections::HashMap<&str, &CachedTags> =
        tags.iter().map(|t| (t.src.as_str(), t)).collect();
    changes
        .iter()
        .filter_map(|c| {
            if !c.live {
                return Some(Item::Delete { src: &c.src });
            }
            let t = by_path.get(c.src.as_str())?;
            Some(Item::Upsert {
                track: Box::new(track::Track::cached(t, covers.cached(t))),
            })
        })
        .collect()
}

/// The tags of the tracks a page files as in the library.
fn live_tags(
    changes: &[Change],
    p: &dyn Providers,
    cache: &MetadataCache,
) -> Result<Vec<CachedTags>, V6Error> {
    let live: Vec<String> = changes
        .iter()
        .filter(|c| c.live)
        .map(|c| c.src.clone())
        .collect();
    track::tags_for_paths(p, Some(cache), &live)
}

/// The optional `since` cursor.
///
/// One this server cannot read names no run of its log, so it is answered the
/// way a cursor from another library is: `resync`.
fn cursor_arg(data: &Value) -> Result<Option<Cursor>, V6Error> {
    Ok(opt_str(data, "since")?.map(|token| {
        Cursor::from_token(token).unwrap_or(Cursor {
            epoch: String::new(),
            generation: 0,
        })
    }))
}

/// The optional `after` continuation: a previous page's `next`, passed back as is.
fn continuation_arg(data: &Value) -> Result<Option<Continuation>, V6Error> {
    let Some(token) = opt_str(data, "after")? else {
        return Ok(None);
    };
    Continuation::from_token(token).map(Some).ok_or_else(|| {
        V6Error::field(
            ErrorCode::InvalidField,
            "after",
            "after must be a next this server handed out",
        )
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::protocol::messages::TrackTags;
    use crate::providers::MockProviders;
    use crate::store::Db;

    fn cache(name: &str) -> crate::test_dir::InTestDir<MetadataCache> {
        let dir = crate::test_dir::TestDir::new(&format!("library-sync-{name}"));
        let cache = MetadataCache::new(Db::open(dir.to_str().unwrap()));
        cache.reconcile(&[], 1);
        dir.holding(cache)
    }

    fn tags(src: &str, title: &str) -> TrackTags {
        TrackTags {
            src: src.into(),
            title: title.into(),
            ..Default::default()
        }
    }

    fn library(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|p| p.to_string()).collect()
    }

    fn call(data: Value, m: &MockProviders, cache: &MetadataCache) -> OpResult {
        changes(&data, m, None, Some(cache))
    }

    fn srcs(out: &Value) -> Vec<(String, String)> {
        out["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| {
                let src = i["src"].as_str().or(i["track"]["src"].as_str()).unwrap();
                (i["change"].as_str().unwrap().to_string(), src.to_string())
            })
            .collect()
    }

    fn mock(all: &[(&str, &str)]) -> MockProviders {
        MockProviders {
            tracks_detailed: all.iter().map(|(s, t)| tags(s, t)).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_first_read_is_the_whole_library_as_upserts() {
        let cache = cache("first");
        cache.record_changes(Some(&library(&["/a.mp3", "/b.mp3"])), &[]);
        let m = mock(&[("/a.mp3", "A"), ("/b.mp3", "B")]);

        let out = call(json!({}), &m, &cache).unwrap();
        assert_eq!(out["resync"], false);
        assert_eq!(out["total"], 2);
        assert_eq!(out["next"], Value::Null);
        assert!(out["cursor"].is_string());
        assert_eq!(
            srcs(&out),
            vec![
                ("upsert".into(), "/a.mp3".into()),
                ("upsert".into(), "/b.mp3".into())
            ]
        );
        assert_eq!(out["items"][0]["track"]["title"], "A");
    }

    #[test]
    fn a_cursor_gets_upserts_and_deletes_after_it() {
        let cache = cache("since");
        cache.record_changes(Some(&library(&["/a.mp3", "/b.mp3"])), &[]);
        let m = mock(&[("/a.mp3", "A"), ("/c.mp3", "C")]);
        let first = call(json!({}), &m, &cache).unwrap();

        cache.record_changes(Some(&library(&["/a.mp3", "/c.mp3"])), &[]);
        let out = call(json!({ "since": first["cursor"] }), &m, &cache).unwrap();
        assert_ne!(out["cursor"], first["cursor"]);
        assert_eq!(
            srcs(&out),
            vec![
                ("delete".into(), "/b.mp3".into()),
                ("upsert".into(), "/c.mp3".into())
            ]
        );
    }

    #[test]
    fn next_is_passed_back_as_after_until_it_is_null() {
        let cache = cache("pages");
        let all = ["/a.mp3", "/b.mp3", "/c.mp3"];
        cache.record_changes(Some(&library(&all)), &[]);
        let m = mock(&[("/a.mp3", "A"), ("/b.mp3", "B"), ("/c.mp3", "C")]);

        let mut seen = Vec::new();
        let mut request = json!({ "limit": 2 });
        loop {
            let out = call(request.clone(), &m, &cache).unwrap();
            seen.extend(srcs(&out).into_iter().map(|(_, s)| s));
            if out["next"].is_null() {
                assert!(out["cursor"].is_string());
                break;
            }
            assert_eq!(out["cursor"], Value::Null, "a cursor before the last page");
            request = json!({ "limit": 2, "after": out["next"] });
        }
        assert_eq!(seen, library(&all));
    }

    #[test]
    fn a_cursor_from_another_library_or_none_this_server_made_is_told_to_resync() {
        let cache = cache("resync");
        cache.record_changes(Some(&library(&["/a.mp3"])), &[]);
        let m = mock(&[("/a.mp3", "A")]);
        for since in ["c1.not-this-one.1", "something else"] {
            let out = call(json!({ "since": since }), &m, &cache).unwrap();
            assert_eq!(out["resync"], true, "{since}");
            assert_eq!(out["items"], json!([]));
            assert_eq!(out["cursor"], Value::Null);
        }
    }

    #[test]
    fn a_log_not_yet_started_is_unavailable() {
        let cache = cache("unstarted");
        let err = call(json!({}), &MockProviders::default(), &cache).unwrap_err();
        assert_eq!(err.code, ErrorCode::Unavailable);
    }

    #[test]
    fn a_cursor_that_is_not_a_string_or_an_unknown_next_names_the_field() {
        let cache = cache("malformed");
        cache.record_changes(Some(&library(&["/a.mp3"])), &[]);
        let m = MockProviders::default();
        for (data, field) in [
            (json!({ "since": 3 }), "since"),
            (
                json!({ "since": { "epoch": "e", "generation": 1 } }),
                "since",
            ),
            (json!({ "after": "p1.not-a-page" }), "after"),
        ] {
            let err = call(data, &m, &cache).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidField);
            assert_eq!(err.field.as_deref(), Some(field));
        }
    }

    #[test]
    fn a_track_the_host_no_longer_describes_is_left_out() {
        let cache = cache("vanished");
        cache.record_changes(Some(&library(&["/a.mp3", "/gone.mp3"])), &[]);
        let m = mock(&[("/a.mp3", "A")]);
        let out = call(json!({}), &m, &cache).unwrap();
        assert_eq!(srcs(&out), vec![("upsert".into(), "/a.mp3".into())]);
    }
}
