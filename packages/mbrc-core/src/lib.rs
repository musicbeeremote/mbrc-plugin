//! `mbrc-core` - the Rust core for the MusicBee Remote plugin.
//!
//! Owns all networking, the V4 wire protocol, and server state; reaches back
//! into the C# plugin (for MusicBee data) through the frozen C ABI in
//! [`ffi::types`]. This file holds the `#[no_mangle]` exports C# calls.

pub mod config;
pub mod connect_link;
pub mod cover;
pub mod credits;
pub mod diagnostics;
pub mod discovery;
pub mod ffi;
pub mod firewall;
pub mod legacy;
pub mod library_changes;
pub mod logging;
pub mod mdns;
pub mod media;
pub mod metadata_cache;
pub mod multi_value;
pub mod notification_queue;
pub mod nowplaying;
pub mod panel;
pub mod power;
pub mod protocol;
pub mod providers;
pub mod queue;
pub mod server;
pub mod server_identity;
pub mod session;
pub mod setup;
pub mod state;
pub mod store;
pub mod tag_fields;
pub mod timestamp;
pub mod updates;
pub mod web;
pub mod wire;
pub mod workers;

#[cfg(test)]
pub(crate) mod test_dir;
#[cfg(test)]
mod test_dir_tests;

use std::ffi::{CStr, CString, c_char, c_int};
use std::sync::Arc;

use crate::ffi::callbacks::SafeCallbacks;
use crate::ffi::types::{
    HostCommandType, HostQueryType, MBRC_ABI_VERSION, MbrcCallbacks, MbrcResult, NotificationType,
    UpdateLaunch,
};
use crate::providers::FfiProviders;
use crate::providers::prelude::*;

/// Reads a C string pointer into an owned `String`; null becomes empty.
///
/// # Safety
/// `ptr` must be null or point to a valid NUL-terminated C string.
unsafe fn cstr(ptr: *const c_char) -> String {
    if ptr.is_null() {
        String::new()
    } else {
        // SAFETY: the null case returned above, and the caller's contract covers the rest.
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    }
}

/// Runs an FFI export body, catching any Rust panic and turning it into an error
/// code instead of unwinding across the C ABI (undefined behavior) or aborting
/// the MusicBee host process. Effective when the build unwinds; a no-op under
/// `panic = "abort"`, but the guard is written once so it works either way.
fn ffi_guard(export: &'static str, body: impl FnOnce() -> c_int) -> c_int {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(code) => code,
        Err(_) => {
            tracing::error!(export, "panic caught at the FFI boundary");
            MbrcResult::RuntimeError as c_int
        }
    }
}

/// Initializes the core with the C# callback table and a storage directory.
/// Call exactly once. The callback struct is copied; the caller may free it.
///
/// `abi_version` is the contract version C# was compiled against; it must equal
/// [`MBRC_ABI_VERSION`] or init is rejected (guards against a stale
/// `mbrc_core.dll` beside a newer shim). C# should run degraded on rejection.
///
/// # Safety
/// `storage_path` must be a valid, NUL-terminated C string (or null).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbrc_initialize(
    abi_version: c_int,
    callbacks: MbrcCallbacks,
    storage_path: *const c_char,
) -> c_int {
    ffi_guard("mbrc_initialize", move || {
        if abi_version != MBRC_ABI_VERSION {
            tracing::error!(
                got = abi_version,
                expected = MBRC_ABI_VERSION,
                "FFI ABI version mismatch; refusing to initialize"
            );
            return MbrcResult::AbiVersionMismatch as c_int;
        }
        if storage_path.is_null() {
            return MbrcResult::NullPointer as c_int;
        }
        // SAFETY: null-checked above, and the caller's contract says it is a valid
        // NUL-terminated C string.
        let storage_path = unsafe { cstr(storage_path) };
        logging::init(&storage_path);

        setup::note_existing_install(&storage_path);
        // Rust owns settings: if only the legacy C# settings.xml exists, migrate
        // it to core_settings.json before loading (one-time, best-effort).
        config::migrate_legacy_settings(&storage_path);
        let config = config::Config::load(&storage_path);
        // After the migration and the load, so `settings.xml` is only removed
        // once its contents are safely in `core_settings.json`.
        legacy::sweep(&storage_path, updates::elevate::plugins_dir().as_deref());
        let providers: Arc<dyn Providers> =
            Arc::new(FfiProviders::new(SafeCallbacks::new(callbacks)));
        let result = state::initialize(providers, config);
        if result == MbrcResult::Ok {
            // The log is appended rather than truncated, so a capture MusicBee
            // restarted through still has the window it recorded.
            if let Some(core) = state::core_handle() {
                diagnostics::capture::resume_after_restart(&core);
            }
        }
        result as c_int
    })
}

