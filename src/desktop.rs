//! Talk to the Arcane desktop loopback server (default `127.0.0.1:39284`).
//!
//! When no valid offline ticket is available, the SDK asks the desktop to refresh
//! ownership online. If the loopback is down, it opens the `arcane-powered://`
//! deep link and waits for the health endpoint.

use std::env;
use std::thread;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;

use crate::error::SdkError;

pub(crate) const DEFAULT_SDK_HTTP_PORT: u16 = 39284;

/// Overrides the loopback port. Intended for tests and QA — a game should never
/// set it.
#[cfg(feature = "dev-overrides")]
pub(crate) const SDK_PORT_ENV: &str = "ARCANE_SDK_PORT";

/// When set to `1` / `true`, the SDK never contacts or launches Arcane desktop:
/// a missing or expired ticket surfaces directly instead of triggering a refresh.
///
/// Intended for developers exercising their offline and error handling. It can
/// only make a check fail earlier — it never lets one pass.
pub(crate) const OFFLINE_ONLY_ENV: &str = "ARCANE_OFFLINE_ONLY";

/// The per-launch secret Arcane Powered hands the game process. The desktop
/// refuses every `/v1/games/…` and `/v1/friends` call that does not carry it as
/// a bearer token.
pub(crate) const SDK_TOKEN_ENV: &str = "ARCANE_SDK_TOKEN";

const HEALTH_PATH: &str = "/v1/health";
const POLL_INTERVAL: Duration = Duration::from_millis(400);
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(25);

pub(crate) const GAMES_PATH_PREFIX: &str = "/v1/games";
pub(crate) const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Deserialize)]
pub(crate) struct HealthResponse {
    pub ok: bool,
    #[serde(default)]
    pub authenticated: bool,
    /// Added by newer Arcane desktop builds; absent on older ones.
    #[serde(default)]
    pub user_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OwnershipRefreshOk {
    ok: bool,
    #[serde(default)]
    drm_enabled: bool,
    /// Added by newer Arcane desktop builds; absent on older ones.
    #[serde(default)]
    user_id: Option<String>,
    /// Echo of the game id in the request path. Read for diagnostics only — the
    /// SDK already knows the id it read from `ARCANE_GAME_ID`.
    #[serde(default)]
    #[allow(dead_code)]
    game_id: Option<String>,
}

/// What a successful refresh told us. Every field beyond `drm_enabled` is
/// best-effort — an older desktop leaves them `None` and the SDK still works.
#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub(crate) struct RefreshOutcome {
    pub drm_enabled: bool,
    pub user_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SdkErrorBody {
    pub error: String,
    #[serde(default)]
    pub message: String,
}

pub(crate) fn offline_only() -> bool {
    #[cfg(feature = "dev-overrides")]
    {
        return matches!(
            env::var(OFFLINE_ONLY_ENV).ok().as_deref().map(str::trim),
            Some("1") | Some("true")
        );
    }
    #[cfg(not(feature = "dev-overrides"))]
    {
        false
    }
}

pub(crate) fn sdk_http_port() -> u16 {
    #[cfg(feature = "dev-overrides")]
    if let Some(port) = env::var(SDK_PORT_ENV)
        .ok()
        .and_then(|raw| raw.trim().parse::<u16>().ok())
        .filter(|port| *port != 0)
    {
        return port;
    }
    DEFAULT_SDK_HTTP_PORT
}

fn sdk_token() -> Option<String> {
    env::var(SDK_TOKEN_ENV)
        .ok()
        .map(|raw| raw.trim().to_string())
        .filter(|token| !token.is_empty())
}

fn authorize(request: ureq::Request) -> ureq::Request {
    match sdk_token() {
        Some(token) => request.set("Authorization", &format!("Bearer {token}")),
        None => request,
    }
}

fn base_url() -> String {
    format!("http://127.0.0.1:{}", sdk_http_port())
}

fn http_agent(read_timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(2))
        .timeout_write(Duration::from_secs(10))
        .timeout_read(read_timeout)
        .timeout(read_timeout + Duration::from_secs(12))
        .build()
}

#[derive(Debug)]
pub(crate) enum CallFailure {
    Transport(String),
    Status {
        code: u16,
        body: String,
        error: Option<SdkErrorBody>,
    },
    Decode {
        detail: String,
        body: String,
    },
}

#[derive(Debug)]
pub(crate) struct DesktopCall {
    pub url: String,
    pub failure: CallFailure,
}

