//! Minimal C ABI for Unity / Unreal / native engines.
//!
//! The client is a process-wide singleton: call `arcane_sdk_init` once at launch,
//! then read state with the getters. No handle to carry around.
//!
//! Two return conventions:
//!
//! - **Actions** (`arcane_sdk_init`, `arcane_sdk_refresh`,
//!   `arcane_sdk_set_graphics`, `arcane_sdk_achievement_unlock`) return `0` on
//!   success, `1` on a bad argument (`arcane_sdk_init` takes none, so it never
//!   does), `2` on an SDK error whose `"code: message"` rendering is written
//!   into `err_buf`.
//! - **Getters** return the number of bytes written (excluding the NUL) when they
//!   succeed, or a negative value: `-1` not initialised, `-2` bad argument,
//!   `-3` buffer too small, `-4` value not available, `-5` not found
//!   (`arcane_sdk_saves_read` only: the slot does not exist).
//!
//! Every failure is also recorded for `arcane_sdk_last_error_json`.
//!
//! No panic ever crosses into the engine: every entry point catches it, records
//! an `internal` error and answers its failure value, so the game keeps running.

use std::collections::BTreeMap;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_longlong};
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock;

use serde::Deserialize;

use crate::achievements;
use crate::client::ArcaneClient;
use crate::error::{OwnershipStatus, SdkError};
use crate::friends;
use crate::net::{Channel, NetOptions, Peer, ReceiveInto};
use crate::p2p::{self, HostLeave, LobbyOptions, LobbyQuery, Visibility};

/// Action return codes.
pub const ARCANE_OK: c_int = 0;
pub const ARCANE_ERR_ARGUMENT: c_int = 1;
pub const ARCANE_ERR_SDK: c_int = 2;

/// Getter return codes (negative).
pub const ARCANE_ERR_NOT_INITIALIZED: c_int = -1;
pub const ARCANE_ERR_BAD_BUFFER: c_int = -2;
pub const ARCANE_ERR_BUFFER_TOO_SMALL: c_int = -3;
pub const ARCANE_ERR_UNAVAILABLE: c_int = -4;
pub const ARCANE_ERR_NOT_FOUND: c_int = -5;

/// `arcane_sdk_ownership` results.
pub const ARCANE_OWNERSHIP_OWNED: c_int = 0;
pub const ARCANE_OWNERSHIP_DRM_DISABLED: c_int = 1;

/// `arcane_sdk_lobby_create` visibility values.
pub const ARCANE_LOBBY_FRIENDS: c_int = 0;
pub const ARCANE_LOBBY_CODE: c_int = 1;
pub const ARCANE_LOBBY_FRIENDS_AND_CODE: c_int = 2;
pub const ARCANE_LOBBY_PUBLIC: c_int = 3;

/// `arcane_sdk_net_send` and `arcane_sdk_net_receive` channels.
pub const ARCANE_NET_RELIABLE: c_int = 0;
pub const ARCANE_NET_UNRELIABLE: c_int = 1;

/// `arcane_sdk_net_send` peers besides a peer number.
pub const ARCANE_NET_PEER_HOST: u16 = 0xFFFE;
pub const ARCANE_NET_PEER_ALL: u16 = 0xFFFF;

const MAX_FFI_SLICE_LEN: usize = 64 * 1024 * 1024;

static CLIENT: RwLock<Option<ArcaneClient>> = RwLock::new(None);
static GENERATION: AtomicU64 = AtomicU64::new(0);
thread_local! {
    static LAST_ERROR: std::cell::RefCell<Option<SdkError>> = const { std::cell::RefCell::new(None) };
}

fn store_error(err: &SdkError) {
    LAST_ERROR.with(|slot| {
        *slot.borrow_mut() = Some(err.clone());
    });
}

fn clear_error() {
    LAST_ERROR.with(|slot| {
        *slot.borrow_mut() = None;
    });
}

/// Copy `value` into `buf` as a NUL-terminated C string.
///
/// Returns the byte count written excluding the NUL, or a negative error code.
/// Never writes a partial string: on overflow the buffer is left as an empty
/// C string so callers cannot mistake truncated output for a real value.
fn write_str(value: &str, buf: *mut c_char, len: usize) -> c_int {
    if buf.is_null() || len == 0 {
        return ARCANE_ERR_BAD_BUFFER;
    }
    let Ok(c_value) = CString::new(value) else {
        return ARCANE_ERR_UNAVAILABLE;
    };
    let bytes = c_value.as_bytes_with_nul();
    if bytes.len() > len {
        unsafe { *buf = 0 };
        return ARCANE_ERR_BUFFER_TOO_SMALL;
    }
    let Ok(written) = c_int::try_from(bytes.len() - 1) else {
        unsafe { *buf = 0 };
        return ARCANE_ERR_UNAVAILABLE;
    };
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf as *mut u8, bytes.len());
    }
    written
}

fn write_err(err: &SdkError, buf: *mut c_char, len: usize) {
    store_error(err);
    if buf.is_null() || len == 0 {
        return;
    }
    let max_content = len.saturating_sub(1);
    let rendered = err.to_string().replace('\0', "");
    let mut end = rendered.len().min(max_content);
    while end > 0 && !rendered.is_char_boundary(end) {
        end -= 1;
    }
    let bytes = &rendered.as_bytes()[..end];
    unsafe {
        if !bytes.is_empty() {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf as *mut u8, bytes.len());
        }
        *buf.add(bytes.len()) = 0;
    }
}

/// Clone the singleton out of its lock, so a blocking loopback call never holds
/// the lock the render thread and the lifecycle entry points need. The clone
/// shares the session and the achievement cache, so updates still land on the
/// singleton.
fn client_snapshot() -> Option<ArcaneClient> {
    client_snapshot_with_generation().map(|(client, _)| client)
}

fn client_snapshot_with_generation() -> Option<(ArcaneClient, u64)> {
    let guard = CLIENT.read().unwrap_or_else(|e| e.into_inner());
    let generation = GENERATION.load(Ordering::SeqCst);
    guard.as_ref().cloned().map(|client| (client, generation))
}

/// Read a client field, or return the appropriate negative code.
fn with_client<F>(buf: *mut c_char, len: usize, read: F) -> c_int
where
    F: FnOnce(&ArcaneClient) -> Option<String>,
{
    let guard = CLIENT.read().unwrap_or_else(|e| e.into_inner());
    let Some(client) = guard.as_ref() else {
        let err = SdkError::not_initialized("The Arcane SDK client is not initialised.")
            .with_hint("Call arcane_sdk_init once at launch before reading client state.");
        store_error(&err);
        return ARCANE_ERR_NOT_INITIALIZED;
    };
    match read(client) {
        Some(value) => write_str(&value, buf, len),
        None => ARCANE_ERR_UNAVAILABLE,
    }
}

fn panic_error(payload: Box<dyn std::any::Any + Send>) -> SdkError {
    let detail = payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_default();
    let err = SdkError::internal("The Arcane SDK hit an unexpected error and recovered.")
        .with_hint("The game can keep running; report the context to Arcane Powered.");
    if detail.is_empty() {
        err
    } else {
        err.with_context("panic", detail)
    }
}

/// Run an entry point, answering `fallback` with an `internal` error instead of
/// unwinding into the engine.
fn guard<T>(fallback: T, body: impl FnOnce() -> T) -> T {
    match panic::catch_unwind(AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(payload) => {
            store_error(&panic_error(payload));
            fallback
        }
    }
}

/// [`guard`] for the actions that report into an `err_buf`.
fn guard_action(err_buf: *mut c_char, err_len: usize, body: impl FnOnce() -> c_int) -> c_int {
    match panic::catch_unwind(AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(payload) => {
            write_err(&panic_error(payload), err_buf, err_len);
            ARCANE_ERR_SDK
        }
    }
}

fn install_client(client: ArcaneClient) {
    let old = {
        let mut guard = CLIENT.write().unwrap_or_else(|e| e.into_inner());
        GENERATION.fetch_add(1, Ordering::SeqCst);
        guard.replace(client)
    };
    drop(old);
    clear_error();
}

/// Verify ownership and build the process-wide client. Call once at launch.
///
/// You pass no id: Arcane Powered puts the game id of this title in
/// `ARCANE_GAME_ID` and the signed-in account in `ARCANE_USER_ID` when it
/// launches the game, and the SDK reads both. For local development you set
/// them yourself.
///
/// Returns 0 on success, 2 on an SDK error written to `err_buf` as
/// `"code: message"` — `missing_game_id` when `ARCANE_GAME_ID` is not set.
///
/// # Safety
///
/// `err_buf` must be null or point to at least `err_len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_init(err_buf: *mut c_char, err_len: usize) -> c_int {
    guard_action(err_buf, err_len, || match ArcaneClient::init() {
        Ok(client) => {
            install_client(client);
            ARCANE_OK
        }
        Err(err) => {
            write_err(&err, err_buf, err_len);
            ARCANE_ERR_SDK
        }
    })
}

