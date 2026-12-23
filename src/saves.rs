//! Cloud-synced save slots via the Arcane Powered desktop app.
//!
//! Games never talk to the cloud or object storage directly. Every call goes to
//! the local Arcane desktop loopback server, which stores slots atomically in a
//! per-user, per-game folder (`<data_dir>/Arcane Powered/game-saves/<user>/<game>/`)
//! and synchronises them in the background.
//!
//! Limits for installed games:
//! - Slot names: strict kebab-case (`a-z`, `0-9`, single `-`), 64 chars max.
//! - Payload size: 32 MiB max per slot.
//! - Slot count: 8 slots max per game.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::desktop::{
    delete_json, get_bytes, get_json, map_desktop_error, offline_only, post_json, put_bytes_json,
    CallFailure, DesktopCall, GAMES_PATH_PREFIX, OFFLINE_ONLY_ENV,
};
use crate::error::SdkError;

/// Maximum length of a save slot name, in bytes.
pub const MAX_SAVE_SLOT_LEN: usize = 64;

/// Maximum payload size of a single save slot (32 MiB).
pub const MAX_SAVE_SLOT_BYTES: usize = 32 * 1024 * 1024;

/// Maximum number of save slots per game.
pub const MAX_SAVE_SLOTS: usize = 8;

const CALL_TIMEOUT: Duration = Duration::from_secs(10);
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(30);

/// Metadata for a single save slot stored by Arcane Powered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveSlot {
    /// Strict kebab-case slot identifier (e.g. `"slot-1"`, `"autosave"`).
    pub slot: String,
    /// Size of the stored payload, in bytes.
    pub size_bytes: u64,
    /// ISO-8601 UTC timestamp of the last modification, if available.
    pub updated_at: Option<String>,
}

/// High-level cloud sync state for this game's saves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveSyncState {
    /// Local slots are in sync with the cloud (or no backup has been needed yet).
    Synced,
    /// A cloud upload or download is currently running.
    Syncing,
    /// Local and cloud saves diverged and need player resolution in the launcher.
    Conflict,
    /// Cloud saves are offline or disabled; local slots still work.
    Offline,
    /// Cloud save storage quota or device limit was exceeded.
    Quota,
}

impl SaveSyncState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Synced => "synced",
            Self::Syncing => "syncing",
            Self::Conflict => "conflict",
            Self::Offline => "offline",
            Self::Quota => "quota",
        }
    }
}

/// Result of [`Saves::status`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveStatus {
    pub status: SaveSyncState,
    pub cloud_enabled: bool,
    pub message: Option<String>,
}

/// Result of [`Saves::flush`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveFlush {
    pub queued: bool,
    pub status: SaveSyncState,
    pub cloud_enabled: bool,
}

/// Validate a save slot identifier (strict kebab-case, 1..=64 ASCII chars).
pub fn validate_slot(slot: &str) -> Result<(), SdkError> {
    if slot.is_empty()
        || slot.len() > MAX_SAVE_SLOT_LEN
        || slot.starts_with('-')
        || slot.ends_with('-')
        || slot.contains("--")
        || !slot
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(SdkError::slot_invalid(
            "The save slot name is not valid.",
        )
        .with_hint(
            "Use lowercase ASCII letters, digits and single dashes (1 to 64 characters), \
             for example `slot-1` or `autosave`.",
        )
        .with_context("slot", slot));
    }
    if matches!(slot, "status" | "flush") {
        return Err(SdkError::slot_invalid(
            "That save slot name is reserved by the SDK.",
        )
        .with_hint("Choose another slot name besides `status` or `flush`.")
        .with_context("slot", slot));
    }
    Ok(())
}

/// Handle returned by [`crate::ArcaneClient::saves`].
#[derive(Debug, Clone, Copy)]
pub struct Saves<'a> {
    game_id: &'a str,
    disconnected: Option<&'a SdkError>,
}

#[derive(Deserialize)]
struct ListSavesWire {
    slots: Vec<SaveSlot>,
}

#[derive(Deserialize)]
struct DeleteSaveWire {
    deleted: bool,
}

impl<'a> Saves<'a> {
    pub(crate) fn new(game_id: &'a str) -> Self {
        Self {
            game_id,
            disconnected: None,
        }
    }

    pub(crate) fn disconnected_by(mut self, reason: Option<&'a SdkError>) -> Self {
        self.disconnected = reason;
        self
    }

    fn guard_disconnected(&self) -> Result<(), SdkError> {
        match self.disconnected {
            Some(reason) => Err(SdkError::disconnected(reason)),
            None => Ok(()),
        }
    }

    /// List all existing save slots for this game.
    pub fn list(&self) -> Result<Vec<SaveSlot>, SdkError> {
        self.guard_disconnected()?;
        if offline_only() {
            return Err(offline_only_error());
        }
        let path = format!("{GAMES_PATH_PREFIX}/{}/saves", self.game_id);
        let wire: ListSavesWire = get_json(&path, CALL_TIMEOUT).map_err(saves_call_error)?;
        Ok(wire.slots)
    }

