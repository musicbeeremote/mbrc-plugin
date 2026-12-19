//! The panel's Party Mode group: the switch, role assignment, and its status.

use super::{proven_devices, with_core};
use crate::ffi::types::MbrcResult;
use crate::state::{Core, core_handle};
use crate::timestamp::UnixSecs;

/// The role a `GenerateWebPairingCode` asks for: Host for empty params.
pub(super) fn code_role(params: &[u8]) -> Option<crate::server::permissions::Role> {
    if params.is_empty() {
        return Some(crate::server::permissions::Role::Host);
    }
    let choice = rmp_serde::from_slice::<crate::ffi::dtos::PartyRoleChoice>(params).ok()?;
    crate::server::permissions::Role::parse(&choice.role)
}

/// `SetPartyMode`: switches Party Mode at once and saves it for the next start.
pub(super) fn switch_party_mode(params: &[u8]) -> MbrcResult {
    match rmp_serde::from_slice::<crate::ffi::dtos::PartyModeSwitch>(params) {
        Ok(switch) => match super::settings::set_party_mode(switch.enabled) {
            Ok(()) => MbrcResult::Ok,
            Err(error) => {
                tracing::warn!(error = %error, "party mode switched but not saved");
                MbrcResult::RuntimeError
            }
        },
        Err(error) => {
            tracing::warn!(error = %error, "ignoring a malformed party mode switch");
            MbrcResult::InvalidArgument
        }
    }
}

/// `SetPartyRole`: decodes the assignment and applies it.
pub(super) fn assign_party_role(params: &[u8]) -> MbrcResult {
    match rmp_serde::from_slice::<crate::ffi::dtos::PartyRoleAssignment>(params) {
        Ok(assignment) => with_core(|core| set_party_role(&core, &assignment)),
        Err(error) => {
            tracing::warn!(error = %error, "ignoring a malformed role assignment");
            MbrcResult::InvalidArgument
        }
    }
}

/// Gives the device a `SetPartyRole` names its role; Guest returns it to the default.
fn set_party_role(core: &Core, assignment: &crate::ffi::dtos::PartyRoleAssignment) -> MbrcResult {
    use crate::server::permissions::{Principal, Role};
    let (Some(principal), Some(role)) = (
        Principal::from_key(&assignment.key),
        Role::parse(&assignment.role),
    ) else {
        return MbrcResult::InvalidArgument;
    };
    if role == Role::Guest {
        core.party_mode.unassign_role(&principal);
    } else {
        core.party_mode.assign_role(&principal, role);
    }
    MbrcResult::Ok
}

pub(super) fn party_mode_status_bytes() -> Option<Vec<u8>> {
    let core = core_handle()?;
    rmp_serde::to_vec_named(&party_mode_status(&core)).ok()
}

/// Everything the panel's Party Mode group renders.
fn party_mode_status(core: &Core) -> crate::ffi::dtos::PartyModeStatus {
    use crate::ffi::dtos::{DeviceKind, PartyDevice, PartyModeStatus, PartyRefusal};
    use crate::server::permissions::Principal;

    let gate = &core.party_mode;
    let device = |principal: Principal,
                  kind: DeviceKind,
                  label: String,
                  seen: (Option<UnixSecs>, String)| PartyDevice {
        key: principal.key().unwrap_or_default(),
        kind,
        label,
        last_seen: UnixSecs::or_zero(seen.0),
        address: seen.1,
        role: gate.role_of(&principal),
        weaker_trust: matches!(principal, Principal::LegacyDevice(_)),
    };
    let short = |id: &str| id.chars().take(8).collect::<String>();

    let mut devices: Vec<PartyDevice> = proven_devices(core)
        .into_iter()
        .map(|d| device(d.principal, d.kind, d.label, (d.last_seen, d.address)))
        .collect();
    devices.extend(gate.legacy_devices().into_iter().map(|(id, seen)| {
        let label = format!("Android {}", short(&id));
        let from = seen.from.map(|a| a.to_string()).unwrap_or_default();
        device(
            Principal::LegacyDevice(id),
            DeviceKind::Android,
            label,
            (seen.at, from),
        )
    }));
    // Whoever is here now comes first, whatever kind of client it is.
    devices.sort_by_key(|d| std::cmp::Reverse(d.last_seen));

    let refusals = gate
        .recent_refusals()
        .into_iter()
        .map(|refusal| PartyRefusal {
            unix_ms: refusal.unix_ms.get(),
            client: refusal.client,
            op: refusal.op,
            capability: refusal
                .capability
                .map(|c| c.as_str().to_owned())
                .unwrap_or_default(),
            message: refusal.message,
        })
        .collect();

    PartyModeStatus {
        enabled: gate.is_enabled(),
        pairing_code: core.pairing.current_code().unwrap_or_default(),
        pairing_code_expires_in: core.pairing.code_expires_in(),
        pairing_code_role: core
            .pairing
            .current_code_role()
            .map(|role| role.as_str().to_owned())
            .unwrap_or_default(),
        pairing_code_voided: core.pairing.code_voided(),
        devices,
        refusals,
    }
}