/// Stops networking and releases the core; a later `mbrc_initialize` may re-init.
#[unsafe(no_mangle)]
pub extern "C" fn mbrc_shutdown() -> c_int {
    ffi_guard("mbrc_shutdown", || state::shutdown() as c_int)
}

/// Starts the TCP command server + UDP discovery responder.
#[unsafe(no_mangle)]
pub extern "C" fn mbrc_start_networking() -> c_int {
    ffi_guard("mbrc_start_networking", || {
        state::start_networking() as c_int
    })
}

/// Gracefully stop networking (leaves the core initialized).
#[unsafe(no_mangle)]
pub extern "C" fn mbrc_stop_networking() -> c_int {
    ffi_guard("mbrc_stop_networking", || state::stop_networking() as c_int)
}

/// Tells the long-running background work to wind down. Stops nothing by itself.
///
/// Notice, not an order: a first cover build is minutes of blocking work and
/// teardown waits for it, so a host that knows it is about to tear down can
/// hand those milliseconds over as a head start and find the wait in
/// `mbrc_stop_networking` already over. Cleared by the next
/// `mbrc_start_networking`, so a port change is unaffected. Idempotent.
#[unsafe(no_mangle)]
pub extern "C" fn mbrc_begin_stopping() -> c_int {
    ffi_guard("mbrc_begin_stopping", || state::begin_stopping() as c_int)
}

/// Reads the core's current settings as a MessagePack buffer for the settings
/// panel.
///
/// Writes the byte length to `out_len` and returns a Rust-owned pointer that C#
/// must release via [`mbrc_free_bytes`]. Returns null (and leaves `out_len` at
/// 0) if the core is not initialized or on error.
///
/// # Safety
/// `out_len` must be null or point to a writable `u32`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbrc_read_settings(out_len: *mut u32) -> *mut u8 {
    if !out_len.is_null() {
        // SAFETY: `out_len` is null-checked above and the contract says it points to a
        // writable `u32`.
        unsafe { *out_len = 0 };
    }
    let bytes = match std::panic::catch_unwind(panel::settings::read_settings_bytes) {
        Ok(Some(bytes)) => bytes,
        _ => return std::ptr::null_mut(),
    };
    // Hand ownership to C# as a boxed slice (cap == len), reclaimed by
    // mbrc_free_bytes. into_boxed_slice makes the from_raw_parts in free exact.
    let mut boxed = bytes.into_boxed_slice();
    let ptr = boxed.as_mut_ptr();
    let len = boxed.len() as u32;
    std::mem::forget(boxed);
    if !out_len.is_null() {
        // SAFETY: `out_len` is null-checked above and the contract says it points to a
        // writable `u32`.
        unsafe { *out_len = len };
    }
    ptr
}

/// Validates and persists new settings from a MessagePack buffer (Rust owns
/// `core_settings.json`, written as JSON).
///
/// Does NOT reload the running core; the host re-inits when the change needs
/// it. On invalid input the write is refused and an error status returned.
///
/// # Safety
/// `buf` must be null or point to `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbrc_write_settings(buf: *const u8, len: u32) -> c_int {
    ffi_guard("mbrc_write_settings", || {
        if buf.is_null() {
            return MbrcResult::NullPointer as c_int;
        }
        // SAFETY: the pointer is null-checked above and the contract says it covers that
        // many readable bytes.
        let bytes = unsafe { std::slice::from_raw_parts(buf, len as usize) };
        match panel::settings::write_settings_bytes(bytes) {
            Ok(()) => MbrcResult::Ok as c_int,
            Err(e) => {
                tracing::error!(error = %e, "mbrc_write_settings failed");
                MbrcResult::InvalidArgument as c_int
            }
        }
    })
}

