use super::{Ctx, host_error, library::QueueRequest, missing_field, reply};
use crate::metadata_cache::folders::{
    Entry, FolderId, FolderScope, Index, Listing, ListingVersion,
};
use serde::Serialize;
use std::collections::HashSet;
use std::sync::Arc;

use super::{OpResult, V6Error, page_args, req_str, track};
use crate::cover::store::{CoverStore, track_cover_key};
use crate::metadata_cache::{CachedTags, MetadataCache};
use mbrc_wire::v6::ErrorCode;
use serde_json::Value;

fn token<'a>(data: &'a Value, key: &str) -> Result<Option<&'a str>, V6Error> {
    if data.get(key).is_none() {
        return Ok(None);
    }
    let value = req_str(data, key)?;
    if value.trim().is_empty() {
        return Err(V6Error::field(
            ErrorCode::InvalidField,
            key,
            format!("{key} must not be empty"),
        ));
    }
    Ok(Some(value))
}

fn cached_art(store: Option<&CoverStore>, tags: &CachedTags) -> Option<String> {
    if tags.album.is_empty() {
        return store?.item_cover(&track_cover_key(&tags.src))?.hash;
    }
    track::album_cover_hash(
        store,
        track::album_key_artist(&tags.album_artist, &tags.artist),
        &tags.album,
    )
}

pub(super) fn stale() -> V6Error {
    V6Error::new(ErrorCode::StaleList, "Folder listing changed")
}

fn unavailable() -> V6Error {
    V6Error::new(ErrorCode::Unavailable, "Library index is not ready")
}

fn snapshot(cache: Option<&MetadataCache>) -> Result<(&MetadataCache, Arc<Index>), V6Error> {
    let cache = cache.ok_or_else(unavailable)?;
    Ok((cache, cache.folder_index().ok_or_else(unavailable)?))
}

fn resolve<'a>(
    index: &'a Index,
    id: Option<&FolderId>,
    version: Option<ListingVersion>,
) -> Result<Listing<'a>, V6Error> {
    let listing = index
        .listing(id)
        .ok_or_else(|| V6Error::new(ErrorCode::NotFound, "Unknown folder"))?;
    if version.is_some_and(|v| v != listing.version()) {
        return Err(stale());
    }
    Ok(listing)
}

#[derive(Serialize)]
struct Breadcrumb<'a> {
    folder_id: Option<&'a FolderId>,
    name: &'a str,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Item<'a> {
    Folder {
        folder_id: &'a FolderId,
        name: &'a str,
    },
    Track {
        track: Value,
    },
}

#[derive(Serialize)]
struct Page<'a> {
    library_id: &'a str,
    breadcrumbs: Vec<Breadcrumb<'a>>,
    version: ListingVersion,
    offset: i64,
    total: usize,
    folder_count: usize,
    items: Vec<Item<'a>>,
}

pub(super) fn browse(
    data: &Value,
    store: Option<&CoverStore>,
    cache: Option<&MetadataCache>,
) -> OpResult {
    let (offset, limit) = page_args(data)?;
    let id = token(data, "folder_id")?.map(|v| FolderId(v.into()));
    let expected = token(data, "version")?.map(|v| ListingVersion(v.into()));
    let (cache, index) = snapshot(cache)?;
    let folder = resolve(&index, id.as_ref(), expected)?;
    let breadcrumbs = folder
        .breadcrumbs()
        .into_iter()
        .map(|(folder_id, name)| Breadcrumb { folder_id, name })
        .collect();
    let mut items = Vec::new();
    for entry in folder
        .page(cache, offset as usize, limit as usize)
        .ok_or_else(unavailable)?
    {
        items.push(match entry {
            Entry::Child { id, name } => Item::Folder {
                folder_id: id,
                name,
            },
            Entry::Track(src) => {
                let tags = cache.track_tags(src).ok_or_else(stale)?;
                Item::Track {
                    track: super::to_json(&track::Track::cached(&tags, cached_art(store, &tags))),
                }
            }
        });
    }
    let result = reply(&Page {
        library_id: index.library_id(),
        breadcrumbs,
        version: folder.version(),
        offset,
        total: folder.total(),
        folder_count: folder.child_count(),
        items,
    });
    if !cache.folder_current(&index) {
        return Err(stale());
    }
    result
}

