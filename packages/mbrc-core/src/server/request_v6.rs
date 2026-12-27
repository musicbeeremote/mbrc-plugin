//! The V6 request path every transport shares.
//!
//! A request reaches [`answer`] as an op and its `data`, once its transport has
//! done what only it can. A TCP socket and a WebSocket parse the envelope in
//! [`V6Session`](super::session_v6::V6Session), which also answers `handshake`,
//! `ping` and `pair` and closes a connection whose pairing was revoked. HTTP-RPC
//! admits the caller by token at the router, refuses the session ops, and reads
//! the body.

use std::cell::OnceCell;

use serde_json::Value;

use mbrc_wire::v6::ErrorCode;

use super::commands_v6::{self, Ctx, OpResult, V6Error};
use super::permissions::{self, PartyMode, Principal};
use crate::power::{self, Power};
use crate::state::Core;

/// What stopping playback needs under Party Mode, for the auto-shutdown `stop`.
const PLAYBACK: permissions::Action =
    permissions::Action::Change(permissions::Capability::Playback);

/// Who sent a request, as far as the shared steps need to know.
pub(crate) struct Caller<'a> {
    /// Who Party Mode judges, resolved only when a step needs it.
    ///
    /// Resolving a browser's token records when it was last used, which writes
    /// the pairing file, so a request that no step judges never resolves it.
    pub(crate) principal: &'a dyn Fn() -> Principal,
    /// How a Party Mode refusal names this caller in the log and the panel.
    pub(crate) label: &'a str,
    /// Whether an unpaired caller is answered `pairing_required`.
    pub(crate) pairing_required: bool,
}

/// The server state an op reads and changes; the caches and timer are absent in unit tests.
pub(crate) struct Host<'a> {
    /// What the command catalog is handed.
    pub(crate) ctx: Ctx<'a>,
    pub(crate) party_mode: &'a PartyMode,
    pub(crate) power: Option<&'a Power>,
}

impl<'a> Host<'a> {
    /// Everything the running server has.
    pub(crate) fn of(core: &'a Core) -> Self {
        Self {
            ctx: Ctx::of(core),
            party_mode: core.party_mode.as_ref(),
            power: Some(core.power.as_ref()),
        }
    }
}

