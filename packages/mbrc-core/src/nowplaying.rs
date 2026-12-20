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
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

use crate::protocol::messages::{
    Cover, LastfmStatus, Lyrics, PlayerState, TrackDetails, TrackInfo,
};
use crate::providers::HostResult;
use crate::providers::prelude::*;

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
    track_generation: AtomicU64,
    seed: Mutex<()>,
    queue: Mutex<()>,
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
            track_generation: AtomicU64::new(0),
            seed: Mutex::new(()),
            queue: Mutex::new(()),
            list_version: AtomicU64::new(0),
            instance: crate::library_changes::new_epoch(),
        }
    }

    pub(crate) fn lock_queue(&self) -> MutexGuard<'_, ()> {
        self.queue.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub(crate) fn edit_queue<T>(cache: Option<&Self>, edit: impl FnOnce() -> T) -> T {
        let _guard = cache.map(Self::lock_queue);
        Self::edit_locked(cache, edit)
    }

    pub(crate) fn edit_queue_if<T>(
        cache: Option<&Self>,
        current: impl FnOnce() -> bool,
        edit: impl FnOnce() -> T,
    ) -> Option<T> {
        let _guard = cache.map(Self::lock_queue);
        current().then(|| Self::edit_locked(cache, edit))
    }

    fn edit_locked<T>(cache: Option<&Self>, edit: impl FnOnce() -> T) -> T {
        let result = edit();
        if let Some(cache) = cache {
            cache.bump_list_version();
        }
        result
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
        self.refresh_bundle(true);
    }

    pub(crate) fn invalidate_track(&self) {
        self.track_generation.fetch_add(1, Ordering::AcqRel);
    }

    fn generation(&self) -> u64 {
        self.track_generation.load(Ordering::Acquire)
    }

    pub fn refresh_track_bundle(&self) -> bool {
        self.refresh_bundle(!self.seeded.load(Ordering::Acquire))
    }

    fn refresh_bundle(&self, refresh_player: bool) -> bool {
        let generation = self
            .track_generation
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        if refresh_player {
            self.refresh_player();
        }
        let fetched = self.fetch_track();
        let mut state = self.write();
        if self.generation() != generation {
            return false;
        }
        let Some(fetched) = fetched else {
            self.seeded.store(false, Ordering::Release);
            return false;
        };
        state.take(fetched);
        self.seeded.store(true, Ordering::Release);
        true
    }

    fn fetch_track(&self) -> Option<Fetched> {
        let p = self.providers.as_ref();
        let track_info = p.track_info().ok()?;
        let fetched = Fetched {
            track_info,
            track_details: p.track_details().ok(),
            rating: p.rating().ok(),
            lfm: p.lfm_rating().ok(),
            cover: p.cover().ok(),
            lyrics: p.lyrics().ok(),
        };
        same_song(&p.track_info().ok()?, &fetched.track_info).then_some(fetched)
    }

    fn refresh_field<T>(
        &self,
        fetch: impl FnOnce(&dyn Providers) -> HostResult<T>,
        field: impl FnOnce(&mut NowPlaying) -> &mut T,
    ) -> bool {
        let generation = self.generation();
        let p = self.providers.as_ref();
        let Ok(before) = p.track_info() else {
            return false;
        };
        let Ok(value) = fetch(p) else {
            return false;
        };
        if !p.track_info().is_ok_and(|after| same_song(&before, &after)) {
            return false;
        }
        let mut state = self.write();
        if generation != self.generation() || !same_song(&state.track_info, &before) {
            return false;
        }
        *field(&mut state) = value;
        true
    }

    pub fn refresh_cover(&self) -> bool {
        self.refresh_field(|p| p.cover(), |state| &mut state.cover)
    }

    pub fn refresh_lyrics(&self) -> bool {
        self.refresh_field(|p| p.lyrics(), |state| &mut state.lyrics)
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

    fn ensure_seeded(&self) {
        if !self.seeded.load(Ordering::Acquire) {
            let _seed = self.seed.lock().unwrap_or_else(|e| e.into_inner());
            if !self.seeded.load(Ordering::Acquire) {
                self.refresh_all();
            }
        }
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, NowPlaying> {
        self.state.read().unwrap_or_else(|e| e.into_inner())
    }
    fn write(&self) -> std::sync::RwLockWriteGuard<'_, NowPlaying> {
        self.state.write().unwrap_or_else(|e| e.into_inner())
    }
}

