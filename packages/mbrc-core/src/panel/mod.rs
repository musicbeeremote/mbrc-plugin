//! The handlers behind MusicBee's settings panel: the generic host query and
//! host command dispatch, the settings read and write, and the status payloads
//! each panel group renders.
//!
//! Everything here reads the initialized core through [`crate::state`] and
//! answers in MessagePack named maps, the shape the C# contractless resolver
//! reads by property name.

pub mod settings;

mod party;
mod power;
mod status;

use crate::timestamp::UnixSecs;
use std::sync::Arc;

use crate::ffi::types::{HostCommandType, HostQueryType, MbrcResult};
use crate::server::{self, RebuildScope};
use crate::state::{Core, core_handle};

/// Dispatches a host -> core query (request/response).
///
/// Returns the MessagePack result, or `None` when the core is not initialized
/// or the handler has no answer. The generic entry point for the C# host's
/// app-level reads; add a [`HostQueryType`] variant + arm here rather than a
/// new FFI export.
pub fn host_query(kind: HostQueryType, params: &[u8]) -> Option<Vec<u8>> {
    match kind {
        HostQueryType::CacheStatus => status::cache_status_bytes(),
        HostQueryType::RecentBlocked => status::recent_blocked_bytes(),
        HostQueryType::ListeningAddresses => status::listening_info_bytes(),
        HostQueryType::UpdateStatus => status::update_status_bytes(),
        // Answers without the core, so a panel opened before init still renders
        // a Diagnostics group instead of a blank one.
        HostQueryType::CaptureStatus => crate::diagnostics::capture::status_bytes(),
        HostQueryType::WebStatus => status::web_status_bytes(),
        HostQueryType::PartyModeStatus => party::party_mode_status_bytes(),
        HostQueryType::PowerStatus => power::power_status_bytes(),
        HostQueryType::RestartStatus => status::restart_status_bytes(),
        HostQueryType::SetupStatus => crate::setup::status_bytes(),
        HostQueryType::FirewallStatus => firewall_request(params)
            .and_then(crate::firewall::check)
            .and_then(|status| rmp_serde::to_vec_named(&status).ok()),
        HostQueryType::FixFirewall => firewall_request(params)
            .map(crate::firewall::fix)
            .and_then(|outcome| rmp_serde::to_vec_named(&outcome).ok()),
        HostQueryType::ConnectQr => status::connect_qr_bytes(),
    }
}

/// The port a firewall query names, when it is a valid one.
fn firewall_request(params: &[u8]) -> Option<crate::ffi::dtos::FirewallRequest> {
    let request: crate::ffi::dtos::FirewallRequest = rmp_serde::from_slice(params).ok()?;
    (1..=65535).contains(&request.port).then_some(request)
}

/// Dispatches a host -> core command (fire-and-forget). The generic entry point
/// for the C# host's app-level actions; add a [`HostCommandType`] variant + arm.
pub fn host_command(kind: HostCommandType, params: &[u8]) -> MbrcResult {
    match kind {
        HostCommandType::RebuildMetadata => rebuild(RebuildScope::Metadata),
        HostCommandType::RebuildCovers => rebuild(RebuildScope::Covers),
        HostCommandType::ClearBlockedLog => clear_blocked(),
        // Forced: the panel's button is an instruction, not a schedule, so it
        // ignores both the enabled preference and the interval.
        HostCommandType::CheckForUpdate => {
            with_core(|core| crate::updates::service::start_check(core, true))
        }
        HostCommandType::DownloadUpdate => with_core(crate::updates::service::start_download),
        HostCommandType::SkipUpdate => {
            with_core(|core| crate::updates::service::skip_available(&core))
        }
        HostCommandType::StartCapture => match capture_request(params) {
            Ok(request) => with_core(|core| crate::diagnostics::capture::start(&core, request)),
            Err(error) => {
                tracing::warn!(error = %error, "ignoring a malformed capture request");
                MbrcResult::InvalidArgument
            }
        },
        HostCommandType::StopCapture => match capture_request(params) {
            Ok(request) => with_core(|core| crate::diagnostics::capture::stop(core, &request)),
            Err(error) => {
                tracing::warn!(error = %error, "ignoring a malformed capture request");
                MbrcResult::InvalidArgument
            }
        },
        HostCommandType::GenerateWebPairingCode => match party::code_role(params) {
            Some(role) => with_core(|core| {
                core.pairing.new_code_for(role);
                MbrcResult::Ok
            }),
            None => MbrcResult::InvalidArgument,
        },
        HostCommandType::SetPartyMode => party::switch_party_mode(params),
        HostCommandType::SetPartyRole => party::assign_party_role(params),
        HostCommandType::ClearPartyRefusals => with_core(|core| {
            core.party_mode.clear_refusals();
            MbrcResult::Ok
        }),
        HostCommandType::CompleteSetup => crate::setup::complete(params),
        HostCommandType::SetPowerAllowed => power::set_power_allowed(params),
        HostCommandType::ClearArtistImages => {
            with_core(|core| crate::server::clear_artist_images(&core))
        }
        HostCommandType::CancelAutoShutdown => with_core(|core| {
            core.power.timer.cancel(std::time::Instant::now());
            MbrcResult::Ok
        }),
        HostCommandType::RevokeWebPairings => with_core(|core| {
            core.pairing.revoke_all();
            core.party_mode.unassign_paired();
            core.power.revoke_paired();
            MbrcResult::Ok
        }),
        HostCommandType::RevokeWebPairing => {
            match rmp_serde::from_slice::<crate::ffi::dtos::PairedBrowserRef>(params) {
                Ok(named) => with_core(|core| {
                    let id = crate::web::auth::PairingId::named(named.id);
                    if core.pairing.revoke(&id) {
                        let paired = crate::server::permissions::Principal::Paired(id);
                        core.party_mode.unassign_role(&paired);
                        core.power.revoke(&paired);
                        MbrcResult::Ok
                    } else {
                        MbrcResult::InvalidArgument
                    }
                }),
                Err(error) => {
                    tracing::warn!(error = %error, "ignoring a malformed unpair request");
                    MbrcResult::InvalidArgument
                }
            }
        }
        HostCommandType::RenameWebPairing => {
            match rmp_serde::from_slice::<crate::ffi::dtos::PairedBrowserName>(params) {
                Ok(named) => with_core(|core| {
                    let id = crate::web::auth::PairingId::named(named.id);
                    if core.pairing.rename(&id, &named.label) {
                        MbrcResult::Ok
                    } else {
                        MbrcResult::InvalidArgument
                    }
                }),
                Err(error) => {
                    tracing::warn!(error = %error, "ignoring a malformed rename request");
                    MbrcResult::InvalidArgument
                }
            }
        }
        HostCommandType::CancelCapture => {
            with_core(|core| crate::diagnostics::capture::cancel(&core))
        }
    }
}

