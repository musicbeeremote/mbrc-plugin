//! The hookup to the library change log a syncing client reads, and the
//! switch to another library that starts it over.

use std::sync::atomic::Ordering;

use redb::Durability;

use super::{IndexMoved, MetadataCache};
use crate::library_changes::ChangeLog;
use crate::store::{META, TRACKS_SYNCED_AT};

impl MetadataCache {
    /// The library change log a syncing client reads.
    pub fn changes(&self) -> &ChangeLog {
        &self.changes
    }

    /// Files an index pass in the change log; the new generation if anything moved.
    ///
    /// No-op until validated, like every other write here: an unreconciled
    /// cache may be looking at the previous library.
    pub fn record_changes(&self, paths: Option<&[String]>, updated: &[String]) -> Option<u64> {
        if !self.is_validated() {
            return None;
        }
        self.changes.record(paths, updated)
    }

    pub(crate) fn membership_changed(&self) {
        self.membership_revision.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn membership_revision(&self) -> u64 {
        self.membership_revision.load(Ordering::Acquire)
    }

    pub(crate) fn publish_listing(
        &self,
        revision: u64,
        paths: &[String],
        edited: &[String],
    ) -> Option<u64> {
        if !self.is_validated() || revision != self.membership_revision() {
            return None;
        }
        let result = self.changes.try_record(Some(paths), edited);
        self.indexed_revision.store(
            if result.is_some() { revision } else { 0 },
            Ordering::Release,
        );
        result.flatten()
    }

    pub(crate) fn indexed_tracks<'a>(&self, paths: &[&'a str]) -> Option<Vec<&'a str>> {
        let revision = self.membership_revision();
        if !self.is_validated() || self.indexed_revision.load(Ordering::Acquire) != revision {
            return None;
        }
        let live = self.changes.try_live_among(paths.iter().copied())?;
        (self.membership_revision() == revision).then_some(live)
    }

    /// Those of `paths` in the music library as last listed. None until the
    /// cache is validated.
    pub fn in_library(&self, paths: &[String]) -> Vec<String> {
        if !self.is_validated() {
            return Vec::new();
        }
        self.changes.live_among(paths)
    }

    /// Forgets everything tied to the library itself, for a switch to another one.
    ///
    /// The change log starts a new epoch and the sync watermark goes, since both
    /// describe a library that is no longer the one loaded.
    pub fn forget_library(&self) {
        let _moved = IndexMoved(self);
        self.membership_changed();
        self.changes.reset();
        self.db.write(Durability::Immediate, |txn| {
            let mut meta = txn.open_table(META)?;
            meta.remove(TRACKS_SYNCED_AT)?;
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::metadata_cache::test_support::*;

    #[test]
    fn forgetting_the_library_resets_the_watermark_and_the_change_log() {
        let cache = temp_cache("forget");
        cache.reconcile(&[], 1);
        cache.set_tracks_synced_at(crate::timestamp::UnixSecs::new(12345));
        cache.record_changes(Some(&["/x.mp3".into()]), &[]);
        let before = cache.changes().head().unwrap();

        cache.forget_library();
        assert_eq!(cache.tracks_synced_at(), None);
        assert_eq!(cache.changes().head(), None);

        cache.record_changes(Some(&["/y.mp3".into()]), &[]);
        assert_ne!(cache.changes().head().unwrap().epoch, before.epoch);
    }

    /// A rebuild empties the index; the log is diffed against itself, so the
    /// same library listed again files nothing.
    #[test]
    fn a_rebuild_of_the_same_library_files_no_changes() {
        let cache = temp_cache("rebuild-quiet");
        cache.reconcile(&[], 1);
        let library: Vec<String> = vec!["/a.mp3".into(), "/b.mp3".into()];
        cache.replace_track_index(&library);
        cache.record_changes(Some(&library), &[]);

        cache.clear();
        cache.replace_track_index(&library);
        assert_eq!(cache.record_changes(Some(&library), &[]), None);
        assert_eq!(cache.changes().head().unwrap().generation, 1);
    }

    #[test]
    fn an_unvalidated_cache_files_no_changes() {
        let cache = temp_cache("changes-gate");
        assert_eq!(cache.record_changes(Some(&["/a.mp3".into()]), &[]), None);
        assert_eq!(cache.changes().head(), None);
    }
}
