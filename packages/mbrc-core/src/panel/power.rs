//! The panel's auto-shutdown group: who may power off, and the running timer.

use super::{proven_devices, with_core};
use crate::ffi::types::MbrcResult;
use crate::state::{Core, core_handle};

pub(super) fn power_status_bytes() -> Option<Vec<u8>> {
    let core = core_handle()?;
    rmp_serde::to_vec_named(&power_status(&core)).ok()
}

fn power_status(core: &Core) -> crate::ffi::dtos::PowerPanelStatus {
    let mut devices: Vec<crate::ffi::dtos::PowerDevice> = proven_devices(core)
        .into_iter()
        .map(|d| crate::ffi::dtos::PowerDevice {
            key: d.principal.key().unwrap_or_default(),
            allowed: core.power.grants.allows(&d.principal),
            kind: d.kind.to_owned(),
            label: d.label,
            last_seen: d.last_seen,
            address: d.address,
        })
        .collect();
    devices.sort_by_key(|d| std::cmp::Reverse(d.last_seen));
    let status = core.power.timer.status(std::time::Instant::now());
    crate::ffi::dtos::PowerPanelStatus {
        devices,
        timer_active: status.action.is_some(),
        action: status
            .action
            .map(|a| a.as_str().to_owned())
            .unwrap_or_default(),
        remaining_ms: i64::try_from(status.remaining.as_millis()).unwrap_or(i64::MAX),
        final_countdown: status.final_countdown,
    }
}

/// Ticks or unticks a device; untick also cancels a timer it set.
pub(super) fn set_power_allowed(params: &[u8]) -> MbrcResult {
    use crate::server::permissions::Principal;
    let Ok(permission) = rmp_serde::from_slice::<crate::ffi::dtos::PowerPermission>(params) else {
        tracing::warn!("ignoring a malformed power permission");
        return MbrcResult::InvalidArgument;
    };
    let Some(principal) = Principal::from_key(&permission.key) else {
        return MbrcResult::InvalidArgument;
    };
    with_core(|core| {
        if !permission.allowed {
            core.power.revoke(&principal);
            MbrcResult::Ok
        } else if core
            .power
            .grants
            .grant(&principal, crate::cover::store::now_unix_secs())
        {
            MbrcResult::Ok
        } else {
            MbrcResult::InvalidArgument
        }
    })
}