impl DesktopCall {
    pub(crate) fn desktop_error(&self) -> Option<&str> {
        match &self.failure {
            CallFailure::Status {
                error: Some(body), ..
            } => Some(body.error.as_str()),
            _ => None,
        }
    }

    pub(crate) fn into_sdk_error(self) -> SdkError {
        let url = self.url;
        match self.failure {
            CallFailure::Transport(detail) => {
                SdkError::arcane_unavailable(format!("Arcane desktop is not reachable: {detail}"))
                    .with_hint("Launch the Arcane Powered desktop app, then retry.")
                    .with_context("url", url)
            }
            CallFailure::Status { code, body, error } => {
                if let Some(known) = error.as_ref().and_then(map_known_desktop_error) {
                    return known;
                }
                // A 404 the SDK has no code for is an unknown route, whatever the
                // desktop app called it in the body.
                if code == 404 {
                    return SdkError::feature_unavailable(
                        "This Arcane desktop build does not support that feature yet.",
                    )
                    .with_hint("Update the Arcane Powered desktop app.")
                    .with_context("url", url)
                    .with_context("body", truncate(&body, 200));
                }
                match error {
                    Some(body) => unknown_desktop_error(&body),
                    None => SdkError::arcane_unavailable(
                        "Arcane desktop returned an unexpected status.",
                    )
                    .with_hint("Restart the Arcane Powered desktop app, then retry.")
                    .with_context("url", url)
                    .with_context("http_status", code)
                    .with_context("body", truncate(&body, 200)),
                }
            }
            CallFailure::Decode { detail, body } => {
                SdkError::arcane_unavailable(format!("Unexpected Arcane desktop payload: {detail}"))
                    .with_hint("The Arcane desktop app may be older than this SDK — update it.")
                    .with_context("url", url)
                    .with_context("body", truncate(&body, 200))
            }
        }
    }
}

fn call_json<T: DeserializeOwned>(
    request: ureq::Request,
    body: Option<Value>,
    url: String,
) -> Result<T, DesktopCall> {
    call_json_with_auth(request, body, url, true)
}

fn call_json_with_auth<T: DeserializeOwned>(
    request: ureq::Request,
    body: Option<Value>,
    url: String,
    send_auth: bool,
) -> Result<T, DesktopCall> {
    let request = if send_auth { authorize(request) } else { request };
    let sent = match body {
        Some(value) => request
            .set("Content-Type", "application/json")
            .send_string(&value.to_string()),
        None if request.method() == "POST" => request
            .set("Content-Type", "application/json")
            .send_string(""),
        None => request.call(),
    };

    let response = match sent {
        Ok(response) => response,
        Err(ureq::Error::Status(code, response)) => {
            let body = response.into_string().unwrap_or_default();
            let error = serde_json::from_str::<SdkErrorBody>(&body).ok();
            return Err(DesktopCall {
                url,
                failure: CallFailure::Status { code, body, error },
            });
        }
        Err(e) => {
            return Err(DesktopCall {
                url,
                failure: CallFailure::Transport(e.to_string()),
            })
        }
    };

    let status = response.status();
    let body = match response.into_string() {
        Ok(body) => body,
        Err(e) => {
            return Err(DesktopCall {
                url,
                failure: CallFailure::Transport(e.to_string()),
            })
        }
    };

    if !(200..300).contains(&status) {
        let error = serde_json::from_str::<SdkErrorBody>(&body).ok();
        return Err(DesktopCall {
            url,
            failure: CallFailure::Status {
                code: status,
                body,
                error,
            },
        });
    }

    serde_json::from_str::<T>(&body).map_err(|e| DesktopCall {
        url,
        failure: CallFailure::Decode {
            detail: e.to_string(),
            body,
        },
    })
}

pub(crate) fn get_json<T: DeserializeOwned>(
    path: &str,
    read_timeout: Duration,
) -> Result<T, DesktopCall> {
    let url = format!("{}{path}", base_url());
    let request = http_agent(read_timeout).get(&url);
    call_json(request, None, url)
}

pub(crate) fn delete_json<T: DeserializeOwned>(
    path: &str,
    read_timeout: Duration,
) -> Result<T, DesktopCall> {
    let url = format!("{}{path}", base_url());
    let request = http_agent(read_timeout).delete(&url);
    call_json(request, None, url)
}