/// Answers one V6 request, on whichever transport it arrived.
///
/// Blocks for as long as MusicBee takes, so a transport calls it off the async
/// runtime's workers.
pub(crate) fn answer(op: &str, data: &Value, caller: &Caller, host: &Host) -> OpResult {
    let resolved = OnceCell::new();
    let principal = || resolved.get_or_init(caller.principal);

    if caller.pairing_required && !matches!(principal(), Principal::Paired(_)) {
        return Err(V6Error::new(
            ErrorCode::PairingRequired,
            "pair this client first, with the code MusicBee shows",
        ));
    }
    let gate = host.party_mode;
    if let Some(power) = host.power.filter(|_| power::OPS.contains(&op)) {
        let may_stop = || {
            gate.check(principal(), op, Some(PLAYBACK), caller.label)
                .map_err(|refusal| refusal.message)
        };
        if let Some(answer) = power.handle(principal(), op, data, &may_stop) {
            return answer;
        }
    }
    let request = if gate.is_enabled() {
        let request = commands_v6::Request::parse(op, data)?;
        gate.check(principal(), op, request.action(), caller.label)
            .map_err(|refusal| V6Error::new(ErrorCode::Forbidden, refusal.message))?;
        Some(request)
    } else {
        None
    };
    match request {
        Some(request) => request.dispatch(&host.ctx),
        None => commands_v6::dispatch(op, data, &host.ctx),
    }
    .unwrap_or_else(|| {
        Err(V6Error::new(
            ErrorCode::UnknownOp,
            format!("unknown op: {op}"),
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::NullProviders;
    use serde_json::json;

    /// A gate nobody switches on, for tests about anything but Party Mode.
    fn off() -> &'static PartyMode {
        static OFF: std::sync::LazyLock<PartyMode> = std::sync::LazyLock::new(PartyMode::default);
        &OFF
    }

    fn bare() -> Host<'static> {
        Host {
            ctx: Ctx::new(&NullProviders),
            party_mode: off(),
            power: None,
        }
    }

    fn anonymous(pairing_required: bool, label: &str) -> Caller<'_> {
        Caller {
            principal: &|| Principal::Anonymous,
            label,
            pairing_required,
        }
    }

    #[test]
    fn an_unpaired_caller_is_held_before_any_op_runs() {
        let refused = answer("no_such_op", &json!({}), &anonymous(true, "t"), &bare());
        assert_eq!(refused.unwrap_err().code, ErrorCode::PairingRequired);
    }

    #[test]
    fn an_op_nobody_handles_is_unknown_op_in_the_socket_s_words() {
        let refused = answer("no_such_op", &json!({}), &anonymous(false, "t"), &bare());
        assert_eq!(refused.unwrap_err().message, "unknown op: no_such_op");
    }

    /// The path guard runs before the op is even looked up.
    #[test]
    fn a_path_on_an_unknown_server_is_refused_whatever_the_op() {
        let data = json!({ "src": r"\\evil\share\a.mp3" });
        let refused = answer("no_such_op", &data, &anonymous(false, "t"), &bare());
        assert_eq!(refused.unwrap_err().field.as_deref(), Some("src"));
    }

    #[test]
    fn guest_queue_executes_one_track_and_refuses_a_batch_before_the_host_call() {
        let gate = PartyMode::default();
        gate.set_enabled(true);
        let providers = crate::providers::MockProviders {
            track_paths: vec!["a".into(), "b".into()],
            ..Default::default()
        };
        let host = Host {
            ctx: Ctx::new(&providers),
            party_mode: &gate,
            power: None,
        };
        let queue = |srcs: Value| {
            answer(
                "now_playing_queue",
                &json!({"srcs":srcs, "mode":"last"}),
                &anonymous(false, "guest"),
                &host,
            )
        };
        let replacement = answer(
            "now_playing_queue",
            &json!({"srcs":["a"],"mode":"now","play":"a"}),
            &anonymous(false, "guest"),
            &host,
        );
        assert_eq!(replacement.unwrap_err().code, ErrorCode::Forbidden);
        queue(json!(["a"])).unwrap();
        assert_eq!(
            queue(json!(["a", "b"])).unwrap_err().code,
            ErrorCode::Forbidden
        );
        assert_eq!(
            providers
                .recorded()
                .into_iter()
                .filter(|call| call.starts_with("queue("))
                .collect::<Vec<_>>(),
            ["queue(Last,[a],)"]
        );
    }

    #[test]
    fn renamed_sources_fail_before_party_mode_records_a_refusal() {
        let gate = PartyMode::default();
        gate.set_enabled(true);
        let host = Host {
            party_mode: &gate,
            ..bare()
        };
        let data = json!({"paths":["a"], "mode":"last"});
        let error = answer("now_playing_queue", &data, &anonymous(false, "t"), &host).unwrap_err();
        assert_eq!(error.code, ErrorCode::MissingField);
        assert_eq!(error.field.as_deref(), Some("srcs"));
        assert!(gate.recent_refusals().is_empty());
    }

    #[test]
    fn under_party_mode_a_queue_without_a_mode_never_reaches_its_handler() {
        let gate = PartyMode::default();
        gate.set_enabled(true);
        let host = Host {
            party_mode: &gate,
            ..bare()
        };
        let refused = answer("media_queue", &json!({}), &anonymous(false, "t"), &host).unwrap_err();
        assert_eq!(refused.code, ErrorCode::MissingField);
        assert_eq!(refused.field.as_deref(), Some("mode"));
        assert!(gate.recent_refusals().is_empty());
    }

    /// Resolving a browser's token writes the pairing file, so a request no gate
    /// judges must not resolve it.
    #[test]
    fn the_caller_is_resolved_only_when_a_step_judges_it() {
        let gate = PartyMode::default();
        let resolved = std::cell::Cell::new(0);
        let principal = || {
            resolved.set(resolved.get() + 1);
            Principal::Anonymous
        };
        let caller = Caller {
            principal: &principal,
            label: "t",
            pairing_required: false,
        };
        let host = Host {
            party_mode: &gate,
            ..bare()
        };

        let _ = answer("player_status", &json!({}), &caller, &host);
        assert_eq!(resolved.get(), 0, "party mode is off");

        gate.set_enabled(true);
        let _ = answer("player_status", &json!({}), &caller, &host);
        assert_eq!(resolved.get(), 1);
    }
}