/// Generic host -> core query (request/response).
///
/// Dispatches on the [`HostQueryType`] discriminant and returns a Rust-owned
/// MessagePack buffer (released via [`mbrc_free_bytes`]) with its byte length
/// in `out_len`. Returns null (and leaves `out_len` at 0) on an unknown query,
/// a not-initialized core, or a handler with no answer. Params are an optional
/// MessagePack buffer.
///
/// # Safety
/// `params_buf` must be null or point to `params_len` readable bytes; `out_len`
/// must be null or point to a writable `u32`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbrc_query(
    query_type: c_int,
    params_buf: *const u8,
    params_len: u32,
    out_len: *mut u32,
) -> *mut u8 {
    if !out_len.is_null() {
        // SAFETY: `out_len` is null-checked above and the contract says it points to a
        // writable `u32`.
        unsafe { *out_len = 0 };
    }
    let Some(kind) = HostQueryType::from_i32(query_type) else {
        return std::ptr::null_mut();
    };
    let params: &[u8] = if params_buf.is_null() {
        &[]
    } else {
        // SAFETY: the pointer is null-checked above and the contract says it covers that
        // many readable bytes.
        unsafe { std::slice::from_raw_parts(params_buf, params_len as usize) }
    };
    let call = std::panic::AssertUnwindSafe(|| panel::host_query(kind, params));
    let bytes = match std::panic::catch_unwind(call) {
        Ok(Some(bytes)) => bytes,
        _ => return std::ptr::null_mut(),
    };
    // Hand ownership to C# as a boxed slice (cap == len), reclaimed by
    // mbrc_free_bytes.
    let mut boxed = bytes.into_boxed_slice();
    let ptr = boxed.as_mut_ptr();
    let len = boxed.len() as u32;
    std::mem::forget(boxed);
    if !out_len.is_null() {
        // SAFETY: `out_len` is null-checked above and the contract says it points to a
        // writable `u32`.
        unsafe { *out_len = len };
    }
    ptr
}

/// Generic host -> core command (fire-and-forget). Dispatches on the
/// [`HostCommandType`] discriminant and returns a status code (`0` = success).
/// Params are an optional MessagePack buffer.
///
/// # Safety
/// `params_buf` must be null or point to `params_len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbrc_command(
    command_type: c_int,
    params_buf: *const u8,
    params_len: u32,
) -> c_int {
    ffi_guard("mbrc_command", || {
        let Some(kind) = HostCommandType::from_i32(command_type) else {
            return MbrcResult::InvalidArgument as c_int;
        };
        let params: &[u8] = if params_buf.is_null() {
            &[]
        } else {
            // SAFETY: the pointer is null-checked above and the contract says it covers that
            // many readable bytes.
            unsafe { std::slice::from_raw_parts(params_buf, params_len as usize) }
        };
        panel::host_command(kind, params) as c_int
    })
}

/// Frees a byte buffer returned by [`mbrc_read_settings`]. `len` must be the
/// length that call reported. A null pointer is ignored; never free twice.
///
/// # Safety
/// `ptr`/`len` must come from `mbrc_read_settings` and be freed exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbrc_free_bytes(ptr: *mut u8, len: u32) {
    if ptr.is_null() {
        return;
    }
    // SAFETY: the contract says the pointer and length are a pair this core
    // handed out, which it only ever does from a boxed slice of that length.
    unsafe {
        drop(Vec::from_raw_parts(ptr, len as usize, len as usize));
    }
}

/// Forwards a MusicBee notification.
///
/// Library notifications carry a MessagePack `NotificationParams` payload
/// (`params_buf`/`params_len`) naming the file that changed. Empty payload =
/// null/0.
///
/// # Safety
/// `params_buf` must be null or point to `params_len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbrc_handle_notification(
    notification_type: c_int,
    params_buf: *const u8,
    params_len: u32,
) -> c_int {
    ffi_guard("mbrc_handle_notification", || {
        let Some(notification) = NotificationType::from_i32(notification_type) else {
            return MbrcResult::InvalidArgument as c_int;
        };
        let path = if params_buf.is_null() || params_len == 0 {
            None
        } else {
            // SAFETY: non-null, and the caller's contract says it points to
            // `params_len` readable bytes.
            let bytes = unsafe { std::slice::from_raw_parts(params_buf, params_len as usize) };
            rmp_serde::from_slice::<ffi::dtos::NotificationParams>(bytes)
                .ok()
                .map(|p| p.path)
                .filter(|p| !p.is_empty())
        };
        state::handle_notification(notification, path) as c_int
    })
}

/// Emits a log line from C# through the core's logger. `level`: 0=trace..4=error.
///
/// # Safety
/// `target` and `message` must be null or valid NUL-terminated C strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbrc_log(
    level: c_int,
    target: *const c_char,
    message: *const c_char,
) -> c_int {
    ffi_guard("mbrc_log", || {
        // SAFETY: null-checked above, and the caller's contract says it is a valid
        // NUL-terminated C string.
        let target = unsafe { cstr(target) };
        // SAFETY: null-checked above, and the caller's contract says it is a valid
        // NUL-terminated C string.
        let message = unsafe { cstr(message) };
        logging::log(level, &target, &message);
        MbrcResult::Ok as c_int
    })
}