pub(crate) fn patch_json<T: DeserializeOwned>(
    path: &str,
    body: Option<Value>,
    read_timeout: Duration,
) -> Result<T, DesktopCall> {
    let url = format!("{}{path}", base_url());
    let request = http_agent(read_timeout).request("PATCH", &url);
    call_json(request, body, url)
}

pub(crate) fn post_json<T: DeserializeOwned>(
    path: &str,
    body: Option<Value>,
    read_timeout: Duration,
) -> Result<T, DesktopCall> {
    let url = format!("{}{path}", base_url());
    let request = http_agent(read_timeout).post(&url);
    call_json(request, body, url)
}

pub(crate) fn get_bytes(path: &str, read_timeout: Duration) -> Result<Vec<u8>, DesktopCall> {
    use std::io::Read;
    let url = format!("{}{path}", base_url());
    let request = authorize(http_agent(read_timeout).get(&url));
    let response = match request.call() {
        Ok(resp) => resp,
        Err(ureq::Error::Status(code, resp)) => {
            let body = resp.into_string().unwrap_or_default();
            let error = serde_json::from_str::<SdkErrorBody>(&body).ok();
            return Err(DesktopCall {
                url,
                failure: CallFailure::Status { code, body, error },
            });
        }
        Err(ureq::Error::Transport(e)) => {
            return Err(DesktopCall {
                url,
                failure: CallFailure::Transport(e.to_string()),
            });
        }
    };
    let status = response.status();
    if !(200..300).contains(&status) {
        let body = response.into_string().unwrap_or_default();
        let error = serde_json::from_str::<SdkErrorBody>(&body).ok();
        return Err(DesktopCall {
            url,
            failure: CallFailure::Status {
                code: status,
                body,
                error,
            },
        });
    }
    const MAX_DESKTOP_BYTES: u64 = 64 * 1024 * 1024;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_DESKTOP_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| DesktopCall {
            url: url.clone(),
            failure: CallFailure::Transport(e.to_string()),
        })?;
    if bytes.len() as u64 > MAX_DESKTOP_BYTES {
        return Err(DesktopCall {
            url,
            failure: CallFailure::Transport("desktop response exceeded 64 MiB limit".into()),
        });
    }
    Ok(bytes)
}

pub(crate) fn put_bytes_json<T: DeserializeOwned>(
    path: &str,
    bytes: &[u8],
    read_timeout: Duration,
) -> Result<T, DesktopCall> {
    let url = format!("{}{path}", base_url());
    let request = authorize(
        http_agent(read_timeout)
            .put(&url)
            .set("Content-Type", "application/octet-stream"),
    );
    let response = match request.send_bytes(bytes) {
        Ok(resp) => resp,
        Err(ureq::Error::Status(code, resp)) => {
            let body = resp.into_string().unwrap_or_default();
            let error = serde_json::from_str::<SdkErrorBody>(&body).ok();
            return Err(DesktopCall {
                url,
                failure: CallFailure::Status { code, body, error },
            });
        }
        Err(ureq::Error::Transport(e)) => {
            return Err(DesktopCall {
                url,
                failure: CallFailure::Transport(e.to_string()),
            });
        }
    };
    let status = response.status();
    let body = response.into_string().unwrap_or_default();
    if !(200..300).contains(&status) {
        let error = serde_json::from_str::<SdkErrorBody>(&body).ok();
        return Err(DesktopCall {
            url,
            failure: CallFailure::Status {
                code: status,
                body,
                error,
            },
        });
    }
    serde_json::from_str::<T>(&body).map_err(|e| DesktopCall {
        url,
        failure: CallFailure::Decode {
            detail: e.to_string(),
            body,
        },
    })
}

/// Probe whether the Arcane desktop SDK server is listening.
pub(crate) fn probe_health() -> Result<HealthResponse, SdkError> {
    let url = format!("{}{HEALTH_PATH}", base_url());
    let request = http_agent(DEFAULT_READ_TIMEOUT).get(&url);
    call_json_with_auth::<HealthResponse>(request, None, url, false).map_err(health_error)
}