/// Build the process-wide client of a title **sold without DRM**, which must
/// start whether Arcane is there or not. Call once at launch, instead of
/// `arcane_sdk_init`.
///
/// Only for a title whose DRM is off in the Arcane portal: a game that calls
/// this runs for anyone, owner or not.
///
/// When the game was launched by Arcane and the desktop app answers, it behaves
/// as `arcane_sdk_init`. Otherwise it still succeeds, with a disconnected
/// client: `arcane_sdk_ownership` is `ARCANE_OWNERSHIP_DRM_DISABLED`,
/// `arcane_sdk_disconnected_reason_json` says why, `arcane_sdk_user_id` (and
/// `arcane_sdk_game_id` without `ARCANE_GAME_ID`) answer `-4`.
/// `arcane_sdk_refresh`, every achievement, friend, lobby and save call that
/// would reach Arcane, and `arcane_sdk_net_open` fail with
/// `arcane_unavailable`, not retryable. `arcane_sdk_net_send` answers
/// `lobby_closed` and malformed arguments keep their own error. It never opens
/// the Arcane deep link.
///
/// Calls that only read or arm memory do not fail: the achievement cache, the
/// launch join code and the event drains answer nothing. Use
/// `arcane_sdk_disconnected_reason_json`, not an error, to tell that the client
/// is disconnected.
///
/// Returns 0. It only returns 2, with an `internal` error in `err_buf`, if the
/// SDK itself failed.
///
/// # Safety
///
/// `err_buf` must be null or point to at least `err_len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_init_drm_free(err_buf: *mut c_char, err_len: usize) -> c_int {
    guard_action(err_buf, err_len, || {
        install_client(ArcaneClient::init_drm_free());
        ARCANE_OK
    })
}

/// Write why `arcane_sdk_init_drm_free` left the client disconnected, as the
/// same JSON as `arcane_sdk_last_error_json`.
///
/// Returns the bytes written, `-1` when not initialised, `-2` / `-3` for the
/// buffer, and `-4` when the client is connected.
///
/// # Safety
///
/// `buf` must be null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_disconnected_reason_json(
    buf: *mut c_char,
    len: usize,
) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        with_client(buf, len, |c| c.disconnected_reason().map(SdkError::to_json))
    })
}

/// Re-run the ownership check against Arcane desktop and update the client.
///
/// Returns 0 on success, 1 if the client is not initialised, 2 on an SDK error.
/// On failure the client keeps its previous state.
///
/// # Safety
///
/// `err_buf` must be null or point to at least `err_len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_refresh(err_buf: *mut c_char, err_len: usize) -> c_int {
    guard_action(err_buf, err_len, || {
        let Some((mut client, generation)) = client_snapshot_with_generation() else {
            let err = SdkError::not_initialized("The Arcane SDK client is not initialised.")
                .with_hint(
                    "Call arcane_sdk_init once at launch before calling arcane_sdk_refresh.",
                );
            write_err(&err, err_buf, err_len);
            return ARCANE_ERR_ARGUMENT;
        };
        match client.refresh() {
            Ok(_) => {
                let old = {
                    let mut guard = CLIENT.write().unwrap_or_else(|e| e.into_inner());
                    if guard.is_some() && GENERATION.load(Ordering::SeqCst) == generation {
                        guard.replace(client)
                    } else {
                        None
                    }
                };
                drop(old);
                clear_error();
                ARCANE_OK
            }
            Err(err) => {
                write_err(&err, err_buf, err_len);
                ARCANE_ERR_SDK
            }
        }
    })
}

/// End the play session and drop the client.
///
/// Reports the final playtime to the Arcane desktop app with a 2-second timeout,
/// then releases the singleton. Call it when the game exits; it is also what you
/// want on an editor play-mode reload.
#[no_mangle]
pub extern "C" fn arcane_sdk_shutdown() {
    guard((), || {
        let client = {
            let mut guard = CLIENT.write().unwrap_or_else(|e| e.into_inner());
            GENERATION.fetch_add(1, Ordering::SeqCst);
            guard.take()
        };
        if let Some(client) = client {
            client.shutdown();
        }
        clear_error();
    })
}

/// Count one rendered frame, for FPS sampling. Call once per frame.
///
/// Outside a sampling window this is a relaxed atomic load; inside one it adds a
/// relaxed increment. Does nothing before `arcane_sdk_init` succeeds.
#[no_mangle]
pub extern "C" fn arcane_sdk_frame() {
    guard((), || {
        let guard = CLIENT.read().unwrap_or_else(|e| e.into_inner());
        if let Some(client) = guard.as_ref() {
            client.frame();
        }
    })
}

/// Record the current display settings, attached to the FPS samples that follow.
///
/// Both strings are NUL-terminated UTF-8, for example `"2560x1440"` and
/// `"high"`. Empty strings clear the values. Never call this from the render
/// loop — it takes a short lock.
///
/// Returns 0 on success, 1 on a null / non-UTF-8 argument or when the client is
/// not initialised.
///
/// # Safety
///
/// `resolution` and `preset` must be valid NUL-terminated C strings.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_set_graphics(
    resolution: *const c_char,
    preset: *const c_char,
) -> c_int {
    guard(ARCANE_ERR_ARGUMENT, || {
        if resolution.is_null() || preset.is_null() {
            return ARCANE_ERR_ARGUMENT;
        }
        let (Ok(resolution), Ok(preset)) = (
            CStr::from_ptr(resolution).to_str(),
            CStr::from_ptr(preset).to_str(),
        ) else {
            return ARCANE_ERR_ARGUMENT;
        };

        let guard = CLIENT.read().unwrap_or_else(|e| e.into_inner());
        let Some(client) = guard.as_ref() else {
            let err = SdkError::not_initialized("The Arcane SDK client is not initialised.")
                .with_hint("Call arcane_sdk_init once at launch before arcane_sdk_set_graphics.");
            store_error(&err);
            return ARCANE_ERR_ARGUMENT;
        };
        client.set_graphics(resolution, preset);
        ARCANE_OK
    })
}

/// Write the play session state as JSON into `buf`:
/// `{"session_id","tracking","played_seconds","fps_sampling","samples_taken","last_fps_avg"}`.
///
/// `tracking` is `"active"`, `"pending"` or `"disabled"`. 256 bytes is enough.
///
/// # Safety
///
/// `buf` must be null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_session_json(buf: *mut c_char, len: usize) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        with_client(buf, len, |c| Some(c.session().to_json()))
    })
}

/// Write every achievement of this title as JSON into `buf`:
/// `{"achievements":[{"key","title","description","icon_url","hidden","unlocked_at"}]}`.
///
/// `unlocked_at` is a Unix timestamp, or `null` while the achievement is locked.
/// This makes one synchronous loopback call — call it on a loading screen or the
/// achievements screen, never from the render loop. It also fills the cache
/// `arcane_sdk_achievement_is_unlocked` reads.
///
/// Returns the bytes written, or `-1` when not initialised, `-2` / `-3` for the
/// buffer, `-4` when the call failed — the failure is then readable with
/// `arcane_sdk_last_error_json`.
///
/// # Safety
///
/// `buf` must be null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_achievements_json(buf: *mut c_char, len: usize) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        let Some(client) = client_snapshot() else {
            let err = SdkError::not_initialized("The Arcane SDK client is not initialised.")
                .with_hint("Call arcane_sdk_init once at launch before reading achievements.");
            store_error(&err);
            return ARCANE_ERR_NOT_INITIALIZED;
        };
        match client.achievements().list() {
            Ok(list) => {
                clear_error();
                write_str(&achievements::to_json(&list), buf, len)
            }
            Err(err) => {
                store_error(&err);
                ARCANE_ERR_UNAVAILABLE
            }
        }
    })
}

/// Unlock an achievement for the signed-in player.
///
/// `key` is the achievement key from the Arcane portal, NUL-terminated UTF-8.
/// Idempotent — call it every time the condition holds. One synchronous loopback
/// call, so never call it from the render loop.
///
/// Returns 0 on success (including an already-unlocked or queued answer), 1 if
/// `key` is null or not UTF-8 or the client is not initialised, 2 on an SDK
/// error written to `err_buf` as `"code: message"`.
///
/// # Safety
///
/// `key` must be a valid NUL-terminated C string. `err_buf` must be null or
/// point to at least `err_len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_achievement_unlock(
    key: *const c_char,
    err_buf: *mut c_char,
    err_len: usize,
) -> c_int {
    guard_action(err_buf, err_len, || {
        if key.is_null() {
            return ARCANE_ERR_ARGUMENT;
        }
        let Ok(key) = CStr::from_ptr(key).to_str() else {
            return ARCANE_ERR_ARGUMENT;
        };

        let Some(client) = client_snapshot() else {
            let err = SdkError::not_initialized("The Arcane SDK client is not initialised.")
                .with_hint(
                    "Call arcane_sdk_init once at launch before arcane_sdk_achievement_unlock.",
                );
            write_err(&err, err_buf, err_len);
            return ARCANE_ERR_ARGUMENT;
        };
        match client.achievements().unlock(key) {
            Ok(_) => {
                clear_error();
                ARCANE_OK
            }
            Err(err) => {
                write_err(&err, err_buf, err_len);
                ARCANE_ERR_SDK
            }
        }
    })
}

