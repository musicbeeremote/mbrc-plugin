use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use redb::ReadableTable;
use serde::Serialize;
use sha1::{Digest, Sha1};

use super::{CachedTags, MetadataCache, TRACK_PATHS, TRACK_TAGS};
use crate::store::open_if_present;

#[derive(Clone, Default, PartialEq, Eq, Hash, Serialize, PartialOrd, Ord)]
#[serde(transparent)]
pub(crate) struct FolderId(pub String);

#[derive(Serialize, PartialEq, Eq)]
#[serde(transparent)]
pub(crate) struct ListingVersion(pub String);

#[derive(Default)]
struct Folder {
    name: String,
    parent: Option<FolderId>,
    children: Vec<FolderId>,
    prefix: Box<str>,
    tracks: Vec<Box<str>>,
}

impl Folder {
    fn push_track(&mut self, directory: &str, src: &str) {
        if self.tracks.is_empty() {
            self.prefix = directory.into();
        } else if !self.prefix.is_empty() && *self.prefix != *directory {
            for name in &mut self.tracks {
                *name = format!("{}{name}", self.prefix).into_boxed_str();
            }
            self.prefix = Box::default();
        }
        self.tracks.push(src[self.prefix.len()..].into());
    }

    fn source(&self, pos: usize) -> String {
        [self.prefix.as_ref(), self.tracks[pos].as_ref()].concat()
    }
}

struct Tree {
    nodes: HashMap<FolderId, Folder>,
    epoch: String,
}

pub(crate) struct Index {
    tree: Arc<Tree>,
    version: String,
    orders: Mutex<HashMap<FolderId, Arc<[usize]>>>,
}

fn valid(s: &str) -> bool {
    !matches!(s, "" | "." | "..")
        && !s.contains([':', '?', '*', '|', '<', '>', '"'])
        && !s.chars().any(char::is_control)
}

fn components(src: &str) -> Option<Vec<String>> {
    let mut parts: Vec<_> = src.split(['\\', '/']).collect();
    let mut names = Vec::new();
    match parts.as_slice() {
        ["", "", host, share, ..] if valid(host) && valid(share) && !host.contains('@') => {
            names.push(format!(r"\\{host}\{share}"));
            parts.drain(..4);
        }
        [drive, ..]
            if drive.len() == 2
                && drive.ends_with(':')
                && drive.as_bytes()[0].is_ascii_alphabetic() =>
        {
            names.push(drive.to_ascii_uppercase());
            parts.remove(0);
        }
        _ => return None,
    }
    if !parts.iter().all(|p| valid(p)) {
        return None;
    }
    parts.pop()?;
    names.extend(parts.into_iter().map(str::to_owned));
    Some(names)
}

impl Tree {
    fn ensure_folder(&mut self, names: Vec<String>) -> FolderId {
        let mut parent = FolderId::default();
        for name in names {
            let key = format!("{}\0{}\0{}", self.epoch, parent.0, name.to_lowercase());
            let id = FolderId(URL_SAFE_NO_PAD.encode(Sha1::digest(key)));
            if !self.nodes.contains_key(&id) {
                self.nodes
                    .entry(parent.clone())
                    .or_default()
                    .children
                    .push(id.clone());
                self.nodes.insert(
                    id.clone(),
                    Folder {
                        name,
                        parent: Some(parent),
                        ..Default::default()
                    },
                );
            }
            parent = id;
        }
        parent
    }

    fn finish(&mut self) {
        let mut parents = Vec::new();
        for (id, folder) in &mut self.nodes {
            folder.tracks.sort_unstable();
            folder.tracks.dedup();
            folder.tracks.shrink_to_fit();
            if folder.children.len() > 1 {
                parents.push(id.clone());
            }
        }
        for parent in parents {
            let mut children = std::mem::take(
                &mut self
                    .nodes
                    .get_mut(&parent)
                    .expect("parent is in the tree")
                    .children,
            );
            children.sort_unstable();
            children.sort_by_cached_key(|id| self.nodes[id].name.to_lowercase());
            self.nodes
                .get_mut(&parent)
                .expect("parent is in the tree")
                .children = children;
        }
    }
}