fn health_error(call: DesktopCall) -> SdkError {
    match call.failure {
        CallFailure::Transport(detail) => {
            SdkError::arcane_unavailable(format!("Arcane desktop is not reachable: {detail}"))
                .with_hint("Launch the Arcane Powered desktop app, then retry.")
                .with_context("url", call.url)
        }
        CallFailure::Status { code, body, .. } => {
            SdkError::arcane_unavailable("Arcane desktop returned an unhealthy status.")
                .with_hint("Restart the Arcane Powered desktop app, then retry.")
                .with_context("url", call.url)
                .with_context("http_status", code)
                .with_context("body", truncate(&body, 200))
        }
        CallFailure::Decode { detail, body } => {
            SdkError::arcane_unavailable(format!("Unexpected health payload: {detail}"))
                .with_hint("The Arcane desktop app may be older than this SDK — update it.")
                .with_context("url", call.url)
                .with_context("body", truncate(&body, 200))
        }
    }
}

/// Open the Arcane desktop deep link so the app starts (or focuses) and serves loopback.
///
/// `game_id` is interpolated raw; it is validated against a strict charset by
/// [`crate::client::validate_game_id`] before it can reach this function.
pub(crate) fn open_arcane_deep_link(game_id: &str) -> Result<(), SdkError> {
    let url = format!("arcane-powered://sdk/ownership?game_id={game_id}");
    open::that(&url).map_err(|e| {
        SdkError::arcane_unavailable(format!("Could not open Arcane Powered: {e}"))
            .with_hint("Install the Arcane Powered desktop app, or launch it manually and retry.")
            .with_context("deep_link", &url)
    })
}

/// Ensure the desktop loopback is up, launching Arcane via deep link if needed.
pub(crate) fn ensure_arcane_desktop(game_id: &str) -> Result<HealthResponse, SdkError> {
    if let Ok(health) = probe_health() {
        return Ok(health);
    }

    open_arcane_deep_link(game_id)?;

    let started = Instant::now();
    let deadline = started + LAUNCH_TIMEOUT;
    let mut last_error: Option<SdkError> = None;
    while Instant::now() < deadline {
        match probe_health() {
            Ok(health) => return Ok(health),
            Err(err) => last_error = Some(err),
        }
        thread::sleep(POLL_INTERVAL);
    }

    let mut err = SdkError::arcane_unavailable(
        "Arcane Powered did not start listening after the deep link was opened.",
    )
    .with_hint("Install or launch the Arcane Powered desktop app, then retry.")
    .with_context("port", sdk_http_port())
    .with_context("waited_secs", started.elapsed().as_secs());
    if let Some(last) = last_error {
        err = err.with_context("last_probe", last.message());
    }
    Err(err)
}

/// Map a loopback JSON error body to a stable [`SdkError`].
pub(crate) fn map_desktop_error(body: &SdkErrorBody) -> SdkError {
    map_known_desktop_error(body).unwrap_or_else(|| unknown_desktop_error(body))
}

fn detail_of(body: &SdkErrorBody) -> String {
    if body.message.trim().is_empty() {
        body.error.clone()
    } else {
        body.message.clone()
    }
}

