//! DRM data root, session lookup and ticket resolution.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::device::CachedTicketFile;
use crate::error::SdkError;

/// Tests and QA only.
pub(crate) const DRM_ROOT_ENV: &str = "ARCANE_DRM_ROOT";

pub(crate) const GAME_ID_ENV: &str = "ARCANE_GAME_ID";

pub(crate) const USER_ID_ENV: &str = "ARCANE_USER_ID";

const MAX_USER_ID_LEN: usize = 256;

/// Ids name directories: this charset blocks path traversal.
fn account_id_ok(user_id: &str) -> bool {
    !user_id.is_empty()
        && user_id.len() <= MAX_USER_ID_LEN
        && user_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
}

pub(crate) fn launch_game_id() -> Result<String, SdkError> {
    let raw = env::var(GAME_ID_ENV).unwrap_or_default();
    let game_id = raw.trim();
    if game_id.is_empty() {
        return Err(SdkError::missing_game_id(
            "The game was not started by Arcane Powered, and ARCANE_GAME_ID is not set.",
        )
        .with_hint(
            "Launch the game from the Arcane desktop app. For local development, set \
             ARCANE_GAME_ID to your title's game id — see Local development.",
        )
        .with_context("env", GAME_ID_ENV));
    }
    crate::client::validate_game_id(game_id)?;
    Ok(game_id.to_string())
}

/// Only selects a ticket file, never proof: a malformed value is ignored.
pub(crate) fn launch_user_id() -> Option<String> {
    let raw = env::var(USER_ID_ENV).ok()?;
    let user_id = raw.trim();
    account_id_ok(user_id).then(|| user_id.to_string())
}

pub(crate) fn drm_data_root() -> Result<PathBuf, SdkError> {
    #[cfg(feature = "dev-overrides")]
    if let Some(raw) = env::var_os(DRM_ROOT_ENV) {
        if !raw.is_empty() {
            return Ok(PathBuf::from(raw));
        }
    }
    let base = dirs::data_dir().ok_or_else(|| {
        SdkError::internal("Could not resolve the OS application data directory.")
            .with_hint(format!(
                "Set {DRM_ROOT_ENV} to an explicit directory if this platform has no standard app-data path."
            ))
    })?;
    Ok(base.join("Arcane Powered").join("drm"))
}

pub(crate) fn device_file_path(user_id: &str) -> Result<PathBuf, SdkError> {
    if !account_id_ok(user_id) {
        return Err(SdkError::device_mismatch(
            "The cached ticket names an account id that cannot be a directory name.",
        )
        .with_hint("Delete the ticket and let Arcane desktop mint a fresh one.")
        .with_context("user_id", user_id));
    }
    Ok(drm_data_root()?
        .join("device")
        .join(format!("{user_id}.json")))
}

pub(crate) fn jwks_path() -> Result<PathBuf, SdkError> {
    Ok(drm_data_root()?.join("jwks.json"))
}

pub(crate) fn session_path() -> Result<PathBuf, SdkError> {
    Ok(drm_data_root()?.join("session.json"))
}

pub(crate) fn tickets_root() -> Result<PathBuf, SdkError> {
    Ok(drm_data_root()?.join("tickets"))
}

pub(crate) fn ticket_path(user_id: &str, game_id: &str) -> Result<PathBuf, SdkError> {
    if !account_id_ok(user_id) {
        return Err(SdkError::ticket_invalid(
            "The account id cannot be used as a ticket directory name.",
        )
        .with_hint("Delete the session/ticket cache and sign in again via Arcane desktop.")
        .with_context("user_id", user_id));
    }
    Ok(tickets_root()?
        .join(user_id)
        .join(format!("{game_id}.ticket")))
}

#[derive(Debug, Deserialize)]
struct SessionFile {
    #[serde(default)]
    user_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SessionState {
    SignedIn(String),
    SignedOut,
    /// No usable `session.json`.
    Unknown,
}

pub(crate) fn load_session() -> SessionState {
    let Ok(path) = session_path() else {
        return SessionState::Unknown;
    };
    let Ok(raw) = fs::read_to_string(&path) else {
        return SessionState::Unknown;
    };
    let Ok(session) = serde_json::from_str::<SessionFile>(&raw) else {
        return SessionState::Unknown;
    };
    match session.user_id {
        Some(user_id) => {
            let trimmed = user_id.trim();
            if trimmed.is_empty() {
                SessionState::SignedOut
            } else if account_id_ok(trimmed) {
                SessionState::SignedIn(trimmed.to_string())
            } else {
                SessionState::Unknown
            }
        }
        None => SessionState::SignedOut,
    }
}

/// `account` comes from the lookup, never from the file's content.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedTicket {
    pub file: CachedTicketFile,
    pub path: PathBuf,
    pub account: String,
}

