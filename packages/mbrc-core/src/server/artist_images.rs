//! The artist pictures (#116): the fetcher's thread, clearing them, and the
//! events that tell V6 clients a picture landed or every one is gone.

use std::sync::Arc;

use super::commands_v6;
use crate::state::Core;

/// Starts the artist picture fetcher (#116) on a thread of its own.
///
/// A plain thread rather than a blocking task: it idles for the whole session,
/// and a Tokio runtime waits for its blocking tasks when it is dropped. It holds
/// neither the core nor the cover store, only the fetch queue, and ends when
/// networking stops, which retires it, cancels a web request in progress so a
/// stalled host cannot hold up MusicBee's close, and joins the thread.
pub(super) fn spawn_artist_images(core: &Arc<Core>) -> Option<std::thread::JoinHandle<()>> {
    #[cfg(windows)]
    {
        let musicbee = core.providers.clone();
        let backdrops = crate::cover::backdrops::Backdrops::beside(std::path::Path::new(
            &core.config.storage_path,
        ));
        let queue = core.cover_store.artists().queue();
        let store = Arc::downgrade(&core.cover_store);
        let tag_cache = Arc::downgrade(&core.metadata_cache);
        let weak = Arc::downgrade(core);
        let generation = queue.begin_worker();
        let client: Box<dyn mbrc_release::HttpClient + Send> =
            match crate::updates::http_client(&core.config) {
                Ok(client) => {
                    let canceller = client.canceller();
                    queue.on_retire(Box::new(move || canceller.cancel()));
                    Box::new(client)
                }
                Err(e) => {
                    tracing::warn!(error = %e, "artist pictures: web lookups unavailable");
                    Box::new(crate::cover::artist_fetch::Unavailable(e.to_string()))
                }
            };
        let spawned = std::thread::Builder::new()
            .name("mbrc-artist-images".into())
            .spawn(move || {
                let mut fetcher = crate::cover::artist_fetch::Fetcher::new(
                    client.as_ref(),
                    crate::cover::artist_fetch::Pace::polite(),
                );
                let tag_ids = crate::cover::artist_ids::TagIds::new(tag_cache);
                crate::cover::artist_fetch::run(
                    &queue,
                    &store,
                    &crate::cover::artist_fetch::Library {
                        musicbee: musicbee.as_ref(),
                        backdrops: &backdrops,
                        tagged_id: &|name| tag_ids.get(name),
                    },
                    &mut fetcher,
                    generation,
                    &|artist, hash| {
                        if let Some(core) = weak.upgrade() {
                            broadcast_artist_image(&core, artist, hash);
                        }
                    },
                );
            });
        spawned
            .inspect_err(|e| tracing::warn!(error = %e, "artist pictures: fetcher not started"))
            .ok()
    }
    #[cfg(not(windows))]
    {
        let _ = core;
        None
    }
}

/// Clears the artist pictures on a thread of its own, since it waits on a
/// picture being stored and deletes a file per picture; then tells V6 clients
/// and the settings panel.
pub fn clear_artist_images(core: &Arc<Core>) -> crate::ffi::types::MbrcResult {
    let clearing = core.clone();
    if core
        .workers
        .spawn("artist-clear", move || clear_artist_images_now(&clearing))
    {
        crate::ffi::types::MbrcResult::Ok
    } else {
        crate::ffi::types::MbrcResult::RuntimeError
    }
}

pub(super) fn clear_artist_images_now(core: &Core) {
    let Some(dropped) = core.cover_store.clear_artist_images() else {
        tracing::warn!("artist pictures not cleared: mbrc.redb could not be written");
        return;
    };
    tracing::info!(dropped, "artist pictures cleared");
    core.v6_broadcaster.broadcast(&[
        crate::server::commands_v6::Event::LibraryArtistImagesCleared.frame(serde_json::json!({})),
    ]);
    core.providers
        .emit_event(crate::ffi::types::HostEventType::CacheStatusChanged, &[]);
}

/// Tells V6 clients a queued artist picture has landed.
#[cfg(windows)]
fn broadcast_artist_image(core: &Core, artist: &str, hash: &str) {
    core.v6_broadcaster.broadcast(
        &[
            crate::server::commands_v6::Event::LibraryArtistImageUpdated.frame(artist_image_event(
                core.cover_store.artists(),
                artist,
                hash,
            )),
        ],
    );
}

/// `{artist, image_hash}`, with the picture's source and credit while it is
/// still the one stored.
#[cfg(any(windows, test))]
pub(super) fn artist_image_event(
    images: &crate::cover::artists::ArtistImages,
    artist: &str,
    hash: &str,
) -> serde_json::Value {
    let picture = images.picture(artist).filter(|p| p.image_hash == hash);
    commands_v6::to_json(&ArtistImageEvent {
        artist,
        image_hash: picture.is_none().then_some(hash),
        picture,
    })
}

/// The stored picture flattens in when it is still the one announced; else only its hash.
#[cfg(any(windows, test))]
#[derive(serde::Serialize)]
struct ArtistImageEvent<'a> {
    artist: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    image_hash: Option<&'a str>,
    #[serde(flatten)]
    picture: Option<crate::cover::artists::Picture>,
}
