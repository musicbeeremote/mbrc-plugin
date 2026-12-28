use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use redb::ReadableTable;

use super::{MetadataCache, TRACK_PATHS};

pub type CustomValues = Box<[(i32, Box<str>)]>;
pub type TagRows = HashMap<Box<str>, CustomValues>;

impl MetadataCache {
    pub(crate) fn visit_tag_paths<E>(
        &self,
        size: usize,
        mut visit: impl FnMut(Vec<String>) -> Result<(), E>,
    ) -> Option<Result<(), E>> {
        self.db.read(|txn| {
            let paths = txn.open_table(TRACK_PATHS)?;
            let mut batch = Vec::with_capacity(size);
            for row in paths.iter()? {
                let (_, path) = row?;
                batch.push(path.value().to_owned());
                if batch.len() == size {
                    if let Err(e) = visit(batch) {
                        return Ok(Err(e));
                    }
                    batch = Vec::with_capacity(size);
                }
            }
            if batch.is_empty() {
                Ok(Ok(()))
            } else {
                Ok(visit(batch))
            }
        })
    }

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

    pub(crate) fn refresh_tag_rows<E>(
        &self,
        refresh: impl FnOnce(&mut TagRows) -> Result<(), E>,
    ) -> Result<(), E> {
        let (generation, mut rows) = {
            let mut kept = self.tag_rows.lock().unwrap_or_else(|e| e.into_inner());
            let generation = self
                .tags_generation
                .fetch_add(1, Ordering::AcqRel)
                .wrapping_add(1);
            let Some(rows) = kept.take() else {
                return Ok(());
            };
            (generation, rows)
        };
        let Some(unique) = Arc::get_mut(&mut rows) else {
            return Ok(());
        };
        refresh(unique)?;
        let mut kept = self.tag_rows.lock().unwrap_or_else(|e| e.into_inner());
        if self.tags_generation.load(Ordering::Acquire) == generation && kept.is_none() {
            *kept = Some(rows);
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn has_tag_rows(&self) -> bool {
        self.kept_tag_rows().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata_cache::test_support::temp_cache;

    #[test]
    fn edit_during_initial_read_prevents_stale_publication() {
        let cache = temp_cache("tag-initial-edit");
        cache
            .tag_rows_or_read(|| {
                cache.refresh_tag_rows::<()>(|_| panic!())?;
                Ok::<_, ()>(TagRows::new())
            })
            .unwrap();
        assert!(!cache.has_tag_rows());
    }

    #[test]
    fn shared_rows_are_evicted_without_copying_or_changing_a_reader() {
        let cache = temp_cache("tag-shared-edit");
        let reader = cache
            .tag_rows_or_read(|| {
                Ok::<_, ()>(TagRows::from([("a".into(), CustomValues::default())]))
            })
            .unwrap();
        cache.refresh_tag_rows::<()>(|_| panic!()).unwrap();
        assert!(reader.contains_key("a"));
        assert!(!cache.has_tag_rows());
    }

    #[test]
    fn failed_refresh_discards_partial_updates() {
        let cache = temp_cache("tag-failed-edit");
        cache
            .tag_rows_or_read(|| Ok::<_, ()>(TagRows::new()))
            .unwrap();
        let result = cache.refresh_tag_rows(|rows| {
            rows.insert("a".into(), CustomValues::default());
            Err(())
        });
        assert!(result.is_err());
        assert!(!cache.has_tag_rows());
    }

    #[test]
    fn a_second_edit_invalidates_an_in_flight_patch() {
        let cache = temp_cache("tag-overlapping-edit");
        cache
            .tag_rows_or_read(|| Ok::<_, ()>(TagRows::new()))
            .unwrap();
        cache
            .refresh_tag_rows(|_| cache.refresh_tag_rows::<()>(|_| panic!()))
            .unwrap();
        assert!(!cache.has_tag_rows());
    }
}