pub(super) struct FolderQueue<'a> {
    pub placement: QueueRequest<'a>,
    id: FolderId,
    version: ListingVersion,
    scope: FolderScope,
}

impl<'a> FolderQueue<'a> {
    pub(super) fn parse(data: &'a Value) -> Result<Self, V6Error> {
        let placement = QueueRequest::parse(data)?;
        let id = token(data, "folder_id")?.ok_or_else(|| missing_field("folder_id"))?;
        let version = token(data, "version")?.ok_or_else(|| missing_field("version"))?;
        let scope = match req_str(data, "scope")? {
            "direct" => FolderScope::Direct,
            "recursive" => FolderScope::Recursive,
            _ => {
                return Err(V6Error::field(
                    ErrorCode::InvalidField,
                    "scope",
                    "Expected direct or recursive",
                ));
            }
        };

        Ok(Self {
            placement,
            id: FolderId(id.into()),
            version: ListingVersion(version.into()),
            scope,
        })
    }
    pub(super) fn execute(self, ctx: &Ctx) -> OpResult {
        let request = self.placement;
        let (cache, index) = snapshot(ctx.metadata_cache)?;
        let folder = resolve(&index, Some(&self.id), Some(self.version))?;
        let banned: HashSet<_> = ctx
            .providers
            .excluded_paths()
            .map_err(host_error)?
            .into_iter()
            .collect();
        let paths = folder
            .selection(cache, self.scope, &banned)
            .ok_or_else(unavailable)?;
        if !request.play.is_empty() && !paths.iter().any(|p| p == request.play) {
            return Err(V6Error::field(
                ErrorCode::InvalidField,
                "play",
                "Track is outside the playable selection",
            ));
        }
        if !cache.folder_current(&index) {
            return Err(stale());
        }
        request.queue_if(ctx, paths, || cache.folder_current(&index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{store::Db, test_dir::TestDir};
    use serde_json::json;
    fn populate(cache: &MetadataCache, rows: &[(&str, &str)]) {
        cache.reconcile(&[], 1);
        let paths: Vec<_> = rows.iter().map(|(src, _)| src.to_string()).collect();
        cache.replace_track_index(&paths);
        let tags: Vec<_> = rows
            .iter()
            .map(|(src, title)| CachedTags {
                src: src.to_string(),
                title: title.to_string(),
                ..Default::default()
            })
            .collect();
        cache.put_track_tags(&tags);
        cache.record_changes(Some(&paths), &[]);
    }

    #[test]
    fn drives_shares_and_mixed_pages_survive_a_warm_restart() {
        let dir = TestDir::new("folder-warm");
        let open = || MetadataCache::new(Db::open(dir.to_str().unwrap()));
        let cache = open();
        populate(
            &cache,
            &[
                (r"D:\Music\β\a.mp3", "A"),
                (r"D:\Music2\a.mp3", "A"),
                ("d:/Music/a.mp3", "z"),
                ("d:/Music/a.mp3", "z"),
                (r"D:\Music\c.mp3", "apple"),
                (r"D:\Music\b.mp3", "Apple"),
                (r"\\host\音楽\song.flac", "Song"),
                ("https://example.com/song", "Stream"),
                (r"\\user@host\private\a", "Secret"),
                (r"\\?\C:\a", "Device"),
                (r"E:\..\a", "Invalid"),
            ],
        );
        let read = |data| browse(&data, None, Some(&cache)).unwrap();
        let root = read(json!({}));
        assert_eq!(root["total"], 2);
        let roots = root["items"].as_array().unwrap();
        assert!(roots.iter().any(|r| r["name"] == r"\\host\音楽"));
        let drive = &roots.iter().find(|r| r["name"] == "D:").unwrap()["folder_id"];
        let children = read(json!({"folder_id":drive}));
        assert_eq!(children["total"], 2);
        let id = &children["items"][0]["folder_id"];
        let first = read(json!({"folder_id":id,"limit":2}));
        assert_eq!(first["total"], 4);
        assert_eq!(
            first["breadcrumbs"],
            json!([{"name":"Folders","folder_id":null},{"name":"D:","folder_id":drive},{"name":"Music","folder_id":id}])
        );
        assert_eq!(first["items"][0]["name"], "β");
        assert_eq!(first["items"][1]["track"]["src"], r"D:\Music\b.mp3");
        let next = read(json!({"folder_id":id,"offset":2,"version":first["version"]}));
        assert_eq!(next["items"][0]["track"]["title"], "apple");
        assert_eq!(next["items"][1]["track"]["title"], "z");
        drop(cache);
        let cache = open();
        cache.reconcile(&[], 1);
        assert_eq!(
            browse(&json!({"folder_id":id}), None, Some(&cache)).unwrap()["total"],
            4
        );
    }

    #[test]
    fn deleted_branches_and_switched_libraries_invalidate_handles() {
        let dir = TestDir::new("folder-switch");
        let cache = MetadataCache::new(Db::open(dir.to_str().unwrap()));
        let read = |data| browse(&data, None, Some(&cache));
        assert_eq!(read(json!({})).unwrap_err().code, ErrorCode::Unavailable);
        let rows = [(r"Z:\Music\a.mp3", "Song")];
        populate(&cache, &rows);
        let root = read(json!({})).unwrap();
        let drive = &root["items"][0]["folder_id"];
        let snapshot = cache.folder_index().unwrap();
        assert!(cache.folder_current(&snapshot));
        populate(&cache, &[]);
        assert!(!cache.folder_current(&snapshot));
        assert_eq!(
            read(json!({"version":root["version"]})).unwrap_err().code,
            ErrorCode::StaleList
        );
        assert_eq!(read(json!({})).unwrap()["total"], 0);
        assert_eq!(
            read(json!({"folder_id":drive})).unwrap_err().code,
            ErrorCode::NotFound
        );
        cache.forget_library();
        populate(&cache, &rows);
        assert_ne!(read(json!({})).unwrap()["items"][0]["folder_id"], *drive);
        assert_eq!(
            read(json!({"folder_id":r"\\host\share"})).unwrap_err().code,
            ErrorCode::NotFound
        );
        cache.replace_track_index(&[r"Z:\new.mp3".into()]);
        assert_eq!(read(json!({})).unwrap_err().code, ErrorCode::Unavailable);
    }

    #[test]
    fn malformed_fields_are_rejected_before_browsing() {
        for data in [
            json!({"folder_id":""}),
            json!({"folder_id":null}),
            json!({"version":7}),
            json!({"limit":-1}),
            json!({"offset":-1}),
        ] {
            assert_eq!(
                browse(&data, None, None).unwrap_err().code,
                ErrorCode::InvalidField
            );
        }
    }
    #[test]
    fn folder_placements_resolve_server_order_and_reject_stale_or_unrelated_play() {
        use crate::providers::MockProviders;
        use crate::server::commands_v6::dispatch;
        let dir = TestDir::new("folder-queue");
        let cache = MetadataCache::new(Db::open(dir.to_str().unwrap()));
        let rows = [
            (r"C:\Jazz\B\2", "b"),
            (r"C:\Jazz\A\1", "a"),
            (r"C:\Jazz\A\Live\3", "live"),
            (r"C:\Jazz\z", "Z"),
            (r"C:\Jazz\a", "a"),
            (r"C:\Jazz\skip", "skip"),
            (r"C:\Jazz2\other", "other"),
        ];
        populate(&cache, &rows);
        let provider = MockProviders {
            excluded_paths: vec![rows[5].0.into()],
            ..Default::default()
        };
        let ctx = Ctx {
            metadata_cache: Some(&cache),
            ..Ctx::new(&provider)
        };
        let read = |data| dispatch("library_folder", &data, &ctx).unwrap().unwrap();
        let root = read(json!({}));
        let drive = read(json!({"folder_id":root["items"][0]["folder_id"]}));
        let id = &drive["items"][0]["folder_id"];
        let page = read(json!({"folder_id":id,"limit":1}));
        assert_eq!(page["folder_count"], 2);
        assert!(provider.recorded().is_empty());
        let send = |scope: &str, mode: &str, play: &str| {
            dispatch("library_folder_queue",&json!({"folder_id":id,"version":page["version"],"scope":scope,"mode":mode,"play":play}),&ctx).unwrap()
        };
        assert_eq!(send("direct", "add_all", rows[3].0).unwrap()["count"], 2);
        assert_eq!(send("recursive", "last", "").unwrap()["count"], 5);
        assert_eq!(
            send("direct", "add_all", rows[1].0).unwrap_err().code,
            ErrorCode::InvalidField
        );
        assert_eq!(
            send("recursive", "add_all", rows[5].0).unwrap_err().code,
            ErrorCode::InvalidField
        );
        assert_eq!(
            send("all", "now", "").unwrap_err().code,
            ErrorCode::InvalidField
        );
        populate(&cache, &[]);
        assert_eq!(
            send("direct", "last", "").unwrap_err().code,
            ErrorCode::NotFound
        );
        populate(&cache, &rows);
        assert_eq!(
            send("recursive", "now", "").unwrap_err().code,
            ErrorCode::StaleList
        );
        let edits: Vec<_> = provider
            .recorded()
            .into_iter()
            .filter(|s| s.starts_with("queue("))
            .collect();
        assert_eq!(
            edits,
            [
                r"queue(AddAndPlay,[C:\Jazz\a,C:\Jazz\z],C:\Jazz\z)",
                r"queue(Last,[C:\Jazz\a,C:\Jazz\z,C:\Jazz\A\1,C:\Jazz\A\Live\3,C:\Jazz\B\2],)"
            ]
        );
    }

    #[test]
    fn failed_exclusions_preserve_the_queue_for_both_folder_scopes() {
        use crate::providers::{HostError, MockProviders};
        let dir = TestDir::new("folder-exclusions");
        let cache = MetadataCache::new(Db::open(dir.to_str().unwrap()));
        populate(&cache, &[(r"D:\Song.mp3", "Song")]);
        let provider = MockProviders {
            read_exclusions: Some(Box::new(|| Err(HostError::Unreachable(String::new())))),
            ..Default::default()
        };
        let ctx = Ctx {
            metadata_cache: Some(&cache),
            ..Ctx::new(&provider)
        };
        let root = browse(&json!({}), None, Some(&cache)).unwrap();
        let id = &root["items"][0]["folder_id"];
        let page = browse(&json!({"folder_id":id}), None, Some(&cache)).unwrap();
        for scope in ["direct", "recursive"] {
            let data = json!({"mode":"now","scope":scope,"folder_id":id,"version":page["version"]});
            let error = FolderQueue::parse(&data)
                .unwrap()
                .execute(&ctx)
                .unwrap_err();
            assert_eq!(error.code, ErrorCode::Unavailable);
        }
        assert_eq!(provider.recorded(), ["excluded_paths", "excluded_paths"]);
    }

    #[test]
    fn renaming_a_branch_preserves_siblings_and_expires_parent_pages() {
        let dir = TestDir::new("folder-rename");
        let cache = MetadataCache::new(Db::open(dir.to_str().unwrap()));
        let read = |data| browse(&data, None, Some(&cache));
        let sibling = (r"D:\Music2\Song.mp3", "Song");
        populate(&cache, &[(r"D:\Music\Album\Track.mp3", "Track"), sibling]);
        let root = read(json!({})).unwrap();
        let drive = &root["items"][0]["folder_id"];
        let before = read(json!({"folder_id":drive})).unwrap();
        let old = &before["items"][0]["folder_id"];
        let nested = read(json!({"folder_id":old})).unwrap();
        populate(&cache, &[(r"D:\Renamed\Album\Track.mp3", "Track"), sibling]);
        let next = read(json!({"folder_id":drive,"version":before["version"],"offset":1}));
        assert_eq!(next.unwrap_err().code, ErrorCode::StaleList);
        for id in [old, &nested["items"][0]["folder_id"]] {
            assert_eq!(
                read(json!({"folder_id":id})).unwrap_err().code,
                ErrorCode::NotFound
            );
        }
        let after = read(json!({"folder_id":drive})).unwrap();
        assert_eq!(after["items"][0], before["items"][1]);
        assert_eq!(after["items"][1]["name"], "Renamed");
    }
}
