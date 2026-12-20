//! Safe wrapper around the raw C function pointers in `MbrcCallbacks`.
//!
//! Null-checks the callbacks and does MessagePack serialization/deserialization
//! for the `query_data` / `execute_command` fat callbacks. All methods are safe
//! to call from any thread.
//!
//! The typed, per-`QueryType`/`CommandType` wrappers live in the `Providers`
//! layer (`crate::providers`) so this stays a thin, generic boundary.

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::ffi::types::{CommandOutcome, CommandType, HostEventType, MbrcCallbacks, QueryType};
use crate::providers::{HostError, HostResult};

/// A call the host carried out; the status contract with `NativeBridge.cs`.
const HOST_OK: i32 = CommandOutcome::Applied as i32;

const HOST_REFUSED: i32 = CommandOutcome::Refused as i32;
const STALE_PLAYLIST: i32 = CommandOutcome::StalePlaylist as i32;
const QUEUE_UNCERTAIN: i32 = CommandOutcome::QueueUncertain as i32;

pub struct SafeCallbacks {
    raw: MbrcCallbacks,
}

// SAFETY: the raw callbacks are function pointers, which are just addresses, so
// the wrapper carries nothing that is unsafe to move between threads.
unsafe impl Send for SafeCallbacks {}
// SAFETY: as above, and there is no interior mutability to share.
unsafe impl Sync for SafeCallbacks {}

impl SafeCallbacks {
    pub fn new(raw: MbrcCallbacks) -> Self {
        Self { raw }
    }

    // ── Fat callbacks (MessagePack) ──────────────────────────────────

    /// Runs a query via `query_data`: serialize `params` to a named-map
    /// MessagePack payload, hand it to C#, copy and deserialize the reply.
    ///
    /// # Errors
    /// The callback table is missing an entry, the parameters fail to serialize,
    /// the host returned a non-zero status, or it reported success with no payload.
    pub fn query<P: Serialize, R: DeserializeOwned>(
        &self,
        query_type: QueryType,
        params: &P,
    ) -> HostResult<R> {
        let query_fn = self
            .raw
            .query_data
            .ok_or_else(|| HostError::Unreachable("query_data callback is null".into()))?;
        let free_fn = self
            .raw
            .free_buffer
            .ok_or_else(|| HostError::Unreachable("free_buffer callback is null".into()))?;

        // Named map: `to_vec` would write a fixarray the C# side cannot read.
        let params_buf = rmp_serde::to_vec_named(params)
            .map_err(|e| format!("failed to serialize query params: {e}"))?;

        let mut result_buf: *mut u8 = std::ptr::null_mut();
        let mut result_len: u32 = 0;

        // Off unless `mbrc_core::ffi::timing=trace` is in the filter.
        let start = std::time::Instant::now();
        let status = query_fn(
            query_type as i32,
            params_buf.as_ptr(),
            params_buf.len() as u32,
            &mut result_buf,
            &mut result_len,
        );
        tracing::trace!(
            target: "mbrc_core::ffi::timing",
            query = ?query_type,
            ms = start.elapsed().as_secs_f64() * 1000.0,
            bytes = result_len,
            "query_data",
        );

        if status != HOST_OK {
            if !result_buf.is_null() {
                free_fn(result_buf);
            }
            return Err(HostError::Failed(format!(
                "query_data {query_type:?}: C# provider returned error status {status}"
            )));
        }
        if result_buf.is_null() {
            return Err("query_data: success status but null result buffer".into());
        }
        if result_len == 0 {
            // Freed anyway: `AllocHGlobal(0)` is still non-null on Windows.
            free_fn(result_buf);
            return Err("query_data: success status but empty result buffer".into());
        }

        // SAFETY: the pointer is null-checked above and the contract says it covers that
        // many readable bytes.
        let result_slice = unsafe { std::slice::from_raw_parts(result_buf, result_len as usize) };
        let decoded = rmp_serde::from_slice(result_slice)
            .map_err(|e| HostError::Failed(format!("failed to deserialize query result: {e}")));
        free_fn(result_buf);
        decoded
    }

    /// A query that takes no parameters (sends an empty msgpack payload).
    ///
    /// # Errors
    /// As [`SafeCallbacks::query`], minus the parameter serialization.
    pub fn query_no_params<R: DeserializeOwned>(&self, query_type: QueryType) -> HostResult<R> {
        self.query(query_type, &())
    }

    pub fn execute_command<P: Serialize>(
        &self,
        command_type: CommandType,
        params: &P,
    ) -> HostResult<()> {
        let exec_fn = self
            .raw
            .execute_command
            .ok_or_else(|| HostError::Unreachable("execute_command callback is null".into()))?;

        let params_buf = rmp_serde::to_vec_named(params)
            .map_err(|e| format!("failed to serialize command params: {e}"))?;

        // Perf tracing: see the note in `query`. Same gated `timing` target.
        let start = std::time::Instant::now();
        let status = exec_fn(
            command_type as i32,
            params_buf.as_ptr(),
            params_buf.len() as u32,
        );
        tracing::trace!(
            target: "mbrc_core::ffi::timing",
            command = ?command_type,
            ms = start.elapsed().as_secs_f64() * 1000.0,
            "execute_command",
        );

        match status {
            HOST_OK => Ok(()),
            STALE_PLAYLIST => Err(HostError::StalePlaylist),
            QUEUE_UNCERTAIN => Err(HostError::QueueUncertain),
            HOST_REFUSED => Err(HostError::Refused(format!(
                "execute_command {command_type:?}: MusicBee declined"
            ))),
            _ => Err(HostError::Failed(format!(
                "execute_command {command_type:?}: C# provider returned error status {status}"
            ))),
        }
    }