impl MetadataCache {
    pub(super) fn invalidate_folder_orders(&self) {
        let mut slot = self.folders.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(index) = slot.as_ref() {
            *slot = Some(Arc::new(Index::new(index.tree.clone())));
        }
    }

    pub(crate) fn folder_index(&self) -> Option<Arc<Index>> {
        let mut slot = self.folders.lock().unwrap_or_else(|e| e.into_inner());
        if !self.is_validated() {
            return None;
        }
        let epoch = self.changes().head()?.epoch;
        if let Some(index) = slot.as_ref().filter(|i| i.tree.epoch == epoch) {
            return Some(index.clone());
        }
        let started = std::time::Instant::now();
        let before = crate::logging::memory_mib();
        let mut tree = self.db.read(|txn| {
            let Some(paths) = open_if_present(txn, TRACK_PATHS)? else {
                return Ok(None);
            };
            let tags = open_if_present(txn, TRACK_TAGS)?;
            let mut tree = Tree {
                nodes: HashMap::from([(
                    FolderId::default(),
                    Folder {
                        name: "Folders".into(),
                        ..Default::default()
                    },
                )]),
                epoch,
            };
            let mut previous = String::new();
            let mut folder_id = FolderId::default();
            for row in paths.iter()? {
                let (_, path) = row?;
                let src = path.value();
                let Some(split) = src.rfind(['\\', '/']) else {
                    continue;
                };
                let (directory, name) = src.split_at(split + 1);
                if directory != previous {
                    let Some(names) = components(src) else {
                        continue;
                    };
                    folder_id = tree.ensure_folder(names);
                    previous.clear();
                    previous.push_str(directory);
                } else if !valid(name) {
                    continue;
                }
                let Some(table) = &tags else { return Ok(None) };
                if table.get(src)?.is_none() {
                    return Ok(None);
                }
                tree.nodes
                    .get_mut(&folder_id)
                    .expect("folder was inserted")
                    .push_track(directory, src);
            }
            Ok(Some(tree))
        })??;
        tree.finish();
        if let (Some((rss_before, private_before)), Some((rss_after, private_after))) =
            (before, crate::logging::memory_mib())
        {
            tracing::info!(
                folder_count = tree.nodes.len() - 1,
                elapsed_ms = started.elapsed().as_millis() as u64,
                rss_before_mib = rss_before,
                rss_after_mib = rss_after,
                private_before_mib = private_before,
                private_after_mib = private_after,
            );
        }
        let index = Arc::new(Index::new(Arc::new(tree)));
        *slot = Some(index.clone());
        Some(index)
    }

    pub(crate) fn folder_current(&self, index: &Arc<Index>) -> bool {
        self.folders
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|i| Arc::ptr_eq(i, index))
            && self.is_validated()
            && self
                .changes()
                .head()
                .is_some_and(|c| c.epoch == index.tree.epoch)
    }

    fn title_order(&self, folder: &Folder) -> Option<Arc<[usize]>> {
        if folder.tracks.is_empty() {
            return Some(Arc::from([]));
        }
        let mut titles = self.db.read(|txn| {
            let Some(table) = open_if_present(txn, TRACK_TAGS)? else {
                return Ok(None);
            };
            let mut titles = Vec::with_capacity(folder.tracks.len());
            let mut src = folder.prefix.to_string();
            for (pos, name) in folder.tracks.iter().enumerate() {
                src.truncate(folder.prefix.len());
                src.push_str(name);
                let Some(bytes) = table.get(src.as_str())? else {
                    return Ok(None);
                };
                let Ok(tag) = rmp_serde::from_slice::<CachedTags>(bytes.value()) else {
                    return Ok(None);
                };
                titles.push((tag.title.to_lowercase(), pos));
            }
            Ok(Some(titles))
        })??;
        titles.sort_unstable_by(|(a, i), (b, j)| {
            a.cmp(b)
                .then_with(|| folder.tracks[*i].cmp(&folder.tracks[*j]))
        });
        Some(titles.into_iter().map(|(_, pos)| pos).collect())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FolderScope {
    Direct,
    Recursive,
}

pub(crate) struct Listing<'a> {
    index: &'a Index,
    id: &'a FolderId,
    folder: &'a Folder,
}