/// Sets the log-filter directive (e.g. `"mbrc_core=debug,info"`).
///
/// # Safety
/// `directive` must be null or a valid NUL-terminated C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbrc_set_log_level(directive: *const c_char) -> c_int {
    ffi_guard("mbrc_set_log_level", || {
        // SAFETY: null-checked above, and the caller's contract says it is a valid
        // NUL-terminated C string.
        let directive = unsafe { cstr(directive) };
        match logging::set_level(&directive) {
            Ok(()) => MbrcResult::Ok as c_int,
            Err(_) => MbrcResult::InvalidArgument as c_int,
        }
    })
}

/// Applies the staged update: verify the staged helper, elevate if the plugins
/// directory needs it, and start the helper.
///
/// Takes nothing on purpose: every path is derived here, so a caller cannot
/// name the directory to overwrite. `Launched` means the helper is up and
/// waiting for MusicBee to exit, so the caller shuts it down next. `Cancelled`
/// leaves the staged update in place for a retry, and `NotAnUpgrade` means the
/// bundle verified but is not newer - a refusal rather than a failure.
#[unsafe(no_mangle)]
pub extern "C" fn mbrc_apply_staged_update() -> c_int {
    ffi_guard(
        "mbrc_apply_staged_update",
        || match state::apply_staged_update() {
            Some(outcome) => outcome as c_int,
            None => {
                tracing::error!("cannot apply an update before the core is initialized");
                UpdateLaunch::Failed as c_int
            }
        },
    )
}

/// Frees a string previously returned to C# by the core. Null-safe. This is the
/// only Rust-owned allocation the C# side frees through us.
///
/// # Safety
/// `ptr` must be null or a pointer previously returned by this core (from
/// `CString::into_raw`); it must not be freed twice.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbrc_free_string(ptr: *mut c_char) {
    // Void return, so guard inline rather than via `ffi_guard`.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if ptr.is_null() {
            return;
        }
        unsafe {
            // SAFETY: the contract says `ptr` came from this core, which only ever
            // hands out pointers from `CString::into_raw`.
            let _ = CString::from_raw(ptr);
        }
    }));
}

#[cfg(test)]
mod ffi_smoke_tests {
    //! End-to-end FFI boundary proof (before any protocol work): a mock C#
    //! callback table serves the two fat callbacks, and we verify the MessagePack
    //! round-trip both directions plus matched alloc/free.

    use super::*;
    use crate::ffi::dtos::{PaginationParams, SetIntParams};
    use crate::ffi::types::{CommandType, QueryType};
    use crate::protocol::messages::PlaybackPositionResponse;
    use std::alloc::{Layout, alloc, dealloc};
    use std::cell::RefCell;
    use std::collections::HashMap;

    // A matched allocator standing in for C#'s AllocHGlobal/FreeHGlobal. It is
    // thread-local so parallel tests do not see each other's in-flight buffers
    // (each query allocs + frees on the calling test's thread).
    thread_local! {
        static ALLOCS: RefCell<HashMap<usize, Layout>> = RefCell::new(HashMap::new());
    }
    fn c_alloc(data: &[u8]) -> (*mut u8, u32) {
        let layout = Layout::from_size_align(data.len().max(1), 1).unwrap();
        // SAFETY: the layout is built with `max(1)`, so its size is never zero.
        let ptr = unsafe { alloc(layout) };
        unsafe {
            // SAFETY: `ptr` was just allocated for at least this many bytes, and a
            // fresh allocation cannot overlap the source.
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
        }
        ALLOCS.with(|m| m.borrow_mut().insert(ptr as usize, layout));
        (ptr, data.len() as u32)
    }
    extern "C" fn c_free(ptr: *mut u8) {
        if ptr.is_null() {
            return;
        }
        ALLOCS.with(|m| {
            if let Some(layout) = m.borrow_mut().remove(&(ptr as usize)) {
                // SAFETY: the pointer and layout are the pair `c_alloc` recorded.
                unsafe { dealloc(ptr, layout) };
            }
        });
    }
    fn outstanding_allocs() -> usize {
        ALLOCS.with(|m| m.borrow().len())
    }