pub(crate) struct PlayingSnapshot<'a> {
    pub track: TrackInfo,
    pub lfm: LastfmStatus,
    pub artwork: String,
    source: Option<(&'a NowPlayingCache, u64)>,
}

impl<'a> PlayingSnapshot<'a> {
    pub fn read(cache: Option<&'a NowPlayingCache>, p: &dyn Providers) -> HostResult<Self> {
        let Some(cache) = cache else {
            return Ok(Self {
                track: p.track_info()?,
                lfm: p.lfm_rating()?,
                artwork: String::new(),
                source: None,
            });
        };
        cache.ensure_seeded();
        let state = cache.read();
        Ok(Self {
            track: state.track_info.clone(),
            lfm: state.lfm,
            artwork: state.cover.cover.clone(),
            source: Some((cache, cache.generation())),
        })
    }

    pub fn still_playing(&self, current: &TrackInfo) -> bool {
        let matches = same_song(&self.track, current);
        if let Some((cache, generation)) = self.source {
            if cache.generation() != generation {
                return false;
            }
            if !matches {
                cache.seeded.store(false, Ordering::Release);
            }
        }
        matches
    }
}

/// What one track-scoped refresh read from the host; `None` where a call failed.
#[derive(Default)]
struct Fetched {
    track_info: TrackInfo,
    track_details: Option<TrackDetails>,
    rating: Option<String>,
    lfm: Option<LastfmStatus>,
    cover: Option<Cover>,
    lyrics: Option<Lyrics>,
}

impl NowPlaying {
    /// Takes a refresh in, under the one write lock.
    ///
    /// A failed read keeps the old value while the track is the same. Once the
    /// track has changed it clears instead, so the new track never shows the
    /// last one's cover, lyrics, rating or details until its own arrive.
    fn take(&mut self, fetched: Fetched) {
        let moved_on = !same_song(&fetched.track_info, &self.track_info);
        self.track_info = fetched.track_info;
        settle(&mut self.track_details, fetched.track_details, moved_on);
        settle(&mut self.rating, fetched.rating, moved_on);
        settle(&mut self.lfm, fetched.lfm, moved_on);
        settle(&mut self.cover, fetched.cover, moved_on);
        settle(&mut self.lyrics, fetched.lyrics, moved_on);
    }
}

/// Whether two reads describe one song.
///
/// The path alone is not enough: a stream keeps its URL while the songs it
/// plays change, and only the artist and title say a new one began.
fn same_song(a: &TrackInfo, b: &TrackInfo) -> bool {
    a.path == b.path && a.artist == b.artist && a.title == b.title
}

/// Overwrites `slot` only when the refresh produced a value; a provider error
/// (`None`) leaves the previous value in place.
fn set<T>(slot: &mut T, value: Option<T>) {
    if let Some(v) = value {
        *slot = v;
    }
}