pub(crate) enum Entry<'a> {
    Child { id: &'a FolderId, name: &'a str },
    Track(String),
}

impl Index {
    pub(crate) fn library_id(&self) -> &str {
        &self.tree.epoch
    }
    fn new(tree: Arc<Tree>) -> Self {
        Self {
            tree,
            version: crate::library_changes::new_epoch(),
            orders: Mutex::default(),
        }
    }

    pub(crate) fn listing(&self, id: Option<&FolderId>) -> Option<Listing<'_>> {
        let (id, folder) = self
            .tree
            .nodes
            .get_key_value(id.unwrap_or(&FolderId::default()))?;
        Some(Listing {
            index: self,
            id,
            folder,
        })
    }

    fn order(&self, cache: &MetadataCache, id: &FolderId) -> Option<Arc<[usize]>> {
        let mut orders = self.orders.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(order) = orders.get(id) {
            return Some(order.clone());
        }
        let order = cache.title_order(&self.tree.nodes[id])?;
        orders.insert(id.clone(), order.clone());
        Some(order)
    }
}

impl Listing<'_> {
    pub(crate) fn version(&self) -> ListingVersion {
        ListingVersion(format!("{}.{}", self.index.version, self.id.0))
    }

    pub(crate) fn breadcrumbs(&self) -> Vec<(Option<&FolderId>, &str)> {
        let mut path = Vec::new();
        let mut current = Some(self.id);
        while let Some(key) = current {
            let node = &self.index.tree.nodes[key];
            path.push((node.parent.as_ref().map(|_| key), node.name.as_str()));
            current = node.parent.as_ref();
        }
        path.reverse();
        path
    }

    pub(crate) fn child_count(&self) -> usize {
        self.folder.children.len()
    }
    pub(crate) fn total(&self) -> usize {
        self.child_count() + self.folder.tracks.len()
    }

    pub(crate) fn page(
        &self,
        cache: &MetadataCache,
        offset: usize,
        limit: usize,
    ) -> Option<impl Iterator<Item = Entry<'_>>> {
        let order = self.index.order(cache, self.id)?;
        Some((offset..self.total()).take(limit).map(move |pos| {
            if let Some(id) = self.folder.children.get(pos) {
                Entry::Child {
                    id,
                    name: &self.index.tree.nodes[id].name,
                }
            } else {
                Entry::Track(self.folder.source(order[pos - self.child_count()]))
            }
        }))
    }

    pub(crate) fn selection(
        &self,
        cache: &MetadataCache,
        scope: FolderScope,
        banned: &HashSet<String>,
    ) -> Option<Vec<String>> {
        let mut pending = vec![self.id];
        let mut paths = Vec::new();
        while let Some(id) = pending.pop() {
            let folder = &self.index.tree.nodes[id];
            let order = self.index.order(cache, id)?;
            paths.extend(
                order
                    .iter()
                    .map(|pos| folder.source(*pos))
                    .filter(|src| !banned.contains(src)),
            );
            if scope == FolderScope::Recursive {
                pending.extend(folder.children.iter().rev());
            }
        }
        Some(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata_cache::test_support::{temp_cache, track};

    #[test]
    fn sibling_order_uses_lowercase_names_at_each_depth() {
        let mut tree = Tree {
            nodes: HashMap::new(),
            epoch: "order".into(),
        };
        for parent in ["Zulu", "alpha"] {
            for child in ["Beta", "apple"] {
                tree.ensure_folder(vec![parent.into(), child.into()]);
            }
        }
        tree.finish();
        let names = |id: &FolderId| {
            tree.nodes[id]
                .children
                .iter()
                .map(|child| tree.nodes[child].name.as_str())
                .collect::<Vec<_>>()
        };
        let root = FolderId::default();
        assert_eq!(names(&root), ["alpha", "Zulu"]);
        for id in &tree.nodes[&root].children {
            assert_eq!(names(id), ["apple", "Beta"]);
        }
    }

    #[test]
    fn tag_changes_keep_the_tree_and_refresh_the_order() {
        let cache = temp_cache("folder-orders");
        cache.reconcile(&[], 1);
        let paths = vec![r"C:\a".to_string(), r"C:\b".to_string()];
        cache.replace_track_index(&paths);
        cache.put_track_tags(&[track(&paths[0], "A", 0), track(&paths[1], "B", 0)]);
        cache.record_changes(Some(&paths), &[]);
        let before = cache.folder_index().unwrap();
        let id = &before.tree.nodes[&FolderId::default()].children[0];
        let first = before.order(&cache, id).unwrap();
        assert_eq!(&*first, &[0, 1]);
        assert!(Arc::ptr_eq(&first, &before.order(&cache, id).unwrap()));
        cache.drop_track_tags(&paths[..1]);
        assert!(cache.folder_index().unwrap().order(&cache, id).is_none());
        cache.put_track_tags(&[track(&paths[0], "Z", 0)]);
        let after = cache.folder_index().unwrap();
        assert!(!cache.folder_current(&before));
        assert!(Arc::ptr_eq(&before.tree, &after.tree));
        assert_eq!(&*after.order(&cache, id).unwrap(), &[1, 0]);
    }

    #[test]
    fn exact_directory_prefixes_are_shared_and_invalid_leaves_are_excluded() {
        let cache = temp_cache("folder-prefix");
        cache.reconcile(&[], 1);
        let first = r"\\nas\音楽\a.flac";
        let last = r"\\nas\音楽\ζ.flac";
        let paths = [
            last,
            r"\\nas\音楽\..",
            r"\\nas\音楽\bad:name",
            r"\\nas\音楽\",
            first,
            last,
        ]
        .map(String::from);
        cache.replace_track_index(&paths);
        cache.put_track_tags(&[track(first, "Title", 0), track(last, "title", 0)]);
        cache.record_changes(Some(&paths), &[]);
        let index = cache.folder_index().unwrap();
        let id = &index.tree.nodes[&FolderId::default()].children[0];
        let folder = index.listing(Some(id)).unwrap();
        assert_eq!(folder.total(), 2);
        assert_eq!(folder.folder.prefix.as_ref(), r"\\nas\音楽\");
        assert_eq!(folder.folder.tracks[0].as_ref(), "a.flac");
        let page = folder.page(&cache, 1, 1).unwrap().next().unwrap();
        assert!(matches!(page, Entry::Track(src) if src == last));
        let banned = HashSet::from([first.to_owned()]);
        assert_eq!(
            folder
                .selection(&cache, FolderScope::Direct, &banned)
                .unwrap(),
            [last]
        );
    }

    #[test]
    fn repeated_and_mixed_directory_spellings_preserve_exact_queue_paths() {
        let cache = temp_cache("folder-spelling");
        cache.reconcile(&[], 1);
        let a = r"C:\Music\same.mp3";
        let b = "c:/music/same.mp3";
        let c = r"C:\Music\子\a.mp3";
        let d = r"C:\MUSIC\other.mp3";
        let paths = [a, c, b, d, a, b].map(String::from);
        cache.replace_track_index(&paths);
        cache.put_track_tags(
            &paths
                .iter()
                .map(|src| track(src, "Title", 0))
                .collect::<Vec<_>>(),
        );
        cache.record_changes(Some(&paths), &[]);
        let index = cache.folder_index().unwrap();
        let drive = &index.tree.nodes[&FolderId::default()].children[0];
        let id = &index.tree.nodes[drive].children[0];
        let folder = index.listing(Some(id)).unwrap();
        assert_eq!(folder.total(), 4);
        assert_eq!(
            folder
                .selection(&cache, FolderScope::Direct, &HashSet::new())
                .unwrap(),
            [d, a, b]
        );
        assert_eq!(
            folder
                .selection(
                    &cache,
                    FolderScope::Recursive,
                    &HashSet::from([a.to_owned()])
                )
                .unwrap(),
            [d, b, c]
        );
    }
}