/// Decodes a capture command's params. An empty payload is a valid request with
/// nothing in it (`CancelCapture` sends one), so it is not an error.
fn capture_request(params: &[u8]) -> Result<crate::ffi::dtos::CaptureRequest, String> {
    if params.is_empty() {
        return Ok(crate::ffi::dtos::CaptureRequest::default());
    }
    rmp_serde::from_slice(params).map_err(|e| e.to_string())
}

/// Runs `action` against the initialized core, or report `NotInitialized`. The
/// global lock is released before `action` runs: the update jobs it starts
/// touch the core from their own threads.
fn with_core(action: impl FnOnce(Arc<Core>) -> MbrcResult) -> MbrcResult {
    match core_handle() {
        Some(core) => action(core),
        None => MbrcResult::NotInitialized,
    }
}

/// A device whose identity is proven, as the settings windows list it.
struct ProvenDevice {
    principal: crate::server::permissions::Principal,
    kind: crate::ffi::dtos::DeviceKind,
    label: String,
    /// Unix seconds.
    last_seen: Option<UnixSecs>,
    address: String,
}

/// The V6 apps verified by their token and the paired browsers. A browser is
/// known by its pairing, so its V6 identity is left out.
fn proven_devices(core: &Core) -> Vec<ProvenDevice> {
    use crate::server::permissions::Principal;
    core.pairing
        .paired()
        .into_iter()
        .map(|client| ProvenDevice {
            principal: Principal::Paired(client.id),
            kind: crate::ffi::dtos::DeviceKind::Paired,
            label: client.label,
            last_seen: client.last_seen,
            address: client.address,
        })
        .collect()
}

/// Clears the in-memory blocked-connection log (the panel's "Clear" button).
fn clear_blocked() -> MbrcResult {
    with_core(|core| {
        core.blocked.clear();
        MbrcResult::Ok
    })
}

/// Kicks a background rebuild of the requested cache (the settings panel's per-
/// cache buttons). A metadata rebuild first invalidates the metadata cache so the
/// reconcile re-fetches the browse lists (an unchanged fingerprint would
/// otherwise skip the re-fetch); a cover rebuild is incremental (re-fetches
/// missing/changed art). Spawns the work on a plain thread - it does blocking FFI
/// and is single-flight guarded, so a rebuild while one runs is a harmless no-op.
fn rebuild(scope: RebuildScope) -> MbrcResult {
    with_core(|core| {
        if scope == RebuildScope::Metadata {
            core.metadata_cache.invalidate();
        }
        let rebuild_core = core.clone();
        if core
            .workers
            .spawn("rebuild", move || server::rebuild(&rebuild_core, scope))
        {
            MbrcResult::Ok
        } else {
            MbrcResult::RuntimeError
        }
    })
}

#[cfg(test)]
mod tests;