fn read_ticket_at(path: &Path, account: &str) -> Result<ResolvedTicket, SdkError> {
    let raw = fs::read_to_string(path).map_err(|e| {
        SdkError::internal(format!("Could not read the cached ownership ticket: {e}"))
            .with_hint("Check read permissions on the Arcane DRM directory.")
            .with_context("path", path.display())
    })?;
    let file: CachedTicketFile = serde_json::from_str(&raw).map_err(|e| {
        SdkError::ticket_invalid(format!("The cached ownership ticket file is corrupt: {e}"))
            .with_hint("Delete the file and let Arcane desktop mint a fresh ticket.")
            .with_context("path", path.display())
    })?;
    Ok(ResolvedTicket {
        file,
        path: path.to_path_buf(),
        account: account.to_string(),
    })
}

/// Order: `ARCANE_USER_ID`, then `session.json`, then a scan only if there is no session.
/// No fallback from a named account: another account's ticket must never satisfy it.
pub(crate) fn resolve_ticket(game_id: &str) -> Result<ResolvedTicket, SdkError> {
    if let Some(user_id) = launch_user_id() {
        return ticket_of_account(&user_id, game_id, Some(USER_ID_ENV));
    }
    match load_session() {
        SessionState::SignedIn(user_id) => ticket_of_account(&user_id, game_id, None),
        SessionState::SignedOut => Err(SdkError::not_authenticated(
            "Nobody is signed in to Arcane on this machine.",
        )
        .with_hint("Sign in to the Arcane desktop app, then retry.")
        .with_context("game_id", game_id)
        .with_context(
            "session_path",
            session_path()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| "<unresolved>".into()),
        )),
        SessionState::Unknown => resolve_ticket_by_scan(game_id),
    }
}

fn ticket_of_account(
    user_id: &str,
    game_id: &str,
    source: Option<&str>,
) -> Result<ResolvedTicket, SdkError> {
    let path = ticket_path(user_id, game_id)?;
    if !path.exists() {
        let mut err = SdkError::ticket_missing(
            "No ownership ticket is cached for this title on the signed-in account.",
        )
        .with_hint(
            "Open the Arcane desktop app once while online so it can mint a ticket \
             for this account.",
        )
        .with_context("game_id", game_id)
        .with_context("user_id", user_id)
        .with_context("expected_path", path.display());
        if let Some(source) = source {
            err = err.with_context("source", source);
        }
        return Err(err);
    }
    read_ticket_at(&path, user_id)
}

/// For desktop builds that do not write `session.json`.
fn resolve_ticket_by_scan(game_id: &str) -> Result<ResolvedTicket, SdkError> {
    let root = tickets_root()?;
    if !root.exists() {
        return Err(
            SdkError::ticket_missing("No ownership tickets are cached on this machine.")
                .with_hint("Sign in to the Arcane desktop app once while online, then retry.")
                .with_context("game_id", game_id)
                .with_context("tickets_root", root.display()),
        );
    }

    let entries = fs::read_dir(&root).map_err(|e| {
        SdkError::internal(format!("Could not list cached ownership tickets: {e}"))
            .with_hint("Check read permissions on the Arcane DRM directory.")
            .with_context("tickets_root", root.display())
    })?;

    let mut matches: Vec<(PathBuf, String)> = Vec::new();
    for entry in entries.flatten() {
        let account = entry.file_name().to_string_lossy().into_owned();
        if !account_id_ok(&account) {
            continue;
        }
        let candidate = entry.path().join(format!("{game_id}.ticket"));
        if candidate.exists() {
            matches.push((candidate, account));
        }
    }

    match matches.len() {
        0 => Err(SdkError::ticket_missing(format!(
            "No ownership ticket is cached for `{game_id}`."
        ))
        .with_hint("Open the Arcane desktop app once while online, then retry.")
        .with_context("game_id", game_id)
        .with_context("tickets_root", root.display())),
        1 => read_ticket_at(&matches[0].0, &matches[0].1),
        n => Err(SdkError::ambiguous_session(format!(
            "{n} accounts hold a ticket for this title on this machine, and Arcane has not \
             recorded which one is signed in."
        ))
        .with_hint(
            "Open the Arcane desktop app once so it records the active session, then retry. \
             This needs an Arcane build that writes session.json.",
        )
        .with_context("game_id", game_id)
        .with_context("tickets_root", root.display())
        .with_context("candidates", n)),
    }
}