/// Whether an achievement is unlocked, from the cache the last
/// `arcane_sdk_achievements_json` call filled.
///
/// Reads memory only. Returns 1 (unlocked), 0 (locked), `-1` when the client is
/// not initialised, `-2` when `key` is null or not UTF-8, and `-4` when the SDK
/// has nothing to answer with: the list was never loaded, or it did not carry
/// this key.
///
/// # Safety
///
/// `key` must be a valid NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_achievement_is_unlocked(key: *const c_char) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        if key.is_null() {
            return ARCANE_ERR_BAD_BUFFER;
        }
        let Ok(key) = CStr::from_ptr(key).to_str() else {
            return ARCANE_ERR_BAD_BUFFER;
        };

        let guard = CLIENT.read().unwrap_or_else(|e| e.into_inner());
        let Some(client) = guard.as_ref() else {
            return ARCANE_ERR_NOT_INITIALIZED;
        };
        match client.achievements().is_unlocked(key) {
            Some(unlocked) => c_int::from(unlocked),
            None => ARCANE_ERR_UNAVAILABLE,
        }
    })
}

/// Write this player's friends as JSON into `buf`:
/// `{"friends":[{"user_id","pseudo","online","in_game","joinable","lobby_id",
/// "playing_game_id"}],"stale":bool}`.
///
/// `in_game` is `true` for a friend playing this title right now. `lobby_id`
/// (else `null`) is their lobby of this title other than a `code` lobby, full or
/// not, and `joinable` is `true` when it also has a free slot: check it before
/// passing `lobby_id` to `arcane_sdk_lobby_join`. `playing_game_id` names
/// whatever title they are in, `null` when none. `stale` is
/// `true` when the Arcane desktop app answered from its cache because it is
/// offline. This makes one synchronous loopback call — call it when a menu
/// opens or on a timer of your own, never from the render loop.
///
/// Returns the bytes written, or `-1` when not initialised, `-2` / `-3` for the
/// buffer, `-4` when the call failed — the failure is then readable with
/// `arcane_sdk_last_error_json`.
///
/// # Safety
///
/// `buf` must be null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_friends_json(buf: *mut c_char, len: usize) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        let Some(client) = client_snapshot() else {
            let err = SdkError::not_initialized("The Arcane SDK client is not initialised.")
                .with_hint("Call arcane_sdk_init once at launch before reading friends.");
            store_error(&err);
            return ARCANE_ERR_NOT_INITIALIZED;
        };
        match client.friends().list() {
            Ok(list) => {
                clear_error();
                write_str(&friends::to_json(&list), buf, len)
            }
            Err(err) => {
                store_error(&err);
                ARCANE_ERR_UNAVAILABLE
            }
        }
    })
}

/// Send a friend request to another Arcane account, typically a lobby member.
///
/// `user_id` is NUL-terminated UTF-8. One synchronous loopback call. Returns 0
/// on success, 1 on a null / non-UTF-8 argument or before init, 2 on an SDK
/// error written to `err_buf` as `"code: message"` — `user_not_found`, or
/// `already_friends` when you are friends or a request is already pending.
///
/// # Safety
///
/// `user_id` must be a valid NUL-terminated C string.
/// `err_buf` must be null or point to at least `err_len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_friend_request(
    user_id: *const c_char,
    err_buf: *mut c_char,
    err_len: usize,
) -> c_int {
    guard_action(err_buf, err_len, || {
        let Some(Some(user_id)) = c_str(user_id) else {
            return ARCANE_ERR_ARGUMENT;
        };
        let client = match lobby_client("arcane_sdk_friend_request") {
            Ok(client) => client,
            Err(err) => {
                write_err(&err, err_buf, err_len);
                return ARCANE_ERR_ARGUMENT;
            }
        };

        match client.friends().send_request(user_id) {
            Ok(()) => {
                clear_error();
                ARCANE_OK
            }
            Err(err) => {
                write_err(&err, err_buf, err_len);
                ARCANE_ERR_SDK
            }
        }
    })
}

/// Read a NUL-terminated C string, treating null as absent.
///
/// # Safety
///
/// `value` must be null or a valid NUL-terminated C string.
unsafe fn c_str<'a>(value: *const c_char) -> Option<Option<&'a str>> {
    if value.is_null() {
        return Some(None);
    }
    match CStr::from_ptr(value).to_str() {
        Ok(value) => Some(Some(value)),
        Err(_) => None,
    }
}

/// Decode a base64 payload argument. A null pointer is an empty payload; a
/// string that is not base64 is a bad argument.
///
/// # Safety
///
/// `payload_b64` must be null or a valid NUL-terminated C string.
unsafe fn payload_arg(payload_b64: *const c_char) -> Option<Vec<u8>> {
    let raw = c_str(payload_b64)?.unwrap_or_default();
    p2p::decode_payload_arg(raw)
}

fn visibility_arg(visibility: c_int) -> Option<Visibility> {
    match visibility {
        ARCANE_LOBBY_FRIENDS => Some(Visibility::Friends),
        ARCANE_LOBBY_CODE => Some(Visibility::Code),
        ARCANE_LOBBY_FRIENDS_AND_CODE => Some(Visibility::FriendsAndCode),
        ARCANE_LOBBY_PUBLIC => Some(Visibility::Public),
        _ => None,
    }
}

fn bad_lobby_argument(detail: &str) -> c_int {
    let err = SdkError::invalid_argument(detail)
        .with_hint("Pass a base64 payload of at most 4096 raw bytes, and a known visibility.");
    store_error(&err);
    ARCANE_ERR_BAD_BUFFER
}

fn lobby_result(lobby: Result<crate::p2p::Lobby, SdkError>, buf: *mut c_char, len: usize) -> c_int {
    match lobby {
        Ok(lobby) => {
            clear_error();
            write_str(&p2p::to_json(&lobby), buf, len)
        }
        Err(err) => {
            store_error(&err);
            ARCANE_ERR_UNAVAILABLE
        }
    }
}

fn lobby_client(action: &str) -> Result<ArcaneClient, SdkError> {
    client_snapshot().ok_or_else(|| {
        SdkError::not_initialized("The Arcane SDK client is not initialised.").with_hint(format!(
            "Call arcane_sdk_init once at launch before {action}."
        ))
    })
}

/// Open a lobby with this player as its host and write it as JSON into `buf`.
///
/// `visibility` is `ARCANE_LOBBY_FRIENDS` (0), `ARCANE_LOBBY_CODE` (1),
/// `ARCANE_LOBBY_FRIENDS_AND_CODE` (2) or `ARCANE_LOBBY_PUBLIC` (3). `payload_b64` is your connection blob,
/// base64-encoded, at most 4096 raw bytes — null means no payload. The JSON is
/// `{"lobby_id","join_code","host_user_id","host_payload","members":[{"user_id",
/// "pseudo","payload"}],"max_players","metadata":{},"host_leave":"close"}`, payloads base64.
///
/// One synchronous loopback call — never from the render loop. Returns the
/// bytes written, or `-1` when not initialised, `-2` on a bad argument or
/// buffer, `-3` when the buffer is too small, `-4` when the call failed — then
/// readable with `arcane_sdk_last_error_json`.
///
/// # Safety
///
/// `payload_b64` must be null or a valid NUL-terminated C string. `buf` must be
/// null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_lobby_create(
    max_players: u8,
    visibility: c_int,
    payload_b64: *const c_char,
    buf: *mut c_char,
    len: usize,
) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        let Some(payload) = payload_arg(payload_b64) else {
            return bad_lobby_argument("The lobby payload is null-terminated but not base64.");
        };
        let Some(visibility) = visibility_arg(visibility) else {
            return bad_lobby_argument("That is not an Arcane lobby visibility.");
        };
        let client = match lobby_client("arcane_sdk_lobby_create") {
            Ok(client) => client,
            Err(err) => {
                store_error(&err);
                return ARCANE_ERR_NOT_INITIALIZED;
            }
        };

        lobby_result(
            client.p2p().create_lobby(max_players, visibility, &payload),
            buf,
            len,
        )
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateOptionsArg {
    max_players: u8,
    visibility: String,
    #[serde(default)]
    payload: Option<String>,
    #[serde(default)]
    metadata: BTreeMap<String, String>,
    #[serde(default)]
    host_leave: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MetadataArg {
    #[serde(default)]
    metadata: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchArg {
    #[serde(default)]
    filters: BTreeMap<String, String>,
    #[serde(default)]
    has_free_slot: Option<bool>,
    #[serde(default)]
    limit: Option<u8>,
}

fn host_leave_name(name: Option<&str>) -> Option<HostLeave> {
    match name {
        None | Some("close") => Some(HostLeave::Close),
        Some("transfer") => Some(HostLeave::Transfer),
        _ => None,
    }
}

fn visibility_name(name: &str) -> Option<Visibility> {
    match name {
        "friends" => Some(Visibility::Friends),
        "code" => Some(Visibility::Code),
        "friends_and_code" => Some(Visibility::FriendsAndCode),
        "public" => Some(Visibility::Public),
        _ => None,
    }
}

/// # Safety
///
/// `raw` must be null or a valid NUL-terminated C string.
unsafe fn json_arg<T: for<'de> Deserialize<'de>>(raw: *const c_char, empty: &str) -> Option<T> {
    let text = match c_str(raw)? {
        Some(text) if !text.trim().is_empty() => text,
        _ => empty,
    };
    serde_json::from_str(text).ok()
}

fn bad_json_argument(detail: &str) -> c_int {
    let err = SdkError::invalid_argument(detail).with_hint(
        "Pass a JSON object as documented in arcane_sdk.h; metadata is at most 16 string pairs.",
    );
    store_error(&err);
    ARCANE_ERR_BAD_BUFFER
}

fn initialized_client(action: &str) -> Result<ArcaneClient, c_int> {
    lobby_client(action).map_err(|err| {
        store_error(&err);
        ARCANE_ERR_NOT_INITIALIZED
    })
}

/// Open a lobby from a JSON options object and write it as JSON into `buf`.
///
/// `options_json` is `{"max_players":4,"visibility":"public","payload":"<base64>",
/// "metadata":{"mode":"coop"},"host_leave":"transfer"}` — `visibility` is `friends`,
/// `code`, `friends_and_code` or `public`; `payload`, `metadata` and `host_leave`
/// (`close`, the default, or `transfer`) are optional. A
/// `public` lobby is listed by `arcane_sdk_lobby_search` to every player who
/// owns the game. Same JSON out, return values and threading rules as
/// `arcane_sdk_lobby_create`, with `"metadata"` and `"host_leave"` added: the lobby
/// JSON carries `"host_leave"` too, and `host_changed` events exist.
///
/// # Safety
///
/// `options_json` must be null or a valid NUL-terminated C string. `buf` must
/// be null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_lobby_create_json(
    options_json: *const c_char,
    buf: *mut c_char,
    len: usize,
) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        let Some(options) = json_arg::<CreateOptionsArg>(options_json, "") else {
            return bad_json_argument("The lobby options are not a valid JSON object.");
        };
        let Some(visibility) = visibility_name(&options.visibility) else {
            return bad_json_argument("That is not an Arcane lobby visibility.");
        };
        let Some(host_leave) = host_leave_name(options.host_leave.as_deref()) else {
            return bad_json_argument("That is not an Arcane host_leave setting.");
        };
        let Some(payload) = p2p::decode_payload_arg(options.payload.as_deref().unwrap_or_default())
        else {
            return bad_lobby_argument("The lobby payload is not base64.");
        };
        let client = match initialized_client("arcane_sdk_lobby_create_json") {
            Ok(client) => client,
            Err(code) => return code,
        };
        let metadata: Vec<(&str, &str)> = options
            .metadata
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();

        lobby_result(
            client.p2p().create(LobbyOptions {
                max_players: options.max_players,
                visibility,
                payload: &payload,
                metadata: &metadata,
                host_leave,
            }),
            buf,
            len,
        )
    })
}

