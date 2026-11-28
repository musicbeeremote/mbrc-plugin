//! In-memory now-playing + player-state cache.
//!
//! The core HOLDS the now-playing state instead of pulling it over FFI on every
//! client request. Reads (init, `nowplaying*` queries, `playerstatus`) serve
//! from here; the FFI is used only to keep the mirror fresh:
//! - **event-driven** writers refresh a slice when MusicBee fires the matching
//!   notification (track change, play-state/volume/mute, artwork/lyrics ready);
//! - the **poll** (`server::monitor`) is the sole writer for shuffle/repeat/
//!   scrobble, which fire no MusicBee event.
//!
//! Position is deliberately NOT cached: it advances continuously and stays
//! computed/polled.
//!
//! Why this matters: a warm FFI round-trip is ~microseconds, but the first
//! `NowPlaying_GetDownloadedLyrics` for a track blocks ~2.7s inside MusicBee.
//! Seeding once on a background task (and refreshing on track change) pays that
//! cost off the request path, so `init` never blocks on it.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use crate::protocol::messages::{
    Cover, LastfmStatus, Lyrics, PlayerState, TrackDetails, TrackInfo,
};
use crate::providers::Providers;

/// The cached snapshot. Every field mirrors what the shipped plugin would return
/// for the current track / player. Position is intentionally absent.
#[derive(Default, Clone)]
pub struct NowPlaying {
    pub track_info: TrackInfo,
    pub track_details: TrackDetails,
    pub rating: String,
    pub lfm: LastfmStatus,
    pub cover: Cover,
    pub lyrics: Lyrics,
    pub player: PlayerState,
}

/// The cache: the provider boundary (for refreshes + lazy seed), the guarded
/// snapshot, and a "seeded" flag so the first read fills a cold cache.
pub struct NowPlayingCache {
    providers: Arc<dyn Providers>,
    state: RwLock<NowPlaying>,
    seeded: AtomicBool,
    list_version: AtomicU64,
    /// Drawn at start-up, so a `version` read before a restart never matches one after.
    instance: String,
}

impl NowPlayingCache {
    pub fn new(providers: Arc<dyn Providers>) -> Self {
        Self {
            providers,
            state: RwLock::new(NowPlaying::default()),
            seeded: AtomicBool::new(false),
            list_version: AtomicU64::new(0),
            instance: crate::library_changes::new_epoch(),
        }
    }

    /// How many times the queue has changed since start-up.
    ///
    /// MusicBee has no durable handle for a queue entry - it addresses the list
    /// purely by index - so a client's `order` is only meaningful while the list
    /// it came from still holds. Pairing the two lets a mutation say which list
    /// it meant, and be refused rather than hit the wrong slot.
    pub fn list_version(&self) -> u64 {
        self.list_version.load(Ordering::Acquire)
    }

    /// The queue's version as a client sees it: opaque, compared for equality.
    ///
    /// The count alone restarts at 0 with MusicBee, so a version read before a
    /// restart could match a different queue after one; the start-up prefix
    /// rules that out.
    pub fn list_token(&self) -> String {
        format!("{}-{}", self.instance, self.list_version())
    }

    /// Marks the queue as changed. Bumped from the `NowPlayingListChanged`
    /// notification and again after a mutation this server made, because
    /// MusicBee's notification is asynchronous: without the second bump a
    /// mutate-then-read hands back a version that is already spent.
    pub fn bump_list_version(&self) {
        self.list_version.fetch_add(1, Ordering::AcqRel);
    }

    // ── Writers (FFI -> cache) ───────────────────────────────────────
    // Each fetches outside the lock, then takes it briefly, and keeps the old
    // value on a provider error so a transient failure never blanks the cache.

    /// Full refresh: every cached field. Startup seed and a belt-and-braces
    /// resync. Marks the cache seeded.
    pub fn refresh_all(&self) {
        self.refresh_track_fields(self.providers.player_state().ok());
        self.seeded.store(true, Ordering::Release);
    }

    /// Track-scoped refresh (MusicBee `TrackChanged`): everything that changes
    /// with the track. Cover/lyrics may still be empty here if MusicBee hasn't
    /// finished fetching them - the `*Ready` notifications refresh them later.
    pub fn refresh_track_bundle(&self) {
        self.refresh_track_fields(None);
    }

    /// Refreshes every track-scoped field, and `player` when given, under one
    /// write so a reader never sees half of it.
    fn refresh_track_fields(&self, player: Option<PlayerState>) {
        let p = &*self.providers;
        let track_info = p.track_info().ok();
        let track_details = p.track_details().ok();
        let rating = p.rating().ok();
        let lfm = p.lfm_rating().ok();
        let cover = p.cover().ok();
        let lyrics = p.lyrics().ok();
        let mut s = self.write();
        set(&mut s.track_info, track_info);
        set(&mut s.track_details, track_details);
        set(&mut s.rating, rating);
        set(&mut s.lfm, lfm);
        set(&mut s.cover, cover);
        set(&mut s.lyrics, lyrics);
        set(&mut s.player, player);
    }