/// [`set`] for a value that belongs to one track: cleared rather than kept when
/// the read failed and the track has changed.
fn settle<T: Default>(slot: &mut T, value: Option<T>, moved_on: bool) {
    match value {
        Some(v) => *slot = v,
        None if moved_on => *slot = T::default(),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::messages::{PlayState, ShuffleMode};
    use crate::providers::MockProviders;

    fn on_track(path: &str) -> NowPlaying {
        NowPlaying {
            track_info: TrackInfo {
                path: path.into(),
                ..Default::default()
            },
            cover: Cover {
                status: 200,
                cover: format!("art of {path}"),
            },
            rating: "4".into(),
            ..Default::default()
        }
    }

    /// A transient error on the new track's cover must not pass off the last
    /// track's cover as its own.
    #[test]
    fn a_failed_read_after_a_track_change_clears_rather_than_keeps() {
        let mut s = on_track("a.mp3");
        s.take(Fetched {
            track_info: on_track("b.mp3").track_info,
            ..Default::default()
        });
        assert_eq!(s.track_info.path, "b.mp3");
        assert_eq!(s.cover.cover, "");
        assert_eq!(s.rating, "");
    }

    /// A stream keeps one path while its songs change under it.
    #[test]
    fn a_new_song_on_the_same_stream_does_not_keep_the_last_one_s_art() {
        let mut s = on_track("http://radio.example/live");
        s.track_info.title = "First Song".into();
        let next = TrackInfo {
            title: "Second Song".into(),
            ..s.track_info.clone()
        };
        s.take(Fetched {
            track_info: next,
            ..Default::default()
        });
        assert_eq!(s.cover.cover, "");
    }

    #[test]
    fn a_failed_read_on_the_same_track_keeps_what_it_had() {
        let mut s = on_track("a.mp3");
        s.take(Fetched {
            track_info: on_track("a.mp3").track_info,
            ..Default::default()
        });
        assert_eq!(s.cover.cover, "art of a.mp3");
        assert_eq!(s.rating, "4");
    }

    #[test]
    fn stale_queue_edits_check_under_lock_and_leave_the_version_unchanged() {
        let cache = cache_with(MockProviders::default());
        let before = cache.list_version();
        let result = NowPlayingCache::edit_queue_if(
            Some(&cache),
            || {
                assert!(cache.queue.try_lock().is_err());
                false
            },
            || 42,
        );
        assert_eq!(result, None);
        assert_eq!(before, cache.list_version());
    }

    fn cache_with(m: MockProviders) -> NowPlayingCache {
        NowPlayingCache::new(Arc::new(m))
    }

    #[test]
    fn failed_identity_read_preserves_the_entire_previous_track() {
        let cache = cache_with(MockProviders {
            read_track: Some(Box::new(|| {
                Err(crate::providers::HostError::Failed(String::new()))
            })),
            cover: on_track("b.mp3").cover,
            ..Default::default()
        });
        *cache.write() = on_track("a.mp3");
        assert!(!cache.refresh_track_bundle());
        let state = cache.read();
        assert_eq!(state.track_info.path, "a.mp3");
        assert_eq!(state.cover.cover, "art of a.mp3");
        assert_eq!(state.rating, "4");
    }

    #[test]
    fn a_stream_switch_during_refresh_discards_the_bundle() {
        let first = AtomicBool::new(true);
        let cache = cache_with(MockProviders {
            read_track: Some(Box::new(move || {
                Ok(TrackInfo {
                    path: "https://radio.example/live".into(),
                    title: if first.swap(false, Ordering::Relaxed) {
                        "A"
                    } else {
                        "B"
                    }
                    .into(),
                    ..Default::default()
                })
            })),
            rating: "3".into(),
            ..Default::default()
        });
        assert!(!cache.refresh_track_bundle());
        assert_eq!(cache.read().rating, "");
        assert!(cache.refresh_track_bundle());
        assert_eq!(cache.read().track_info.title, "B");
    }

    #[test]
    fn a_late_refresh_cannot_replace_a_newer_track() {
        let (entered, started) = std::sync::mpsc::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let wait = Mutex::new(wait);
        let call = AtomicU64::new(0);
        let cache = cache_with(MockProviders {
            read_track: Some(Box::new(move || {
                let n = call.fetch_add(1, Ordering::Relaxed);
                if n == 0 {
                    entered.send(()).unwrap();
                    wait.lock()
                        .unwrap()
                        .recv_timeout(std::time::Duration::from_secs(5))
                        .unwrap();
                }
                Ok(on_track(if matches!(n, 0 | 3) { "a.mp3" } else { "b.mp3" }).track_info)
            })),
            ..Default::default()
        });
        std::thread::scope(|scope| {
            let earlier = scope.spawn(|| cache.refresh_track_bundle());
            started
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
            assert!(cache.refresh_track_bundle());
            release.send(()).unwrap();
            assert!(!earlier.join().unwrap());
        });
        assert_eq!(cache.read().track_info.path, "b.mp3");
    }

    #[test]
    fn artwork_and_lyrics_are_ignored_until_their_track_is_current() {
        let cache = cache_with(MockProviders {
            track_info: on_track("b.mp3").track_info,
            cover: on_track("b.mp3").cover,
            lyrics: Lyrics {
                lyrics: "B".into(),
                ..Default::default()
            },
            ..Default::default()
        });
        *cache.write() = on_track("a.mp3");
        assert!(!cache.refresh_cover());
        assert!(!cache.refresh_lyrics());
        assert_eq!(cache.read().cover.cover, "art of a.mp3");
        assert!(cache.read().lyrics.lyrics.is_empty());
    }

    #[test]
    fn queued_track_changes_invalidate_an_in_flight_artwork_read() {
        let cache = cache_with(MockProviders::default());
        assert!(!cache.refresh_field(
            |_| {
                cache.invalidate_track();
                Ok(on_track("a.mp3").cover)
            },
            |s| &mut s.cover
        ));
        assert!(cache.read().cover.cover.is_empty());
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