    /// Pushes a core -> host event via `on_event` (one-way). No-op when the host
    /// registered no `on_event` callback. Safe to call from any thread; the C#
    /// side marshals to its UI thread. `payload` is an optional MessagePack
    /// buffer (empty = "the host should re-query").
    pub fn emit_event(&self, event_type: HostEventType, payload: &[u8]) {
        if let Some(on_event) = self.raw.on_event {
            on_event(event_type as i32, payload.as_ptr(), payload.len() as u32);
        }
    }
}

#[cfg(test)]
mod ffi_boundary_smoke {
    //! Guards the C#<->Rust MessagePack contract a pure serde round-trip CANNOT:
    //! query params must serialize as a NAMED MAP (`to_vec_named`), not a positional
    //! array (`to_vec`) - C#'s `ContractlessStandardResolver` reads structs as
    //! name-keyed maps and throws "Unexpected msgpack code 147 (fixarray)" on an
    //! array. A fake C# `query_data` here rejects anything that is not a map, so a
    //! `to_vec` regression fails this test instead of only failing live.

    use super::*;
    use crate::ffi::types::{MbrcCallbacks, QueryType};
    use serde::{Deserialize, Serialize};

    #[derive(Serialize)]
    struct Params {
        offset: i32,
        limit: i32,
    }

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct Reply {
        ok: bool,
        n: i32,
    }

    /// True when the msgpack payload's first byte is a map marker (fixmap / map16 /
    /// map32) - i.e. it was serialized with `to_vec_named`, as C# requires.
    fn is_msgpack_map(bytes: &[u8]) -> bool {
        matches!(bytes.first(), Some(b) if (0x80..=0x8f).contains(b) || *b == 0xde || *b == 0xdf)
    }

    /// Fake C# `query_data`: reject non-map params (status 1, as C# would throw),
    /// else return a canned `Reply`. The result buffer intentionally leaks - a thin
    /// `*mut u8` carries no length to reclaim (mirroring C#'s opaque allocator); it
    /// is a few bytes in a test.
    extern "C" fn fake_query(
        _qt: i32,
        params: *const u8,
        params_len: u32,
        out_buf: *mut *mut u8,
        out_len: *mut u32,
    ) -> i32 {
        // SAFETY: the caller is the test below, which passes the pointer and
        // length of a live msgpack buffer that outlives this call.
        let slice = unsafe { std::slice::from_raw_parts(params, params_len as usize) };
        if !is_msgpack_map(slice) {
            return 1;
        }
        let mut reply = rmp_serde::to_vec_named(&Reply { ok: true, n: 7 }).unwrap();
        reply.shrink_to_fit();
        let len = reply.len() as u32;
        let ptr = reply.as_mut_ptr();
        std::mem::forget(reply);
        // SAFETY: both out-params are non-null locals owned by the caller below,
        // and the buffer they receive is leaked, so it outlives the write.
        unsafe {
            *out_buf = ptr;
            *out_len = len;
        }
        0
    }

    extern "C" fn fake_free(_ptr: *mut u8) {
        // No-op: see fake_query (the tiny test buffer leaks by design).
    }

    fn callbacks() -> SafeCallbacks {
        SafeCallbacks::new(MbrcCallbacks {
            query_data: Some(fake_query),
            execute_command: None,
            free_buffer: Some(fake_free),
            on_event: None,
        })
    }

    #[test]
    fn query_params_cross_the_boundary_as_a_map() {
        // If `query` ever used `to_vec`, the standin C# rejects the array and this
        // is Err - catching the exact regression that is invisible to serde tests.
        let reply: Reply = callbacks()
            .query(
                QueryType::PlayerState,
                &Params {
                    offset: 0,
                    limit: 10,
                },
            )
            .expect("map params accepted + reply round-tripped");
        assert_eq!(reply, Reply { ok: true, n: 7 });
    }

    #[test]
    fn to_vec_would_regress_to_an_array() {
        // Document the landmine: to_vec_named is a map; to_vec is an array (the C#
        // break). `query` must only ever emit the former.
        let named = rmp_serde::to_vec_named(&Params {
            offset: 0,
            limit: 10,
        })
        .unwrap();
        let positional = rmp_serde::to_vec(&Params {
            offset: 0,
            limit: 10,
        })
        .unwrap();
        assert!(is_msgpack_map(&named), "to_vec_named must be a map");
        assert!(!is_msgpack_map(&positional), "to_vec is an array");
    }
}