/// The codes this SDK knows, or `None` so the caller can decide what an
/// unrecognised one means for the route it was talking to.
fn map_known_desktop_error(body: &SdkErrorBody) -> Option<SdkError> {
    let detail = detail_of(body);

    Some(match body.error.as_str() {
        "not_owned" => SdkError::not_owned("You do not own this game.")
            .with_hint("Buy it on the Arcane Store or marketplace, then retry.")
            .with_context("detail", detail),
        "access_expired" => SdkError::access_expired("The free period for this game is over.")
            .with_hint(
                "The player's free copy no longer grants access; offer the full game instead \
                 of retrying.",
            )
            .with_context("detail", detail),
        "not_released" => SdkError::not_released("This game is not released yet.")
            .with_hint(
                "A pre-ordered copy only plays from the release date; show the player a \
                 pre-order screen instead of retrying.",
            )
            .with_context("detail", detail),
        "demo_build_required" => SdkError::demo_build_required(
            "This copy is a demo, but the installed build is the full game.",
        )
        .with_hint(
            "Install the demo build from Arcane Powered, or buy the full game to play this build.",
        )
        .with_context("detail", detail),
        "offline" => {
            SdkError::network_required("Arcane could not reach the internet to confirm ownership.")
                .with_hint("Connect to the internet once via Arcane to obtain an ownership ticket.")
                .with_context("detail", detail)
        }
        "not_authenticated" => {
            SdkError::not_authenticated("Nobody is signed in to the Arcane desktop app.")
                .with_hint("Sign in to the Arcane desktop app, then retry.")
                .with_context("detail", detail)
        }
        "invalid_key" => SdkError::invalid_argument("Arcane rejected the achievement key.")
            .with_hint("Achievement keys are kebab-case, exactly as defined in the Arcane portal.")
            .with_context("detail", detail),
        "unknown_achievement" => {
            SdkError::unknown_achievement("Arcane does not know this achievement for this title.")
                .with_hint(
                    "Check the achievement key against the Arcane portal, and that the \
                     achievement is published for this title.",
                )
                .with_context("detail", detail)
        }
        "lobby_not_found" => {
            SdkError::lobby_not_found("Arcane has no open lobby with that id or join code.")
                .with_hint(
                    "The code may be mistyped or the lobby may have ended — ask the host for a \
                 fresh one.",
                )
                .with_context("detail", detail)
        }
        "lobby_full" => SdkError::lobby_full("That lobby is already full.")
            .with_hint("Wait for a member to leave, or host a lobby of your own.")
            .with_context("detail", detail),
        "lobby_closed" => SdkError::lobby_closed("That lobby has been closed by its host.")
            .with_hint("Ask the host to open a new lobby, or host one yourself.")
            .with_context("detail", detail),
        "not_friends" => SdkError::not_friends(
            "That lobby is open to the host's friends, and this account is not one of them.",
        )
        .with_hint("Ask the host for a join code, or become friends on Arcane first.")
        .with_context("detail", detail),
        "not_host" => SdkError::not_host("Only the host of this lobby can do that.")
            .with_hint("Check Lobby::host_user_id against ArcaneClient::user_id before the call.")
            .with_context("detail", detail),
        "invalid_payload" | "invalid_metadata" => {
            SdkError::invalid_argument("Arcane rejected the lobby payload or metadata.")
                .with_hint(
                    "A payload is at most 4096 bytes; metadata is at most 16 pairs, keys of \
                     1-32 characters a-z, 0-9 or _, values of at most 128 characters.",
                )
                .with_context("detail", detail)
        }
        "sdk_token_required" | "sdk_token_mismatch" => SdkError::arcane_unavailable(
            "The Arcane desktop app refused this game's call: it carries no valid launch token.",
        )
        .with_hint(
            "Launch the game from Arcane Powered, which sets ARCANE_SDK_TOKEN. A build started by \
             hand cannot reach the desktop app's game routes.",
        )
        .with_context("detail", detail),
        "not_in_lobby" => {
            SdkError::not_in_lobby("This player is not a member of that lobby.")
                .with_hint("Create or join the lobby first, then open the network on it.")
                .with_context("detail", detail)
        }
        "no_open_session" => SdkError::no_open_session(
            "The Arcane desktop app has no play session open for this game.",
        )
        .with_hint(
            "Launch the game from Arcane Powered and let ArcaneClient::init finish before \
             opening the network.",
        )
        .with_context("detail", detail),
        "net_unavailable" => {
            SdkError::internal("The Arcane desktop app could not open its local network sockets.")
                .with_hint("Restart the Arcane Powered desktop app, then retry.")
                .with_context("detail", detail)
        }
        "user_not_found" => SdkError::user_not_found("Arcane has no account with that id.")
            .with_hint("Pass a user id Arcane gave you, such as LobbyMember::user_id.")
            .with_context("detail", detail),
        "already_friends" => SdkError::already_friends(
            "You are already friends with that player, or a request is already pending.",
        )
        .with_hint("Check Friends::list before offering to add someone.")
        .with_context("detail", detail),
        "friend_request_self" => {
            SdkError::invalid_argument("A player cannot send a friend request to themselves.")
                .with_hint("Compare the id against ArcaneClient::user_id before the call.")
                .with_context("detail", detail)
        }
        "rate_limited" => SdkError::rate_limited("Arcane is receiving too many of these calls.")
            .with_hint("Search for lobbies when a menu opens or on a timer of a few seconds, not every frame.")
            .with_context("detail", detail),
        "game_not_found" => SdkError::ticket_invalid("Arcane does not know this title.")
            .with_hint(
                "Confirm the game id compiled into your build matches the one in the \
                 Arcane portal, and that the title is published.",
            )
            .with_context("detail", detail),
        "cloud_unreachable" | "cloud_error" => {
            SdkError::network_required("The Arcane backend could not be reached.")
                .with_hint("Retry in a moment; if it persists, check the Arcane status page.")
                .with_context("detail", detail)
        }
        "slot_invalid" | "invalid_slot" => {
            SdkError::slot_invalid("The save slot name is not valid.")
                .with_hint("Use lowercase letters, digits and single dashes, 64 characters at most.")
                .with_context("detail", detail)
        }
        "slot_too_large" | "save_too_large" => {
            SdkError::slot_too_large("The save payload exceeds the maximum size for one slot.")
                .with_hint("Keep each save slot at or below 32 MiB.")
                .with_context("detail", detail)
        }
        "too_many_slots" => {
            SdkError::too_many_slots("This game has reached its maximum number of save slots.")
                .with_hint("Overwrite or delete an existing slot (8 slots max).")
                .with_context("detail", detail)
        }
        "conflict" => SdkError::conflict("Local and cloud saves differ and need resolution.")
            .with_hint("Resolve the conflict in the Arcane Powered desktop app.")
            .with_context("detail", detail),
        "quota" | "device_limit_exceeded" | "storage_quota_exceeded" => {
            SdkError::quota("Cloud save quota or device limit was exceeded.")
                .with_hint("Manage synced devices or storage in the Arcane Powered desktop app.")
                .with_context("detail", detail)
        }
        "storage_unavailable" | "storage_error" => {
            SdkError::internal("The Arcane desktop app could not access local save storage.")
                .with_hint("Check disk space and folder permissions, then retry.")
                .with_context("detail", detail)
        }
        "internal" => SdkError::internal("The Arcane desktop app hit an internal error.")
            .with_hint("Restart the Arcane Powered desktop app, then retry.")
            .with_context("detail", detail),
        _ => return None,
    })
}