    // Records the commands the mock C# side received (command_type + any int
    // param), thread-local so parallel tests stay isolated.
    thread_local! {
        static COMMANDS: RefCell<Vec<(i32, Option<i32>)>> = const { RefCell::new(Vec::new()) };
    }

    extern "C" fn mock_query(
        query_type: i32,
        params_buf: *const u8,
        params_len: u32,
        out_result_buf: *mut *mut u8,
        out_result_len: *mut u32,
    ) -> i32 {
        let response: Vec<u8> = if query_type == QueryType::PlaybackPosition as i32 {
            // no-params query: prove the empty-payload path + result decode
            rmp_serde::to_vec_named(&PlaybackPositionResponse {
                current: 1000,
                total: 5000,
            })
            .unwrap()
        } else if query_type == QueryType::NowPlayingList as i32 {
            // with-params query: prove Rust->C# named-map params decode on C#'s side
            // SAFETY: standing in for the C# side, this reads the buffer the core
            // just passed, which outlives the call.
            let slice = unsafe { std::slice::from_raw_parts(params_buf, params_len as usize) };
            let p: PaginationParams = rmp_serde::from_slice(slice).unwrap();
            rmp_serde::to_vec_named(&PlaybackPositionResponse {
                current: p.offset,
                total: p.limit,
            })
            .unwrap()
        } else if query_type == QueryType::Lyrics as i32 {
            // Non-null but zero-length result: exercises the leak-free error path.
            let (ptr, _len) = c_alloc(&[]);
            // SAFETY: both out-pointers come from the core, which passes writable
            // locals for them.
            unsafe {
                *out_result_buf = ptr;
                *out_result_len = 0;
            }
            return 0;
        } else {
            return -1;
        };
        let (ptr, len) = c_alloc(&response);
        // SAFETY: both out-pointers come from the core, which passes writable
        // locals for them.
        unsafe {
            *out_result_buf = ptr;
            *out_result_len = len;
        }
        0
    }
    extern "C" fn mock_exec(command_type: i32, params_buf: *const u8, params_len: u32) -> i32 {
        // The int-valued commands (SetVolume/SetPosition) carry a SetIntParams;
        // capture the value to prove the param encoding survives the round-trip.
        let value = if command_type == CommandType::SetVolume as i32
            || command_type == CommandType::SetPosition as i32
        {
            // SAFETY: standing in for the C# side, this reads the buffer the core
            // just passed, which outlives the call.
            let slice = unsafe { std::slice::from_raw_parts(params_buf, params_len as usize) };
            rmp_serde::from_slice::<SetIntParams>(slice)
                .ok()
                .map(|p| p.value)
        } else {
            None
        };
        COMMANDS.with(|c| c.borrow_mut().push((command_type, value)));
        0
    }

    fn mock_callbacks() -> MbrcCallbacks {
        MbrcCallbacks {
            query_data: Some(mock_query),
            execute_command: Some(mock_exec),
            free_buffer: Some(c_free),
            on_event: None,
        }
    }

    #[test]
    fn player_actions_route_through_execute_command() {
        let providers = FfiProviders::new(SafeCallbacks::new(mock_callbacks()));
        COMMANDS.with(|c| c.borrow_mut().clear());
        providers.play_pause().unwrap();
        providers.play_pause().unwrap();
        providers.set_volume(73).unwrap();
        let seen = COMMANDS.with(|c| c.borrow().clone());
        assert_eq!(
            seen,
            vec![
                (CommandType::PlayPause as i32, None),
                (CommandType::PlayPause as i32, None),
                (CommandType::SetVolume as i32, Some(73)),
            ]
        );
    }

    #[test]
    fn fat_query_no_params_roundtrips_and_frees() {
        let providers = FfiProviders::new(SafeCallbacks::new(mock_callbacks()));
        let before = outstanding_allocs();
        let pos = providers.playback_position().unwrap();
        assert_eq!(
            pos,
            PlaybackPositionResponse {
                current: 1000,
                total: 5000
            }
        );
        // The C#-allocated result buffer was freed via the free_buffer callback.
        assert_eq!(outstanding_allocs(), before, "result buffer leaked");
    }