/// Replace the metadata of a lobby this player hosts, and write the lobby as
/// JSON into `buf`.
///
/// `metadata_json` is `{"metadata":{"map":"harbor","mode":"coop"}}`: the whole
/// set, not a patch — `{}` clears it. The other members get a `lobby_updated`
/// event. Same return values as `arcane_sdk_lobby_create`; a caller that is
/// not the host gets `-4` with `not_host`.
///
/// # Safety
///
/// `lobby_id` and `metadata_json` must be null or valid NUL-terminated C
/// strings. `buf` must be null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_lobby_set_metadata(
    lobby_id: *const c_char,
    metadata_json: *const c_char,
    buf: *mut c_char,
    len: usize,
) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        let Some(Some(lobby_id)) = c_str(lobby_id) else {
            return bad_lobby_argument("The lobby id is null or not UTF-8.");
        };
        let Some(arg) = json_arg::<MetadataArg>(metadata_json, "{}") else {
            return bad_json_argument("The lobby metadata is not a valid JSON object.");
        };
        let client = match initialized_client("arcane_sdk_lobby_set_metadata") {
            Ok(client) => client,
            Err(code) => return code,
        };
        let metadata: Vec<(&str, &str)> = arg
            .metadata
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();

        lobby_result(client.p2p().set_metadata(lobby_id, &metadata), buf, len)
    })
}

/// List the open public lobbies of this game and write them as JSON into
/// `buf`.
///
/// `query_json` is `{"filters":{"mode":"coop"},"has_free_slot":true,"limit":20}`,
/// every field optional; null means no filter, free slots only, 20 results.
/// Lobbies hosted by a friend come first, then the newest. The JSON is
/// `{"lobbies":[{"lobby_id","host_user_id","host_pseudo","members",
/// "max_players","metadata","host_is_friend"}]}` — join one with
/// `arcane_sdk_lobby_join`. Same return values and threading rules as
/// `arcane_sdk_lobby_create`.
///
/// # Safety
///
/// `query_json` must be null or a valid NUL-terminated C string. `buf` must be
/// null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_lobby_search(
    query_json: *const c_char,
    buf: *mut c_char,
    len: usize,
) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        let Some(arg) = json_arg::<SearchArg>(query_json, "{}") else {
            return bad_json_argument("The lobby search query is not a valid JSON object.");
        };
        let client = match initialized_client("arcane_sdk_lobby_search") {
            Ok(client) => client,
            Err(code) => return code,
        };
        let defaults = LobbyQuery::default();
        let query = LobbyQuery {
            filters: arg.filters.into_iter().collect(),
            has_free_slot: arg.has_free_slot.unwrap_or(defaults.has_free_slot),
            limit: arg.limit.unwrap_or(defaults.limit),
        };

        match client.p2p().search(&query) {
            Ok(lobbies) => {
                clear_error();
                write_str(&p2p::summaries_to_json(&lobbies), buf, len)
            }
            Err(err) => {
                store_error(&err);
                ARCANE_ERR_UNAVAILABLE
            }
        }
    })
}

/// Join the lobby a six-character code points at, and write it as JSON into
/// `buf`.
///
/// The code is uppercased before it is checked. Same JSON, return values and
/// threading rules as `arcane_sdk_lobby_create`; a malformed code gives `-4`
/// with `invalid_argument` in `arcane_sdk_last_error_json`, raised before any
/// call.
///
/// # Safety
///
/// `join_code` and `payload_b64` must be null or valid NUL-terminated C
/// strings. `buf` must be null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_lobby_join_code(
    join_code: *const c_char,
    payload_b64: *const c_char,
    buf: *mut c_char,
    len: usize,
) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        let Some(Some(join_code)) = c_str(join_code) else {
            return bad_lobby_argument("The join code is null or not UTF-8.");
        };
        let Some(payload) = payload_arg(payload_b64) else {
            return bad_lobby_argument("The lobby payload is null-terminated but not base64.");
        };
        let client = match lobby_client("arcane_sdk_lobby_join_code") {
            Ok(client) => client,
            Err(err) => {
                store_error(&err);
                return ARCANE_ERR_NOT_INITIALIZED;
            }
        };

        lobby_result(client.p2p().join_by_code(join_code, &payload), buf, len)
    })
}

/// Join a lobby by id — what an invite event carries — and write it as JSON
/// into `buf`.
///
/// Same JSON, return values and threading rules as `arcane_sdk_lobby_create`.
///
/// # Safety
///
/// `lobby_id` and `payload_b64` must be null or valid NUL-terminated C strings.
/// `buf` must be null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_lobby_join(
    lobby_id: *const c_char,
    payload_b64: *const c_char,
    buf: *mut c_char,
    len: usize,
) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        let Some(Some(lobby_id)) = c_str(lobby_id) else {
            return bad_lobby_argument("The lobby id is null or not UTF-8.");
        };
        let Some(payload) = payload_arg(payload_b64) else {
            return bad_lobby_argument("The lobby payload is null-terminated but not base64.");
        };
        let client = match lobby_client("arcane_sdk_lobby_join") {
            Ok(client) => client,
            Err(err) => {
                store_error(&err);
                return ARCANE_ERR_NOT_INITIALIZED;
            }
        };

        lobby_result(client.p2p().join(lobby_id, &payload), buf, len)
    })
}

/// Read a lobby as Arcane knows it right now and write it as JSON into `buf`.
///
/// Use it after a `resync` event, or whenever you would rather ask than replay
/// events. Same JSON, return values and threading rules as
/// `arcane_sdk_lobby_create`; it joins nothing and leaves nothing.
///
/// # Safety
///
/// `lobby_id` must be null or a valid NUL-terminated C string. `buf` must be
/// null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_lobby_get(
    lobby_id: *const c_char,
    buf: *mut c_char,
    len: usize,
) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        let Some(Some(lobby_id)) = c_str(lobby_id) else {
            return bad_lobby_argument("The lobby id is null or not UTF-8.");
        };
        let client = match lobby_client("arcane_sdk_lobby_get") {
            Ok(client) => client,
            Err(err) => {
                store_error(&err);
                return ARCANE_ERR_NOT_INITIALIZED;
            }
        };

        lobby_result(client.p2p().get_lobby(lobby_id), buf, len)
    })
}