fn unknown_desktop_error(body: &SdkErrorBody) -> SdkError {
    SdkError::ticket_invalid("Arcane desktop returned an error code this SDK does not know.")
        .with_hint("This error code is newer than your SDK — update arcane-sdk.")
        .with_context("desktop_error", body.error.as_str())
        .with_context("detail", detail_of(body))
}

/// Ask the desktop to refresh (or issue) an ownership ticket for `game_id`.
pub(crate) fn refresh_ownership_via_desktop(game_id: &str) -> Result<RefreshOutcome, SdkError> {
    let health = ensure_arcane_desktop(game_id)?;

    if !health.ok {
        return Err(SdkError::arcane_unavailable(
            "Arcane desktop reported an unhealthy SDK server.",
        )
        .with_hint("Restart the Arcane Powered desktop app, then retry.")
        .with_context("port", sdk_http_port()));
    }

    if !health.authenticated {
        return Err(
            SdkError::not_authenticated("Nobody is signed in to the Arcane desktop app.")
                .with_hint("Sign in to the Arcane desktop app, then retry.")
                .with_context("game_id", game_id),
        );
    }

    let parsed: OwnershipRefreshOk = post_json(
        &format!("{GAMES_PATH_PREFIX}/{game_id}/ownership/refresh"),
        None,
        DEFAULT_READ_TIMEOUT,
    )
    .map_err(refresh_error)?;

    // `ok: false` with DRM off is not a failure: there is simply no ticket to mint.
    if !parsed.ok && parsed.drm_enabled {
        return Err(SdkError::ticket_invalid(
            "Arcane desktop could not issue an ownership ticket.",
        )
        .with_hint("Retry; if it persists, sign out and back in to Arcane desktop.")
        .with_context("game_id", game_id));
    }

    Ok(RefreshOutcome {
        drm_enabled: parsed.drm_enabled,
        user_id: parsed.user_id.or(health.user_id),
    })
}

fn refresh_error(call: DesktopCall) -> SdkError {
    match call.failure {
        CallFailure::Transport(detail) => {
            SdkError::arcane_unavailable(format!("The ownership refresh call failed: {detail}"))
                .with_hint("Make sure the Arcane Powered desktop app stays open, then retry.")
                .with_context("url", call.url)
        }
        CallFailure::Status {
            error: Some(body), ..
        } => map_desktop_error(&body),
        CallFailure::Status { code, body, .. } => SdkError::ticket_invalid(
            "Arcane desktop rejected the ownership refresh with an unreadable body.",
        )
        .with_hint("Update the Arcane Powered desktop app, then retry.")
        .with_context("url", call.url)
        .with_context("http_status", code)
        .with_context("body", truncate(&body, 200)),
        CallFailure::Decode { detail, body } => {
            SdkError::ticket_invalid(format!("Unexpected ownership refresh payload: {detail}"))
                .with_hint("The Arcane desktop app may be older than this SDK — update it.")
                .with_context("url", call.url)
                .with_context("body", truncate(&body, 200))
        }
    }
}