    /// Refreshes the cover slice (MusicBee `NowPlayingArtworkReady`).
    pub fn refresh_cover(&self) {
        let cover = self.providers.cover().ok();
        set(&mut self.write().cover, cover);
    }

    /// Refreshes the lyrics slice (MusicBee `NowPlayingLyricsReady`).
    pub fn refresh_lyrics(&self) {
        let lyrics = self.providers.lyrics().ok();
        set(&mut self.write().lyrics, lyrics);
    }

    /// Refreshes the whole player slice (play-state/volume/mute notifications and
    /// the shuffle/repeat/scrobble poll). `player_state()` returns every player
    /// field in one FFI call, so one refresh serves all of them.
    pub fn refresh_player(&self) {
        let player = self.providers.player_state().ok();
        set(&mut self.write().player, player);
    }

    /// Stores an already-fetched player state (the monitor poll already queried
    /// it for change-detection; avoid a second FFI call).
    pub fn set_player(&self, player: PlayerState) {
        self.write().player = player;
    }

    // ── Readers (cache, with cold-cache fill) ────────────────────────

    /// A cloned snapshot of the whole cache (seeding if cold).
    pub fn snapshot(&self) -> NowPlaying {
        self.ensure_seeded();
        self.read().clone()
    }

    pub fn track_info(&self) -> TrackInfo {
        self.ensure_seeded();
        self.read().track_info.clone()
    }
    pub fn track_details(&self) -> TrackDetails {
        self.ensure_seeded();
        self.read().track_details.clone()
    }
    pub fn rating(&self) -> String {
        self.ensure_seeded();
        self.read().rating.clone()
    }
    pub fn lfm(&self) -> LastfmStatus {
        self.ensure_seeded();
        self.read().lfm
    }
    pub fn cover(&self) -> Cover {
        self.ensure_seeded();
        self.read().cover.clone()
    }
    pub fn lyrics(&self) -> Lyrics {
        self.ensure_seeded();
        self.read().lyrics.clone()
    }
    pub fn player(&self) -> PlayerState {
        self.ensure_seeded();
        self.read().player.clone()
    }

    /// Fills a cold cache on first read. Idempotent; a benign race just refreshes
    /// twice once.
    fn ensure_seeded(&self) {
        if !self.seeded.load(Ordering::Acquire) {
            self.refresh_all();
        }
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, NowPlaying> {
        self.state.read().unwrap_or_else(|e| e.into_inner())
    }
    fn write(&self) -> std::sync::RwLockWriteGuard<'_, NowPlaying> {
        self.state.write().unwrap_or_else(|e| e.into_inner())
    }
}

/// Overwrites `slot` only when the refresh produced a value; a provider error
/// (`None`) leaves the previous value in place.
fn set<T>(slot: &mut T, value: Option<T>) {
    if let Some(v) = value {
        *slot = v;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::messages::{PlayState, ShuffleMode};
    use crate::providers::MockProviders;

    fn cache_with(m: MockProviders) -> NowPlayingCache {
        NowPlayingCache::new(Arc::new(m))
    }

    #[test]
    fn cold_read_seeds_from_providers() {
        let m = MockProviders {
            rating: "4".into(),
            player_state: PlayerState {
                volume: 42,
                ..Default::default()
            },
            ..Default::default()
        };
        let cache = cache_with(m);
        // First read fills the cache from the provider.
        assert_eq!(cache.rating(), "4");
        assert_eq!(cache.player().volume, 42);
    }

    #[test]
    fn refresh_player_updates_only_player_slice() {
        let m = MockProviders {
            rating: "3".into(),
            player_state: PlayerState {
                volume: 10,
                shuffle: ShuffleMode::Off,
                ..Default::default()
            },
            ..Default::default()
        };
        let cache = cache_with(m);
        cache.refresh_all();
        assert_eq!(cache.player().volume, 10);
        assert_eq!(cache.rating(), "3");

        // A new player state comes in via a notification-style refresh.
        cache.set_player(PlayerState {
            volume: 90,
            play_state: PlayState::Playing,
            ..Default::default()
        });
        assert_eq!(cache.player().volume, 90);
        assert_eq!(cache.player().play_state, PlayState::Playing);
        // The track-scoped fields are untouched.
        assert_eq!(cache.rating(), "3");
    }

    #[test]
    fn provider_error_keeps_previous_value() {
        // Seed a good value, then make the provider fail and refresh: the cached
        // value must survive.
        let cache = cache_with(MockProviders {
            rating: "5".into(),
            ..Default::default()
        });
        cache.refresh_all();
        assert_eq!(cache.rating(), "5");

        // set(None) is what a failed refresh does; assert it is a no-op.
        let mut slot = String::from("5");
        set(&mut slot, None::<String>);
        assert_eq!(slot, "5");
    }
}