/// Invite one friend to a lobby.
///
/// Both ids are NUL-terminated UTF-8. One synchronous loopback call. Returns 0
/// on success, 1 on a null / non-UTF-8 argument or before init, 2 on an SDK
/// error written to `err_buf` as `"code: message"` — `not_friends` when that
/// account is not a friend.
///
/// # Safety
///
/// `lobby_id` and `to_user_id` must be valid NUL-terminated C strings.
/// `err_buf` must be null or point to at least `err_len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_lobby_invite(
    lobby_id: *const c_char,
    to_user_id: *const c_char,
    err_buf: *mut c_char,
    err_len: usize,
) -> c_int {
    guard_action(err_buf, err_len, || {
        let (Some(Some(lobby_id)), Some(Some(to_user_id))) = (c_str(lobby_id), c_str(to_user_id))
        else {
            return ARCANE_ERR_ARGUMENT;
        };
        let client = match lobby_client("arcane_sdk_lobby_invite") {
            Ok(client) => client,
            Err(err) => {
                write_err(&err, err_buf, err_len);
                return ARCANE_ERR_ARGUMENT;
            }
        };

        match client.p2p().invite(lobby_id, to_user_id) {
            Ok(()) => {
                clear_error();
                ARCANE_OK
            }
            Err(err) => {
                write_err(&err, err_buf, err_len);
                ARCANE_ERR_SDK
            }
        }
    })
}

/// Leave a lobby. The host of a `close` lobby ends it; in a `transfer` lobby the
/// longest-standing member becomes host.
///
/// Same return values as `arcane_sdk_lobby_invite`.
///
/// # Safety
///
/// `lobby_id` must be a valid NUL-terminated C string. `err_buf` must be null
/// or point to at least `err_len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_lobby_leave(
    lobby_id: *const c_char,
    err_buf: *mut c_char,
    err_len: usize,
) -> c_int {
    guard_action(err_buf, err_len, || {
        lobby_action(
            lobby_id,
            err_buf,
            err_len,
            "arcane_sdk_lobby_leave",
            |client, id| client.p2p().leave(id),
        )
    })
}

/// Close a lobby this player hosts. Its members get a `lobby_closed` event.
///
/// Same return values as `arcane_sdk_lobby_invite`.
///
/// # Safety
///
/// `lobby_id` must be a valid NUL-terminated C string. `err_buf` must be null
/// or point to at least `err_len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_lobby_close(
    lobby_id: *const c_char,
    err_buf: *mut c_char,
    err_len: usize,
) -> c_int {
    guard_action(err_buf, err_len, || {
        lobby_action(
            lobby_id,
            err_buf,
            err_len,
            "arcane_sdk_lobby_close",
            |client, id| client.p2p().close(id),
        )
    })
}

/// # Safety
///
/// `lobby_id` must be a valid NUL-terminated C string. `err_buf` must be null
/// or point to at least `err_len` writable bytes.
unsafe fn lobby_action<F>(
    lobby_id: *const c_char,
    err_buf: *mut c_char,
    err_len: usize,
    action: &str,
    call: F,
) -> c_int
where
    F: FnOnce(&ArcaneClient, &str) -> Result<(), SdkError>,
{
    let Some(Some(lobby_id)) = c_str(lobby_id) else {
        return ARCANE_ERR_ARGUMENT;
    };
    let client = match lobby_client(action) {
        Ok(client) => client,
        Err(err) => {
            write_err(&err, err_buf, err_len);
            return ARCANE_ERR_ARGUMENT;
        }
    };

    match call(&client, lobby_id) {
        Ok(()) => {
            clear_error();
            ARCANE_OK
        }
        Err(err) => {
            write_err(&err, err_buf, err_len);
            ARCANE_ERR_SDK
        }
    }
}

/// Write the join code this game was launched with into `buf`.
///
/// Set when the player started the game from a friend's "Join" in the
/// launcher. Read from the Arcane desktop app on the first call and cached for
/// the process; `-4` when there is none, when the desktop app predates the
/// route, or in offline-only mode. 8 bytes is enough.
///
/// # Safety
///
/// `buf` must be null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_launch_join_code(buf: *mut c_char, len: usize) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        let client = match lobby_client("arcane_sdk_launch_join_code") {
            Ok(client) => client,
            Err(err) => {
                store_error(&err);
                return ARCANE_ERR_NOT_INITIALIZED;
            }
        };
        match client.p2p().launch_join_code() {
            Some(code) => write_str(&code, buf, len),
            None => ARCANE_ERR_UNAVAILABLE,
        }
    })
}

/// Write the lobby events collected since the last call as JSON into `buf`, and
/// drop them:
/// `{"events":[{"type":"invite|member_joined|member_left|host_changed|lobby_closed|lobby_updated","lobby_id",…}]}`.
///
/// Reads memory only — the `arcane-session` thread does the polling, armed by
/// the first lobby call. Payloads are base64. `member_joined` carries
/// `user_id`, `pseudo` and `payload`; `invite` carries `join_code`,
/// `from_user_id` and `pseudo`; `member_left` carries `user_id`; `host_changed`
/// carries `user_id`, the new host.
///
/// The queue is drained **only** once the JSON is safely in `buf`: a `-3` keeps
/// every event so you can retry with a larger buffer.
///
/// # Safety
///
/// `buf` must be null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_lobby_events_json(buf: *mut c_char, len: usize) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        let client = match lobby_client("arcane_sdk_lobby_events_json") {
            Ok(client) => client,
            Err(err) => {
                store_error(&err);
                return ARCANE_ERR_NOT_INITIALIZED;
            }
        };

        let (rendered, through) = client.p2p().events_json();
        let written = write_str(&rendered, buf, len);
        if let (true, Some(through)) = (written >= 0, through) {
            client.p2p().discard(through);
        }
        written
    })
}

/// Open the coop network on a lobby this player already created or joined.
///
/// `lobby_id` is NUL-terminated UTF-8. `allow_relay` is 1 to let a link fall
/// back to Arcane's relay when no direct path exists, 0 to keep every link
/// direct. One synchronous loopback call, then two local connections; links to
/// the other members come up afterwards, as `peer_connected` events. Opening
/// again replaces the previous network.
///
/// Returns 0 on success, 1 on a null / non-UTF-8 argument or before init, 2 on
/// an SDK error written to `err_buf` as `"code: message"` — `not_in_lobby`,
/// `no_open_session`, `network_required`, `feature_unavailable`.
///
/// # Safety
///
/// `lobby_id` must be a valid NUL-terminated C string. `err_buf` must be null
/// or point to at least `err_len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_net_open(
    lobby_id: *const c_char,
    allow_relay: c_int,
    err_buf: *mut c_char,
    err_len: usize,
) -> c_int {
    guard_action(err_buf, err_len, || {
        let options = NetOptions {
            allow_relay: allow_relay != 0,
        };
        lobby_action(
            lobby_id,
            err_buf,
            err_len,
            "arcane_sdk_net_open",
            |client, id| client.net().open(id, options),
        )
    })
}

/// Send one message on the coop network.
///
/// `peer` is a peer number from a `peer_connected` event,
/// `ARCANE_NET_PEER_HOST` or `ARCANE_NET_PEER_ALL` (the host only). `channel`
/// is `ARCANE_NET_RELIABLE` (at most 65535 bytes) or `ARCANE_NET_UNRELIABLE`
/// (at most 1200 bytes). Writes to a local socket and returns; it never waits
/// on the other player.
///
/// Returns 0 on success, 1 on a bad argument or before init, 2 on an SDK error
/// written to `err_buf` — `lobby_closed` when the network is not open.
///
/// # Safety
///
/// `data` must be null with `data_len` 0, or point to `data_len` readable
/// bytes. `err_buf` must be null or point to at least `err_len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_net_send(
    peer: u16,
    channel: c_int,
    data: *const u8,
    data_len: usize,
    err_buf: *mut c_char,
    err_len: usize,
) -> c_int {
    guard_action(err_buf, err_len, || {
        let channel = match channel {
            ARCANE_NET_RELIABLE => Channel::Reliable,
            ARCANE_NET_UNRELIABLE => Channel::Unreliable,
            _ => return ARCANE_ERR_ARGUMENT,
        };
        let bytes: &[u8] = match (data.is_null(), data_len) {
            (_, 0) => &[],
            (true, _) => return ARCANE_ERR_ARGUMENT,
            (false, len) if len > MAX_FFI_SLICE_LEN => return ARCANE_ERR_ARGUMENT,
            (false, len) => std::slice::from_raw_parts(data, len),
        };
        let peer = match peer {
            ARCANE_NET_PEER_HOST => Peer::Host,
            ARCANE_NET_PEER_ALL => Peer::All,
            index => Peer::Index(index),
        };
        let client = match lobby_client("arcane_sdk_net_send") {
            Ok(client) => client,
            Err(err) => {
                write_err(&err, err_buf, err_len);
                return ARCANE_ERR_ARGUMENT;
            }
        };
        match client.net().send(peer, channel, bytes) {
            Ok(()) => ARCANE_OK,
            Err(err) => {
                write_err(&err, err_buf, err_len);
                ARCANE_ERR_SDK
            }
        }
    })
}