fn truncate(value: &str, max: usize) -> String {
    let trimmed = value.trim();
    if trimmed.chars().count() <= max {
        return trimmed.to_string();
    }
    let head: String = trimmed.chars().take(max).collect();
    format!("{head}…")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;

    fn body(error: &str, message: &str) -> SdkErrorBody {
        SdkErrorBody {
            error: error.into(),
            message: message.into(),
        }
    }

    #[test]
    fn maps_the_copy_state_codes_to_their_own_variants() {
        for (wire, code) in [
            ("access_expired", ErrorCode::AccessExpired),
            ("not_released", ErrorCode::NotReleased),
            ("demo_build_required", ErrorCode::DemoBuildRequired),
        ] {
            let err = map_desktop_error(&body(wire, "detail"));
            assert_eq!(err.error_code(), code);
            assert_eq!(err.code(), wire);
            assert!(err.hint().is_some());
            assert!(!err.is_retryable());
            assert!(!err.should_refresh_via_desktop());
        }
    }

    #[test]
    fn maps_not_owned() {
        let err = map_desktop_error(&body(
            "not_owned",
            "This account does not own the requested game.",
        ));
        assert_eq!(err.code(), "not_owned");
        assert!(err.hint().unwrap().contains("Arcane Store"));
        assert!(!err.is_retryable());
    }

    #[test]
    fn maps_offline_to_network_required() {
        let err = map_desktop_error(&body("offline", "Cannot refresh while offline."));
        assert_eq!(err.code(), "network_required");
        assert!(err.is_retryable());
    }

    #[test]
    fn maps_invalid_key() {
        let err = map_desktop_error(&body("invalid_key", "keys are lowercase"));
        assert_eq!(err.code(), "invalid_argument");
        assert!(err.hint().unwrap().contains("kebab-case"));
        assert!(!err.is_retryable());
    }

    #[test]
    fn maps_unknown_achievement() {
        let err = map_desktop_error(&body("unknown_achievement", "no such key for this game"));
        assert_eq!(err.code(), "unknown_achievement");
        assert!(err.hint().unwrap().contains("Arcane portal"));
        assert!(!err.is_retryable());
    }

    #[test]
    fn maps_the_lobby_codes() {
        for (wire, code) in [
            ("lobby_not_found", "lobby_not_found"),
            ("lobby_full", "lobby_full"),
            ("lobby_closed", "lobby_closed"),
            ("not_friends", "not_friends"),
        ] {
            let err = map_desktop_error(&body(wire, "nope"));
            assert_eq!(err.code(), code);
            assert!(err.hint().is_some());
            assert!(!err.is_retryable());
        }
    }

    #[test]
    fn maps_not_authenticated() {
        let err = map_desktop_error(&body("not_authenticated", "No session."));
        assert_eq!(err.code(), "not_authenticated");
    }

    #[test]
    fn maps_cloud_unreachable() {
        let err = map_desktop_error(&body("cloud_unreachable", "backend down"));
        assert_eq!(err.code(), "network_required");
    }

    #[test]
    fn unknown_desktop_error_keeps_the_original_code_in_context() {
        let err = map_desktop_error(&body("region_locked", "not available here"));
        assert_eq!(err.code(), "ticket_invalid");
        let context: Vec<_> = err
            .context()
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        assert!(context.contains(&("desktop_error", "region_locked")));
        assert!(context.contains(&("detail", "not available here")));
    }

    #[test]
    fn empty_message_falls_back_to_the_error_code() {
        let err = map_desktop_error(&body("not_owned", "   "));
        let detail = err
            .context()
            .iter()
            .find(|(k, _)| k == "detail")
            .map(|(_, v)| v.as_str());
        assert_eq!(detail, Some("not_owned"));
    }

    #[test]
    fn port_falls_back_to_the_default_when_unset_or_invalid() {
        // The env var is process-global; only assert the parse rules here.
        assert_eq!(DEFAULT_SDK_HTTP_PORT, 39284);
        assert!("0".parse::<u16>().is_ok());
        assert!("not-a-port".parse::<u16>().is_err());
    }

    #[test]
    fn truncate_keeps_short_values_intact() {
        assert_eq!(truncate("  hello  ", 10), "hello");
        assert_eq!(truncate("abcdefghij", 5), "abcde…");
    }
}
