//! The tag-editing fields of every track, [`TagRows`], read once from the
//! host and patched in place by an edit.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::MetadataCache;

/// Every track's values of the tag-editing fields, by path, each row in the
/// order the reader asked for them.
pub type TagRows = HashMap<String, Vec<String>>;

impl MetadataCache {
    fn kept_tag_rows(&self) -> Option<Arc<TagRows>> {
        self.tag_rows
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The tag rows, kept from an earlier read or read now by `read`.
    ///
    /// One reader at a time: a second caller waits and is answered from the
    /// first one's rows. Rows a patch or an index change overtook are
    /// returned but not kept, since they may hold the values being replaced.
    ///
    /// # Errors
    /// Whatever `read` failed with.
    pub fn tag_rows_or_read<E>(
        &self,
        read: impl FnOnce() -> Result<TagRows, E>,
    ) -> Result<Arc<TagRows>, E> {
        if let Some(rows) = self.kept_tag_rows() {
            return Ok(rows);
        }
        let _reading = self.tag_rows_read.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rows) = self.kept_tag_rows() {
            return Ok(rows);
        }
        let generation = self.tags_generation.load(Ordering::Acquire);
        let rows = Arc::new(read()?);
        let mut kept = self.tag_rows.lock().unwrap_or_else(|e| e.into_inner());
        if self.tags_generation.load(Ordering::Acquire) == generation {
            *kept = Some(rows.clone());
        }
        Ok(rows)
    }

    /// Replaces the kept rows of tracks that were edited.
    ///
    /// A path with no kept row is skipped: it is not a library track, and its
    /// values would count in every tally of the library's.
    pub fn patch_tag_rows(&self, rows: Vec<(String, Vec<String>)>) {
        let mut kept = self.tag_rows.lock().unwrap_or_else(|e| e.into_inner());
        self.tags_generation.fetch_add(1, Ordering::AcqRel);
        if let Some(all) = kept.as_mut() {
            let all = Arc::make_mut(all);
            for (path, values) in rows {
                if let Some(slot) = all.get_mut(&path) {
                    *slot = values;
                }
            }
        }
    }

    /// Whether any tag rows are kept.
    pub fn has_tag_rows(&self) -> bool {
        self.kept_tag_rows().is_some()
    }
}