/// Take the next received message into `buf`.
///
/// Reads memory only — call it in a loop every frame until it answers `-4`.
/// Writes the sender's peer number into `peer_out` and its channel into
/// `channel_out` (either may be null), and returns the message length, which
/// can be 0. Returns `-1` before init, `-2` on a null `buf` with a non-zero
/// `len`, `-3` when the next message is longer than `len` (it is kept; 65535
/// bytes always fit), `-4` when nothing is waiting.
///
/// # Safety
///
/// `buf` must point to at least `len` writable bytes (or be null with `len`
/// 0). `peer_out` and `channel_out` must be null or valid for one write.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_net_receive(
    peer_out: *mut u16,
    channel_out: *mut c_int,
    buf: *mut u8,
    len: usize,
) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        if (buf.is_null() && len != 0) || len > MAX_FFI_SLICE_LEN {
            return ARCANE_ERR_BAD_BUFFER;
        }
        let client = match lobby_client("arcane_sdk_net_receive") {
            Ok(client) => client,
            Err(err) => {
                store_error(&err);
                return ARCANE_ERR_NOT_INITIALIZED;
            }
        };
        let target: &mut [u8] = if len == 0 {
            &mut []
        } else {
            std::slice::from_raw_parts_mut(buf, len)
        };
        match client.net().receive_into(target) {
            ReceiveInto::Empty => ARCANE_ERR_UNAVAILABLE,
            ReceiveInto::TooSmall => ARCANE_ERR_BUFFER_TOO_SMALL,
            ReceiveInto::Received { peer, channel, len } => {
                let Ok(len_out) = c_int::try_from(len) else {
                    return ARCANE_ERR_UNAVAILABLE;
                };
                if !peer_out.is_null() {
                    *peer_out = peer;
                }
                if !channel_out.is_null() {
                    *channel_out = match channel {
                        Channel::Reliable => ARCANE_NET_RELIABLE,
                        Channel::Unreliable => ARCANE_NET_UNRELIABLE,
                    };
                }
                len_out
            }
        }
    })
}

/// Write the coop network events collected since the last call as JSON into
/// `buf`, and drop them: `{"events":[{"type":"peer_connected|quality|
/// peer_disconnected|relay_refused|closed",…}]}`.
///
/// `peer_connected` carries `peer`, `user_id`, `route` (`direct` | `relayed`)
/// and `is_host`; `quality` carries `peer`, `user_id`, `route`, `rtt_ms`,
/// `loss_pct` and `jitter_ms` (`null` until measured); `peer_disconnected`
/// carries `peer`, `user_id` and `reason`; `relay_refused` carries `peer` and
/// `user_id`; `closed` carries `reason`. Reads memory only. On `-3` every event
/// is kept so you can retry with a larger buffer.
///
/// # Safety
///
/// `buf` must be null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_net_events_json(buf: *mut c_char, len: usize) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        let client = match lobby_client("arcane_sdk_net_events_json") {
            Ok(client) => client,
            Err(err) => {
                store_error(&err);
                return ARCANE_ERR_NOT_INITIALIZED;
            }
        };
        let (rendered, through) = client.net().events_json();
        let written = write_str(&rendered, buf, len);
        if let (true, Some(through)) = (written >= 0, through) {
            client.net().discard_events(through);
        }
        written
    })
}

/// Close the coop network for this player. Messages not yet received are
/// discarded. Best effort, one loopback call; does nothing before init.
#[no_mangle]
pub extern "C" fn arcane_sdk_net_close() {
    guard((), || {
        if let Some(client) = client_snapshot() {
            client.net().close();
        }
    })
}

/// Whether the coop network is open and attached. Returns 1 or 0.
#[no_mangle]
pub extern "C" fn arcane_sdk_net_is_open() -> c_int {
    guard(0, || {
        client_snapshot().map_or(0, |client| c_int::from(client.net().is_open()))
    })
}

/// Start collecting friend presence changes on the background session thread.
///
/// Call it once when your friends UI opens; after that
/// `arcane_sdk_friend_events_json` hands you what changed. Calling it again is
/// free. Nothing is collected until you do, so a game that never calls this
/// pays nothing.
///
/// Returns `0` on success, or `1` when not initialised — then readable with
/// `arcane_sdk_last_error_json`. It never fails otherwise: a desktop app that
/// predates the route retires collecting silently, which shows up as
/// `"friend_events":"unavailable"` in `arcane_sdk_session_json`.
#[no_mangle]
pub extern "C" fn arcane_sdk_friends_subscribe() -> c_int {
    guard(ARCANE_ERR_ARGUMENT, || {
        let client = match lobby_client("subscribing to friend presence") {
            Ok(client) => client,
            Err(err) => {
                store_error(&err);
                return ARCANE_ERR_ARGUMENT;
            }
        };

        client.friends().subscribe();
        clear_error();
        ARCANE_OK
    })
}

/// Write the friend presence changes collected since the last call into `buf`,
/// oldest first: `{"events":[…]}`, the same envelope as the lobby feed.
///
/// Each entry is `{"type":"presence","user_id","online","in_game",
/// "playing_game_id","joinable","lobby_id"}`, or `{"type":"resync"}` when
/// changes were lost before this client read them — re-read
/// `arcane_sdk_friends_json` on one, nothing else is implied. `playing_game_id`
/// and `lobby_id` are absent when the friend has none.
///
/// Reads memory only — the `arcane-session` thread does the asking, armed by
/// `arcane_sdk_friends_subscribe`. Without that call this is always `[]`.
///
/// The queue is drained **only** once the JSON is safely in `buf`: a `-3` keeps
/// every event so you can retry with a larger buffer.
///
/// Returns the bytes written, or `-1` when not initialised, `-2` / `-3` for the
/// buffer.
///
/// # Safety
///
/// `buf` must be null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_friend_events_json(buf: *mut c_char, len: usize) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        let client = match lobby_client("arcane_sdk_friend_events_json") {
            Ok(client) => client,
            Err(err) => {
                store_error(&err);
                return ARCANE_ERR_NOT_INITIALIZED;
            }
        };

        let (rendered, through) = client.friends().events_json();
        let written = write_str(&rendered, buf, len);
        if let (true, Some(through)) = (written >= 0, through) {
            client.friends().discard(through);
        }
        written
    })
}

/// Whether a client is currently initialised. Returns 1 or 0.
#[no_mangle]
pub extern "C" fn arcane_sdk_is_initialized() -> c_int {
    guard(0, || {
        let guard = CLIENT.read().unwrap_or_else(|e| e.into_inner());
        c_int::from(guard.is_some())
    })
}

/// Ownership as of the last check.
///
/// Returns 0 (owned), 1 (DRM disabled for this title), or -1 if not initialised.
#[no_mangle]
pub extern "C" fn arcane_sdk_ownership() -> c_int {
    guard(ARCANE_ERR_NOT_INITIALIZED, || {
        let guard = CLIENT.read().unwrap_or_else(|e| e.into_inner());
        match guard.as_ref().map(ArcaneClient::ownership) {
            Some(OwnershipStatus::Owned) => ARCANE_OWNERSHIP_OWNED,
            Some(OwnershipStatus::DrmDisabled) => ARCANE_OWNERSHIP_DRM_DISABLED,
            None => ARCANE_ERR_NOT_INITIALIZED,
        }
    })
}

/// Unix timestamp of the ownership ticket's expiry, or -1 when unknown.
#[no_mangle]
pub extern "C" fn arcane_sdk_ticket_expires_at() -> c_longlong {
    guard(-1, || {
        let guard = CLIENT.read().unwrap_or_else(|e| e.into_inner());
        guard
            .as_ref()
            .and_then(ArcaneClient::ticket_expires_at)
            .unwrap_or(-1) as c_longlong
    })
}

/// Unix timestamp of the last successful check, or -1 when not initialised.
#[no_mangle]
pub extern "C" fn arcane_sdk_checked_at() -> c_longlong {
    guard(-1, || {
        let guard = CLIENT.read().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().map(ArcaneClient::checked_at).unwrap_or(-1) as c_longlong
    })
}

/// Write the signed-in Arcane account id into `buf`.
///
/// # Safety
///
/// `buf` must be null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_user_id(buf: *mut c_char, len: usize) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        with_client(buf, len, |c| c.user_id().map(str::to_string))
    })
}

/// Write the game id this client was initialised with into `buf`.
///
/// # Safety
///
/// `buf` must be null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_game_id(buf: *mut c_char, len: usize) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        with_client(buf, len, |c| {
            Some(c.game_id())
                .filter(|id| !id.is_empty())
                .map(str::to_string)
        })
    })
}

/// Write the device fingerprint into `buf` — this machine *and* this account.
///
/// Derived from the account key, not the hardware: the same machine reports a
/// different value for a different signed-in account. Empty when DRM is off for
/// the title and no fingerprint is cached yet.
///
/// # Safety
///
/// `buf` must be null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_device_hash(buf: *mut c_char, len: usize) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        with_client(buf, len, |c| Some(c.device_hash().to_string()))
    })
}

/// Write the last error as JSON into `buf`:
/// `{"code","message","hint","retryable","context"}`.
///
/// Returns -4 when no error has been recorded since the last success.
///
/// # Safety
///
/// `buf` must be null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_last_error_json(buf: *mut c_char, len: usize) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        LAST_ERROR.with(|slot| match slot.borrow().as_ref() {
            Some(err) => write_str(&err.to_json(), buf, len),
            None => ARCANE_ERR_UNAVAILABLE,
        })
    })
}