    #[test]
    fn fat_query_with_params_roundtrips_the_named_map() {
        // Proves the Rust->C# param encoding (named map, not fixarray) decodes
        // on the mock C# side, and the reply decodes back on ours.
        let cb = SafeCallbacks::new(mock_callbacks());
        let reply: PlaybackPositionResponse = cb
            .query(
                QueryType::NowPlayingList,
                &PaginationParams {
                    offset: 7,
                    limit: 42,
                },
            )
            .unwrap();
        assert_eq!(
            reply,
            PlaybackPositionResponse {
                current: 7,
                total: 42
            }
        );
        assert_eq!(outstanding_allocs(), 0, "result buffer leaked");
    }

    #[test]
    fn empty_result_buffer_is_freed_not_leaked() {
        // A non-null, zero-length result buffer must be freed on the error path.
        let cb = SafeCallbacks::new(mock_callbacks());
        let before = outstanding_allocs();
        let result: crate::providers::HostResult<PlaybackPositionResponse> =
            cb.query_no_params(QueryType::Lyrics);
        assert!(result.is_err());
        assert_eq!(outstanding_allocs(), before, "empty result buffer leaked");
    }

    #[test]
    fn a_host_status_becomes_the_matching_kind_of_error() {
        use crate::providers::HostError;

        extern "C" fn stale(_: i32, _: *const u8, _: u32) -> i32 {
            crate::ffi::types::CommandOutcome::StalePlaylist as i32
        }
        extern "C" fn partial(_: i32, _: *const u8, _: u32) -> i32 {
            crate::ffi::types::CommandOutcome::QueueUncertain as i32
        }
        extern "C" fn declines(_: i32, _: *const u8, _: u32) -> i32 {
            1
        }
        extern "C" fn throws(_: i32, _: *const u8, _: u32) -> i32 {
            -1
        }
        let with = |exec| MbrcCallbacks {
            execute_command: Some(exec),
            ..mock_callbacks()
        };
        let run = |cbs| SafeCallbacks::new(cbs).execute_command(CommandType::Play, &());

        assert_eq!(run(with(stale)), Err(HostError::StalePlaylist));
        assert_eq!(run(with(partial)), Err(HostError::QueueUncertain));
        assert!(matches!(run(with(declines)), Err(HostError::Refused(_))));
        assert!(matches!(run(with(throws)), Err(HostError::Failed(_))));
        let missing = MbrcCallbacks {
            execute_command: None,
            ..mock_callbacks()
        };
        assert!(matches!(run(missing), Err(HostError::Unreachable(_))));
    }

    #[test]
    fn abi_version_mismatch_is_rejected_before_init() {
        // A wrong abi_version is rejected up front (before any callback/storage
        // use), so passing null everything is safe and no global state is set.
        let null_cbs = MbrcCallbacks {
            query_data: None,
            execute_command: None,
            free_buffer: None,
            on_event: None,
        };
        // SAFETY: the ABI check happens before anything reads the table, which is
        // the behaviour under test.
        let code = unsafe { mbrc_initialize(MBRC_ABI_VERSION + 1, null_cbs, std::ptr::null()) };
        assert_eq!(code, MbrcResult::AbiVersionMismatch as c_int);
    }

    #[test]
    fn emit_event_forwards_to_host_on_event() {
        use crate::ffi::types::HostEventType;
        use std::sync::atomic::{AtomicI32, Ordering};

        static LAST_EVENT: AtomicI32 = AtomicI32::new(-1);
        extern "C" fn record(event_type: i32, _payload: *const u8, _len: u32) {
            LAST_EVENT.store(event_type, Ordering::SeqCst);
        }

        let cbs = MbrcCallbacks {
            query_data: None,
            execute_command: None,
            free_buffer: None,
            on_event: Some(record),
        };
        SafeCallbacks::new(cbs).emit_event(HostEventType::CacheStatusChanged, &[]);
        assert_eq!(
            LAST_EVENT.load(Ordering::SeqCst),
            HostEventType::CacheStatusChanged as i32
        );

        // A null on_event is a harmless no-op (the host wants no events).
        let none = MbrcCallbacks {
            query_data: None,
            execute_command: None,
            free_buffer: None,
            on_event: None,
        };
        SafeCallbacks::new(none).emit_event(HostEventType::CacheStatusChanged, &[]);
    }

    #[test]
    fn ffi_guard_passes_through_and_catches_panics() {
        assert_eq!(ffi_guard("ok", || 42), 42);
        // Silence the default panic hook so the expected panic does not spam
        // the test output, then confirm it is translated to an error code.
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let code = ffi_guard("boom", || panic!("expected"));
        std::panic::set_hook(prev);
        assert_eq!(code, MbrcResult::RuntimeError as c_int);
    }
}