    /// Read the raw bytes of a save slot. Returns `Ok(None)` if the slot does
    /// not exist yet.
    pub fn read(&self, slot: &str) -> Result<Option<Vec<u8>>, SdkError> {
        validate_slot(slot)?;
        self.guard_disconnected()?;
        if offline_only() {
            return Err(offline_only_error());
        }
        let path = format!("{GAMES_PATH_PREFIX}/{}/saves/{slot}", self.game_id);
        match get_bytes(&path, TRANSFER_TIMEOUT) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(DesktopCall {
                failure: CallFailure::Status { code: 404, error: Some(ref body), .. },
                ..
            }) if body.error == "slot_not_found" => Ok(None),
            Err(call) => Err(saves_call_error(call)),
        }
    }

    /// Atomically write bytes to a save slot (at most 32 MiB, 8 slots max).
    pub fn write(&self, slot: &str, data: &[u8]) -> Result<SaveSlot, SdkError> {
        validate_slot(slot)?;
        if data.len() > MAX_SAVE_SLOT_BYTES {
            return Err(SdkError::slot_too_large(
                "The save payload exceeds the 32 MiB limit for a single slot.",
            )
            .with_hint("Compress or split your save data so each slot stays under 32 MiB.")
            .with_context("size_bytes", data.len())
            .with_context("max_bytes", MAX_SAVE_SLOT_BYTES));
        }
        self.guard_disconnected()?;
        if offline_only() {
            return Err(offline_only_error());
        }
        let path = format!("{GAMES_PATH_PREFIX}/{}/saves/{slot}", self.game_id);
        put_bytes_json(&path, data, TRANSFER_TIMEOUT).map_err(saves_call_error)
    }

    /// Delete a save slot. Returns `Ok(true)` if a slot was removed, or
    /// `Ok(false)` if it did not exist.
    pub fn delete(&self, slot: &str) -> Result<bool, SdkError> {
        validate_slot(slot)?;
        self.guard_disconnected()?;
        if offline_only() {
            return Err(offline_only_error());
        }
        let path = format!("{GAMES_PATH_PREFIX}/{}/saves/{slot}", self.game_id);
        let wire: DeleteSaveWire = delete_json(&path, CALL_TIMEOUT).map_err(saves_call_error)?;
        Ok(wire.deleted)
    }

    /// Query the current cloud-save sync status for this game.
    pub fn status(&self) -> Result<SaveStatus, SdkError> {
        self.guard_disconnected()?;
        if offline_only() {
            return Ok(SaveStatus {
                status: SaveSyncState::Offline,
                cloud_enabled: false,
                message: Some("ARCANE_OFFLINE_ONLY is set.".to_string()),
            });
        }
        let path = format!("{GAMES_PATH_PREFIX}/{}/saves/status", self.game_id);
        get_json(&path, CALL_TIMEOUT).map_err(saves_call_error)
    }

    /// Ask the Arcane desktop app to immediately check and upload any local
    /// save changes to the cloud.
    pub fn flush(&self) -> Result<SaveFlush, SdkError> {
        self.guard_disconnected()?;
        if offline_only() {
            return Err(offline_only_error());
        }
        let path = format!("{GAMES_PATH_PREFIX}/{}/saves/flush", self.game_id);
        post_json(&path, Some(json!({})), CALL_TIMEOUT).map_err(saves_call_error)
    }
}

fn offline_only_error() -> SdkError {
    SdkError::offline("Save calls are disabled while ARCANE_OFFLINE_ONLY is set.")
        .with_hint(format!(
            "Unset {OFFLINE_ONLY_ENV} so the SDK can talk to the Arcane desktop app."
        ))
}

fn saves_call_error(call: DesktopCall) -> SdkError {
    match call.failure {
        CallFailure::Transport(detail) => SdkError::arcane_unavailable(format!(
            "Could not reach the Arcane desktop app for saves: {detail}"
        ))
        .with_hint("Make sure the Arcane Powered desktop app is running.")
        .with_context("url", call.url),
        CallFailure::Status {
            code: 404,
            error: None,
            ..
        } => SdkError::feature_unavailable(
            "This version of the Arcane Powered desktop app does not support SDK cloud saves yet.",
        )
        .with_hint("Update the Arcane Powered desktop app to the latest version.")
        .with_context("url", call.url),
        CallFailure::Status {
            error: Some(body), ..
        } => map_desktop_error(&body),
        CallFailure::Status { code, body, .. } => {
            SdkError::internal("Arcane desktop returned an unexpected response for saves.")
                .with_context("url", call.url)
                .with_context("http_status", code)
                .with_context("body", body)
        }
        CallFailure::Decode { detail, .. } => {
            SdkError::internal(format!("Could not decode save response from Arcane desktop: {detail}"))
                .with_context("url", call.url)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_kebab_case_slot_names() {
        assert!(validate_slot("slot-1").is_ok());
        assert!(validate_slot("autosave").is_ok());
        assert!(validate_slot(&"a".repeat(MAX_SAVE_SLOT_LEN)).is_ok());

        for bad in [
            "",
            "-a",
            "a-",
            "a--b",
            "Slot1",
            "../x",
            "a/b",
            "a\\b",
            "a.b",
            "status",
            "flush",
            &"a".repeat(MAX_SAVE_SLOT_LEN + 1),
        ] {
            let err = validate_slot(bad).unwrap_err();
            assert_eq!(err.code(), "slot_invalid", "slot={bad}");
        }
    }

    #[test]
    fn rejects_oversized_payload_before_network() {
        let saves = Saves::new("game-1");
        let huge = vec![0u8; MAX_SAVE_SLOT_BYTES + 1];
        let err = saves.write("slot-1", &huge).unwrap_err();
        assert_eq!(err.code(), "slot_too_large");
    }
}