/// List all save slots for this game as JSON into `buf`:
/// `{"slots":[{"slot":"slot-1","size_bytes":128,"updated_at":"..."}]}`.
///
/// One synchronous loopback call — never from the render loop. Returns bytes
/// written (>= 0), or `-1` not initialised, `-2` bad buffer, `-3` buffer too
/// small, `-4` SDK error (readable with `arcane_sdk_last_error_json`).
///
/// # Safety
///
/// `buf` must be null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_saves_list_json(buf: *mut c_char, len: usize) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        if buf.is_null() || len == 0 {
            return ARCANE_ERR_BAD_BUFFER;
        }
        let Some(client) = client_snapshot() else {
            return ARCANE_ERR_NOT_INITIALIZED;
        };
        match client.saves().list() {
            Ok(slots) => {
                clear_error();
                let json = serde_json::json!({ "slots": slots }).to_string();
                write_str(&json, buf, len)
            }
            Err(err) => {
                store_error(&err);
                ARCANE_ERR_UNAVAILABLE
            }
        }
    })
}

/// Read the raw bytes of a save slot into `buf`.
///
/// One synchronous loopback call — never from the render loop.
/// Returns the byte count written (>= 0) on success, or:
/// - `-1` when not initialised;
/// - `-2` when `slot` is null or invalid UTF-8;
/// - `-3` when `buf` is too small (`*out_size`, if non-null, receives the
///   required byte length so the caller can allocate and retry);
/// - `-4` when an SDK error occurred (readable with
///   `arcane_sdk_last_error_json`): the slot may exist, so never treat it as
///   "no save";
/// - `-5` when the slot does not exist (`*out_size`, if non-null, is `0`).
///
/// # Safety
///
/// `slot` must be a valid NUL-terminated C string. `buf` must be null or point
/// to at least `len` writable bytes. `out_size` must be null or writable.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_saves_read(
    slot: *const c_char,
    buf: *mut u8,
    len: usize,
    out_size: *mut usize,
) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        if slot.is_null() {
            return ARCANE_ERR_BAD_BUFFER;
        }
        let Ok(slot_str) = CStr::from_ptr(slot).to_str() else {
            return ARCANE_ERR_BAD_BUFFER;
        };
        let Some(client) = client_snapshot() else {
            return ARCANE_ERR_NOT_INITIALIZED;
        };
        match client.saves().read(slot_str) {
            Ok(Some(data)) => {
                clear_error();
                if !out_size.is_null() {
                    *out_size = data.len();
                }
                if data.len() > len || (buf.is_null() && !data.is_empty()) {
                    return ARCANE_ERR_BUFFER_TOO_SMALL;
                }
                let Ok(len_out) = c_int::try_from(data.len()) else {
                    return ARCANE_ERR_UNAVAILABLE;
                };
                if !data.is_empty() {
                    std::ptr::copy_nonoverlapping(data.as_ptr(), buf, data.len());
                }
                len_out
            }
            Ok(None) => {
                clear_error();
                if !out_size.is_null() {
                    *out_size = 0;
                }
                ARCANE_ERR_NOT_FOUND
            }
            Err(err) => {
                store_error(&err);
                ARCANE_ERR_UNAVAILABLE
            }
        }
    })
}

/// Atomically write `data_len` bytes to a save slot (32 MiB max, 8 slots max).
///
/// One synchronous loopback call — never from the render loop. Returns `0` on
/// success, `1` on a bad argument, `2` on an SDK error written into `err_buf`
/// and `arcane_sdk_last_error_json`.
///
/// # Safety
///
/// `slot` must be a valid NUL-terminated C string. `data` must point to at
/// least `data_len` readable bytes (or be null when `data_len == 0`). `err_buf`
/// must be null or point to at least `err_len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_saves_write(
    slot: *const c_char,
    data: *const u8,
    data_len: usize,
    err_buf: *mut c_char,
    err_len: usize,
) -> c_int {
    guard_action(err_buf, err_len, || {
        if slot.is_null() || (data.is_null() && data_len > 0) || data_len > MAX_FFI_SLICE_LEN {
            return ARCANE_ERR_ARGUMENT;
        }
        let Ok(slot_str) = CStr::from_ptr(slot).to_str() else {
            return ARCANE_ERR_ARGUMENT;
        };
        let slice = if data_len == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(data, data_len)
        };
        let Some(client) = client_snapshot() else {
            let err = SdkError::not_initialized("Arcane SDK is not initialised.");
            write_err(&err, err_buf, err_len);
            return ARCANE_ERR_SDK;
        };
        match client.saves().write(slot_str, slice) {
            Ok(_) => {
                clear_error();
                ARCANE_OK
            }
            Err(err) => {
                write_err(&err, err_buf, err_len);
                ARCANE_ERR_SDK
            }
        }
    })
}

/// Delete a save slot.
///
/// One synchronous loopback call — never from the render loop. Returns `0` on
/// success (even if the slot did not exist), `1` on a bad argument, `2` on an
/// SDK error written into `err_buf` and `arcane_sdk_last_error_json`.
///
/// # Safety
///
/// `slot` must be a valid NUL-terminated C string. `err_buf` must be null or
/// point to at least `err_len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_saves_delete(
    slot: *const c_char,
    err_buf: *mut c_char,
    err_len: usize,
) -> c_int {
    guard_action(err_buf, err_len, || {
        if slot.is_null() {
            return ARCANE_ERR_ARGUMENT;
        }
        let Ok(slot_str) = CStr::from_ptr(slot).to_str() else {
            return ARCANE_ERR_ARGUMENT;
        };
        let Some(client) = client_snapshot() else {
            let err = SdkError::not_initialized("Arcane SDK is not initialised.");
            write_err(&err, err_buf, err_len);
            return ARCANE_ERR_SDK;
        };
        match client.saves().delete(slot_str) {
            Ok(_) => {
                clear_error();
                ARCANE_OK
            }
            Err(err) => {
                write_err(&err, err_buf, err_len);
                ARCANE_ERR_SDK
            }
        }
    })
}

/// Write the cloud-save sync status as JSON into `buf`:
/// `{"status":"synced","cloud_enabled":true,"message":null}`.
///
/// `status` is one of `synced`, `syncing`, `conflict`, `offline`, `quota`.
/// Returns bytes written (>= 0), or `-1` / `-2` / `-3` / `-4`.
///
/// # Safety
///
/// `buf` must be null or point to at least `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_saves_status_json(buf: *mut c_char, len: usize) -> c_int {
    guard(ARCANE_ERR_UNAVAILABLE, || {
        if buf.is_null() || len == 0 {
            return ARCANE_ERR_BAD_BUFFER;
        }
        let Some(client) = client_snapshot() else {
            return ARCANE_ERR_NOT_INITIALIZED;
        };
        match client.saves().status() {
            Ok(status) => {
                clear_error();
                let json = serde_json::to_string(&status).unwrap_or_default();
                write_str(&json, buf, len)
            }
            Err(err) => {
                store_error(&err);
                ARCANE_ERR_UNAVAILABLE
            }
        }
    })
}

