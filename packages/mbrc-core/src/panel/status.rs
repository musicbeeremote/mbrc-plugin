//! The read-only status payloads the settings panel's groups render.

use crate::config::Config;
use crate::state::core_handle;
use crate::timestamp::UnixSecs;

/// Cache health surfaced to the settings panel. Field names are the MessagePack
/// keys the host reads by (contractless resolver), so they must match the C#
/// `CoreCacheStatus` DTO.
#[derive(serde::Serialize)]
struct CacheStatus {
    /// Tracks in the cached browse list (0 if never cached).
    tracks_cached: u32,
    /// Albums with a cached, resized cover.
    covers_cached: u32,
    /// A reconcile / cache build is currently running.
    building: bool,
    /// The metadata (browse) cache is validated and serving from redb.
    metadata_ready: bool,
    /// Whether artist pictures are being downloaded (#116).
    artist_images_enabled: bool,
    /// Artists with a stored picture.
    artist_images: u32,
    /// The disk those pictures use, and may use, in bytes.
    artist_image_bytes: u64,
    artist_image_budget: u64,
    /// Artists looked up and found to have no picture, or no sure match.
    artist_images_not_found: u32,
    artist_images_ambiguous: u32,
    /// Artists whose last lookup failed, to be tried again later.
    artist_images_failed: u32,
    /// Artists waiting for the fetcher.
    artist_images_waiting: u32,
    /// The disk budget the settings accept, in MiB, for the panel's control.
    artist_images_budget_min_mb: u64,
    artist_images_budget_max_mb: u64,
}

/// Serializes the current cache status as MessagePack for the settings panel.
/// `None` if the core is not initialized.
pub(super) fn cache_status_bytes() -> Option<Vec<u8>> {
    let core = core_handle()?;
    let artists = core.cover_store.artists();
    let images = artists.summary();
    let saturate = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let status = CacheStatus {
        tracks_cached: crate::server::commands::library::cached_tracks_count(&core.metadata_cache)
            as u32,
        covers_cached: core.cover_store.cached_count() as u32,
        building: core.is_reconciling(),
        metadata_ready: core.metadata_cache.is_validated(),
        artist_images_enabled: artists.is_enabled(),
        artist_images: saturate(images.stored),
        artist_image_bytes: images.used_bytes,
        artist_image_budget: images.budget_bytes,
        artist_images_not_found: saturate(images.not_found),
        artist_images_ambiguous: saturate(images.ambiguous),
        artist_images_failed: saturate(images.errors),
        artist_images_waiting: saturate(images.waiting),
        artist_images_budget_min_mb: *crate::config::ARTIST_IMAGES_BUDGET_MB.start(),
        artist_images_budget_max_mb: *crate::config::ARTIST_IMAGES_BUDGET_MB.end(),
    };
    rmp_serde::to_vec_named(&status).ok()
}

/// Serializes the recent blocked-connection entries (newest first) as MessagePack
/// for the settings panel. `None` if the core is not initialized; an empty log
/// serializes to an empty array (not `None`).
pub(super) fn recent_blocked_bytes() -> Option<Vec<u8>> {
    let core = core_handle()?;
    rmp_serde::to_vec_named(&core.blocked.recent()).ok()
}

/// Compares the saved settings with the ones the running core started with.
pub(super) fn restart_status_bytes() -> Option<Vec<u8>> {
    let core = core_handle()?;
    let saved = Config::load(&core.config.storage_path);
    let needed = core.config.needs_restart_for(&saved);
    rmp_serde::to_vec_named(&crate::ffi::dtos::RestartStatus { needed }).ok()
}

/// The Web remote group's state for the settings panel.
pub(super) fn web_status_bytes() -> Option<Vec<u8>> {
    let core = core_handle()?;
    let paired: Vec<crate::ffi::dtos::PairedBrowser> = core
        .pairing
        .paired()
        .into_iter()
        .map(|client| crate::ffi::dtos::PairedBrowser {
            id: client.id.into_string(),
            label: client.label,
            paired_at: client.paired_at.get(),
            last_seen: UnixSecs::or_zero(client.last_seen),
        })
        .collect();
    let status = crate::ffi::dtos::WebStatus {
        enabled: core.config.web_enabled,
        auth_required: core.config.web_auth_required,
        pairing_code: core.pairing.current_code().unwrap_or_default(),
        pairing_code_expires_in: core.pairing.code_expires_in(),
        paired_count: paired.len() as i32,
        paired,
    };
    rmp_serde::to_vec_named(&status).ok()
}

/// Serializes the addresses a client can reach the server on (candidate interface
/// IPv4s + the bound port) as MessagePack for the settings panel. `None` if the
/// core is not initialized; an interface-less host yields an empty address list.
pub(super) fn listening_info_bytes() -> Option<Vec<u8>> {
    let core = core_handle()?;
    let port = core.config.port;
    let addresses = crate::discovery::usable_ipv4_ifaces(core.config.listener_ip())
        .into_iter()
        .map(|(ip, _mask)| ip.to_string())
        .collect();
    let info = crate::ffi::dtos::ListeningInfo { port, addresses };
    rmp_serde::to_vec_named(&info).ok()
}

/// Serializes the connect QR for the current addresses. `None` if the core is
/// not initialized.
pub(super) fn connect_qr_bytes() -> Option<Vec<u8>> {
    let core = core_handle()?;
    let candidates = crate::discovery::usable_ipv4_ifaces(core.config.listener_ip())
        .into_iter()
        .map(|(ip, _mask)| ip);
    let qr = crate::connect_link::connect_qr(
        candidates,
        core.config.port,
        core.server.id.as_deref(),
        &core.server.name,
    );
    rmp_serde::to_vec_named(&qr).ok()
}

/// Serializes where the update flow stands as MessagePack for the settings panel.
/// `None` if the core is not initialized; every other state is a real answer,
/// including "nothing has been checked yet".
pub(super) fn update_status_bytes() -> Option<Vec<u8>> {
    let core = core_handle()?;
    crate::updates::service::status_bytes(&core)
}