/// Trigger an immediate cloud sync check for this game's saves.
///
/// One synchronous loopback call — never from the render loop. Returns `0` on
/// success, `2` on an SDK error written into `err_buf` and
/// `arcane_sdk_last_error_json`.
///
/// # Safety
///
/// `err_buf` must be null or point to at least `err_len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn arcane_sdk_saves_flush(err_buf: *mut c_char, err_len: usize) -> c_int {
    guard_action(err_buf, err_len, || {
        let Some(client) = client_snapshot() else {
            let err = SdkError::not_initialized("Arcane SDK is not initialised.");
            write_err(&err, err_buf, err_len);
            return ARCANE_ERR_SDK;
        };
        match client.saves().flush() {
            Ok(_) => {
                clear_error();
                ARCANE_OK
            }
            Err(err) => {
                write_err(&err, err_buf, err_len);
                ARCANE_ERR_SDK
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// `CLIENT` and `LAST_ERROR` are process-wide, so tests that touch them must
    /// not run concurrently.
    static GLOBAL_STATE: Mutex<()> = Mutex::new(());

    fn read_c_string(buf: &[c_char]) -> String {
        let bytes: Vec<u8> = buf
            .iter()
            .take_while(|b| **b != 0)
            .map(|b| *b as u8)
            .collect();
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn write_str_reports_bytes_and_nul_terminates() {
        let mut buf = [1 as c_char; 16];
        let written = write_str("game-abc", buf.as_mut_ptr(), buf.len());
        assert_eq!(written, 8);
        assert_eq!(read_c_string(&buf), "game-abc");
        assert_eq!(buf[8], 0);
    }

    #[test]
    fn write_str_refuses_to_truncate() {
        let mut buf = [1 as c_char; 4];
        let written = write_str("game-abc", buf.as_mut_ptr(), buf.len());
        assert_eq!(written, ARCANE_ERR_BUFFER_TOO_SMALL);
        // Left as an empty C string, never a partial value.
        assert_eq!(buf[0], 0);
    }

    #[test]
    fn write_str_rejects_null_and_zero_length_buffers() {
        let mut buf = [0 as c_char; 8];
        assert_eq!(
            write_str("x", std::ptr::null_mut(), 8),
            ARCANE_ERR_BAD_BUFFER
        );
        assert_eq!(write_str("x", buf.as_mut_ptr(), 0), ARCANE_ERR_BAD_BUFFER);
    }

    #[test]
    fn write_str_exact_fit_succeeds() {
        let mut buf = [1 as c_char; 4];
        assert_eq!(write_str("abc", buf.as_mut_ptr(), buf.len()), 3);
        assert_eq!(read_c_string(&buf), "abc");
    }

    #[test]
    fn write_err_truncates_and_always_nul_terminates() {
        let err = SdkError::not_owned("You do not own this game.")
            .with_hint("Buy it on the Arcane Store.");
        let mut buf = [1 as c_char; 12];
        write_err(&err, buf.as_mut_ptr(), buf.len());
        assert_eq!(buf[buf.len() - 1], 0);
        assert!(read_c_string(&buf).starts_with("not_owned"));
    }

    #[test]
    fn write_err_records_the_error_for_last_error_json() {
        let _guard = GLOBAL_STATE.lock().unwrap_or_else(|e| e.into_inner());

        let err = SdkError::network_required("Go online once.").with_hint("Open Arcane.");
        write_err(&err, std::ptr::null_mut(), 0);

        let mut buf = [0 as c_char; 512];
        let written = unsafe { arcane_sdk_last_error_json(buf.as_mut_ptr(), buf.len()) };
        assert!(written > 0);
        let parsed: serde_json::Value = serde_json::from_str(&read_c_string(&buf)).unwrap();
        assert_eq!(parsed["code"], "network_required");
        assert_eq!(parsed["retryable"], true);

        clear_error();
    }

    #[test]
    fn getters_report_not_initialized_before_init() {
        let _guard = GLOBAL_STATE.lock().unwrap_or_else(|e| e.into_inner());

        arcane_sdk_shutdown();
        let mut buf = [0 as c_char; 64];

        assert_eq!(
            unsafe { arcane_sdk_user_id(buf.as_mut_ptr(), buf.len()) },
            ARCANE_ERR_NOT_INITIALIZED
        );
        assert_eq!(
            unsafe { arcane_sdk_game_id(buf.as_mut_ptr(), buf.len()) },
            ARCANE_ERR_NOT_INITIALIZED
        );
        assert_eq!(arcane_sdk_ownership(), ARCANE_ERR_NOT_INITIALIZED);
        assert_eq!(arcane_sdk_is_initialized(), 0);
        assert_eq!(arcane_sdk_ticket_expires_at(), -1);
        assert_eq!(arcane_sdk_checked_at(), -1);
    }

    #[test]
    fn frame_and_session_json_are_safe_before_init() {
        let _guard = GLOBAL_STATE.lock().unwrap_or_else(|e| e.into_inner());

        arcane_sdk_shutdown();
        arcane_sdk_frame();

        let mut buf = [0 as c_char; 256];
        assert_eq!(
            unsafe { arcane_sdk_session_json(buf.as_mut_ptr(), buf.len()) },
            ARCANE_ERR_NOT_INITIALIZED
        );
        assert_eq!(
            unsafe { arcane_sdk_set_graphics(c"1920x1080".as_ptr(), c"ultra".as_ptr()) },
            ARCANE_ERR_ARGUMENT
        );
    }

    #[test]
    fn the_achievement_entry_points_are_safe_before_init() {
        let _guard = GLOBAL_STATE.lock().unwrap_or_else(|e| e.into_inner());

        arcane_sdk_shutdown();
        let mut buf = [0 as c_char; 256];

        assert_eq!(
            unsafe { arcane_sdk_achievements_json(buf.as_mut_ptr(), buf.len()) },
            ARCANE_ERR_NOT_INITIALIZED
        );
        assert_eq!(
            unsafe {
                arcane_sdk_achievement_unlock(c"first-blood".as_ptr(), buf.as_mut_ptr(), buf.len())
            },
            ARCANE_ERR_ARGUMENT
        );
        assert_eq!(
            unsafe { arcane_sdk_achievement_is_unlocked(c"first-blood".as_ptr()) },
            ARCANE_ERR_NOT_INITIALIZED
        );
    }

    #[test]
    fn the_friends_entry_point_is_safe_before_init() {
        let _guard = GLOBAL_STATE.lock().unwrap_or_else(|e| e.into_inner());

        arcane_sdk_shutdown();
        let mut buf = [0 as c_char; 256];

        assert_eq!(
            unsafe { arcane_sdk_friends_json(buf.as_mut_ptr(), buf.len()) },
            ARCANE_ERR_NOT_INITIALIZED
        );
    }

    #[test]
    fn the_achievement_entry_points_reject_a_null_key() {
        let mut buf = [0 as c_char; 64];
        assert_eq!(
            unsafe { arcane_sdk_achievement_unlock(std::ptr::null(), buf.as_mut_ptr(), buf.len()) },
            ARCANE_ERR_ARGUMENT
        );
        assert_eq!(
            unsafe { arcane_sdk_achievement_is_unlocked(std::ptr::null()) },
            ARCANE_ERR_BAD_BUFFER
        );
    }

    #[test]
    fn set_graphics_rejects_null_arguments() {
        assert_eq!(
            unsafe { arcane_sdk_set_graphics(std::ptr::null(), std::ptr::null()) },
            ARCANE_ERR_ARGUMENT
        );
    }

    #[test]
    fn a_panic_never_crosses_the_c_boundary() {
        let _guard = GLOBAL_STATE.lock().unwrap_or_else(|e| e.into_inner());

        let value = guard(-7, || -> c_int { panic!("boom") });
        assert_eq!(value, -7);

        let mut buf = [0 as c_char; 512];
        let written = unsafe { arcane_sdk_last_error_json(buf.as_mut_ptr(), buf.len()) };
        assert!(written > 0);
        let parsed: serde_json::Value = serde_json::from_str(&read_c_string(&buf)).unwrap();
        assert_eq!(parsed["code"], "internal");
        assert!(parsed["context"].to_string().contains("boom"));

        let mut err = [0 as c_char; 256];
        let rc = guard_action(err.as_mut_ptr(), err.len(), || {
            panic!("{}", String::from("again"))
        });
        assert_eq!(rc, ARCANE_ERR_SDK);
        assert!(read_c_string(&err).starts_with("internal:"));

        clear_error();
    }

    #[test]
    fn the_json_lobby_entry_points_check_their_arguments_before_init() {
        let _guard = GLOBAL_STATE.lock().unwrap_or_else(|e| e.into_inner());

        arcane_sdk_shutdown();
        let mut buf = [0 as c_char; 256];
        let (ptr, len) = (buf.as_mut_ptr(), buf.len());

        unsafe {
            assert_eq!(
                arcane_sdk_lobby_create_json(std::ptr::null(), ptr, len),
                ARCANE_ERR_BAD_BUFFER
            );
            assert_eq!(
                arcane_sdk_lobby_create_json(c"not json".as_ptr(), ptr, len),
                ARCANE_ERR_BAD_BUFFER
            );
            assert_eq!(
                arcane_sdk_lobby_create_json(
                    c"{\"max_players\":4,\"visibility\":\"open\"}".as_ptr(),
                    ptr,
                    len
                ),
                ARCANE_ERR_BAD_BUFFER
            );
            assert_eq!(
                arcane_sdk_lobby_create_json(
                    c"{\"max_players\":4,\"visibility\":\"public\",\"extra\":1}".as_ptr(),
                    ptr,
                    len
                ),
                ARCANE_ERR_BAD_BUFFER
            );
            assert_eq!(
                arcane_sdk_lobby_create_json(
                    c"{\"max_players\":4,\"visibility\":\"public\",\"metadata\":{\"mode\":\"coop\"}}".as_ptr(),
                    ptr,
                    len
                ),
                ARCANE_ERR_NOT_INITIALIZED
            );
            assert_eq!(
                arcane_sdk_lobby_create_json(
                    c"{\"max_players\":4,\"visibility\":\"public\",\"host_leave\":\"promote\"}".as_ptr(),
                    ptr,
                    len
                ),
                ARCANE_ERR_BAD_BUFFER
            );
            assert_eq!(
                arcane_sdk_lobby_create_json(
                    c"{\"max_players\":4,\"visibility\":\"public\",\"host_leave\":\"transfer\"}".as_ptr(),
                    ptr,
                    len
                ),
                ARCANE_ERR_NOT_INITIALIZED
            );
            assert_eq!(
                arcane_sdk_lobby_search(c"{\"limit\":\"many\"}".as_ptr(), ptr, len),
                ARCANE_ERR_BAD_BUFFER
            );
            assert_eq!(
                arcane_sdk_lobby_search(std::ptr::null(), ptr, len),
                ARCANE_ERR_NOT_INITIALIZED
            );
            assert_eq!(
                arcane_sdk_lobby_set_metadata(std::ptr::null(), c"{}".as_ptr(), ptr, len),
                ARCANE_ERR_BAD_BUFFER
            );
            assert_eq!(
                arcane_sdk_lobby_set_metadata(
                    c"lobby-1".as_ptr(),
                    c"{\"metadata\":[]}".as_ptr(),
                    ptr,
                    len
                ),
                ARCANE_ERR_BAD_BUFFER
            );
            assert_eq!(
                arcane_sdk_lobby_set_metadata(c"lobby-1".as_ptr(), std::ptr::null(), ptr, len),
                ARCANE_ERR_NOT_INITIALIZED
            );
        }
        assert_eq!(
            visibility_arg(ARCANE_LOBBY_PUBLIC),
            Some(Visibility::Public)
        );
        assert_eq!(visibility_name("public"), Some(Visibility::Public));
        assert_eq!(visibility_name("Public"), None);
    }
}
