use std::sync::Arc;

use crate::achievements::{AchievementCache, Achievements};
use crate::desktop::{
    offline_only, refresh_ownership_via_desktop, refresh_ownership_via_running_desktop,
    OFFLINE_ONLY_ENV,
};
use crate::device::now_unix;
use crate::error::{OwnershipStatus, SdkError};
use crate::friends::{Friends, FriendsState};
use crate::net::{Net, NetState};
use crate::p2p::{P2p, P2pState};
use crate::proof::{self, Proof};
use crate::session::{Session, SessionSnapshot, TrackingState};
use crate::ticket::{check_ownership_offline, OwnershipCheck};

/// Longest game id accepted, in bytes.
pub const MAX_GAME_ID_LEN: usize = 256;

/// The charset keeps the id safe in paths, the loopback URL and the deep link.
pub(crate) fn validate_game_id(game_id: &str) -> Result<(), SdkError> {
    if game_id.is_empty() {
        return Err(SdkError::invalid_game_id("The game id is empty.")
            .with_hint("Pass `init` the game id shown for this title in the Arcane portal."));
    }
    if game_id.len() > MAX_GAME_ID_LEN {
        return Err(SdkError::invalid_game_id("The game id is too long.")
            .with_hint("Pass `init` the game id from the Arcane portal, not a file path or a token.")
            .with_context("length", game_id.len())
            .with_context("max_length", MAX_GAME_ID_LEN));
    }
    if game_id == "." || game_id == ".." || game_id.contains("..") {
        return Err(SdkError::invalid_game_id(
            "The game id must not contain path traversal segments.",
        )
        .with_hint("Pass `init` the game id from the Arcane portal.")
        .with_context("game_id", game_id));
    }
    if let Some((index, bad)) = game_id
        .char_indices()
        .find(|(_, c)| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
    {
        return Err(SdkError::invalid_game_id(
            "The game id contains a character that is not allowed.",
        )
        .with_hint(
            "Allowed characters are ASCII letters, digits, and `_`, `-`, `.`. \
             Check for stray whitespace or quotes around the value.",
        )
        .with_context("index", index)
        .with_context("character", format!("{bad:?}")));
    }
    Ok(())
}

#[cfg(feature = "dev-overrides")]
fn warn_dev_overrides() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| eprintln!("arcane-sdk: built with dev-overrides, do not ship"));
}

/// The game's session handle; clones share state, and the last one dropped ends the play session.
/// Ownership is only re-checked by [`refresh`](ArcaneClient::refresh).
#[derive(Debug, Clone)]
pub struct ArcaneClient {
    game_id: String,
    user_id: Option<String>,
    device_hash: String,
    ownership: OwnershipStatus,
    ticket_expires_at: Option<i64>,
    trial: bool,
    checked_at: i64,
    session: Arc<Session>,
    achievements: Arc<AchievementCache>,
    friends: Arc<FriendsState>,
    p2p: Arc<P2pState>,
    net: Arc<NetState>,
    disconnected: Option<SdkError>,
}

impl ArcaneClient {
    /// Verify ownership, open the play session and build the client. Call once, at launch,
    /// with the title's game id written in your code. Blocks, for tens of seconds if Arcane has to be started.
    ///
    /// With a DRM-free proof, may return a disconnected client: see [`disconnected_reason`](ArcaneClient::disconnected_reason).
    ///
    /// ```no_run
    /// let client = arcane_sdk::ArcaneClient::init("9a1f8c3e-4b27-4d1a-9f6e-2c8b5d70a413")?;
    /// # Ok::<(), arcane_sdk::SdkError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// `invalid_game_id`, `ticket_missing`, `ticket_expired`, `ticket_invalid`,
    /// `device_mismatch`, `clock_rollback`, `not_owned`, `network_required`,
    /// `not_authenticated`, `arcane_unavailable`, `access_expired`, `not_released`,
    /// `demo_build_required`, `ambiguous_session`, `internal`.
    pub fn init(game_id: &str) -> Result<Self, SdkError> {
        #[cfg(feature = "dev-overrides")]
        warn_dev_overrides();
        validate_game_id(game_id)?;
        crate::paths::check_launched_game_id(game_id)?;
        match proof::lookup(game_id) {
            Proof::Valid => Ok(Self::start_drm_free(game_id)),
            Proof::Absent => Self::start(game_id),
            Proof::Invalid(why) => {
                Self::start(game_id).map_err(|e| e.with_context("drm_free_proof", why))
            }
        }
    }

    fn start(game_id: &str) -> Result<Self, SdkError> {
        let client = Self::resolve_ownership(game_id)?;
        client.session.begin(client.tracking_state());
        Ok(client)
    }

    fn start_drm_free(game_id: &str) -> Self {
        match Self::resolve_ownership_with(game_id, refresh_ownership_via_running_desktop) {
            Ok(client) => {
                client.session.begin(client.tracking_state());
                client
            }
            Err(reason) => Self::disconnected(game_id, reason),
        }
    }

    /// Why the client is disconnected; `None` when connected.
    pub fn disconnected_reason(&self) -> Option<&SdkError> {
        self.disconnected.as_ref()
    }

    fn disconnected(game_id: &str, reason: SdkError) -> Self {
        let mut client = Self::from_check(
            game_id,
            OwnershipCheck {
                status: OwnershipStatus::DrmDisabled,
                user_id: None,
                device_hash: String::new(),
                ticket_expires_at: None,
                trial: false,
            },
        );
        client.disconnected = Some(reason);
        client
    }

    fn resolve_ownership(game_id: &str) -> Result<Self, SdkError> {
        Self::resolve_ownership_with(game_id, refresh_ownership_via_desktop)
    }

    fn resolve_ownership_with(
        game_id: &str,
        refresh: fn(&str) -> Result<(), SdkError>,
    ) -> Result<Self, SdkError> {
        if offline_only() {
            return Self::from_cached_ticket(game_id);
        }

        match refresh(game_id) {
            Ok(()) => Self::after_refresh(game_id),
            Err(err) if err.is_cloud_unreachable() => Self::from_cached_ticket(game_id)
                .map_err(|cache_err| cache_err.with_context("desktop_refresh", err.message())),
            Err(err) => Err(err),
        }
    }

    fn after_refresh(game_id: &str) -> Result<Self, SdkError> {
        check_ownership_offline(game_id, true).map(|check| Self::from_check(game_id, check))
    }

    fn from_cached_ticket(game_id: &str) -> Result<Self, SdkError> {
        check_ownership_offline(game_id, false).map(|check| Self::from_check(game_id, check))
    }

    fn tracking_state(&self) -> TrackingState {
        if offline_only() {
            return TrackingState::Disabled;
        }
        if self.ownership == OwnershipStatus::DrmDisabled && self.user_id.is_none() {
            return TrackingState::Disabled;
        }
        TrackingState::Pending
    }

    /// Re-check ownership; a failure keeps the previous state. Blocks.
    ///
    /// # Errors
    ///
    /// As [`init`](ArcaneClient::init).
    pub fn refresh(&mut self) -> Result<OwnershipStatus, SdkError> {
        if let Some(reason) = &self.disconnected {
            return Err(SdkError::disconnected(reason));
        }
        if offline_only() {
            return Err(SdkError::network_required(
                "Ownership refresh is disabled because the SDK is running in offline-only mode.",
            )
            .with_hint(format!(
                "Unset {OFFLINE_ONLY_ENV} to let the SDK contact the Arcane desktop app."
            ))
            .with_context("env", OFFLINE_ONLY_ENV));
        }

        refresh_ownership_via_desktop(&self.game_id)?;

        let mut next = check_ownership_offline(&self.game_id, true)
            .map(|check| Self::from_check(&self.game_id, check))?;
        next.user_id = next.user_id.or_else(|| self.user_id.clone());
        next.session = Arc::clone(&self.session);
        next.achievements = Arc::clone(&self.achievements);
        next.p2p = Arc::clone(&self.p2p);
        next.net = Arc::clone(&self.net);
        next.friends = Arc::clone(&self.friends);

        let status = next.ownership.clone();
        *self = next;
        Ok(status)
    }

    /// The id given to [`init`](ArcaneClient::init).
    pub fn game_id(&self) -> &str {
        &self.game_id
    }

    pub fn user_id(&self) -> Option<&str> {
        self.user_id.as_deref()
    }

    /// Fingerprint of this machine *and* account; empty when none is known.
    pub fn device_hash(&self) -> &str {
        &self.device_hash
    }

    /// Ownership as of the last check.
    pub fn ownership(&self) -> OwnershipStatus {
        self.ownership.clone()
    }

    /// `false` when DRM is disabled for the title: the game should still run.
    pub fn is_owned(&self) -> bool {
        self.ownership == OwnershipStatus::Owned
    }

    /// Free-period copy: access ends at [`ticket_expires_at`](ArcaneClient::ticket_expires_at).
    pub fn is_trial(&self) -> bool {
        self.trial
    }

    /// Unix seconds of the ticket's `exp`.
    pub fn ticket_expires_at(&self) -> Option<i64> {
        self.ticket_expires_at
    }

    /// Unix seconds of the last successful check.
    pub fn checked_at(&self) -> i64 {
        self.checked_at
    }

    /// Count one rendered frame; call once per frame (lock-free).
    pub fn frame(&self) {
        self.session.frame();
    }

    /// Attach resolution and preset to FPS samples (empty clears).
    /// Takes a lock: not for the render loop.
    pub fn set_graphics(&self, resolution: &str, preset: &str) {
        self.session.set_graphics(resolution, preset);
    }

    /// Achievements. `list` and `unlock` block; `is_unlocked` reads memory.
    pub fn achievements(&self) -> Achievements<'_> {
        Achievements::new(&self.game_id, &self.achievements)
            .disconnected_by(self.disconnected.as_ref())
    }

    /// Cloud-synced save slots. Calls block. Kebab-case names (64 max), 32 MiB per slot, 8 slots.
    pub fn saves(&self) -> crate::saves::Saves<'_> {
        crate::saves::Saves::new(&self.game_id).disconnected_by(self.disconnected.as_ref())
    }

    /// Friends and presence. `list` blocks: never per frame.
    /// [`Friends::subscribe`] is what starts presence collection for [`Friends::poll_events`].
    pub fn friends(&self) -> Friends<'_> {
        Friends::new(&self.game_id, self.user_id.as_deref(), &self.friends)
            .disconnected_by(self.disconnected.as_ref())
    }

    /// P2P lobbies. Calls block, except `poll_events` and a cached `launch_join_code`.
    /// Calling this starts event polling every 5 s.
    pub fn p2p(&self) -> P2p<'_> {
        P2p::new(&self.game_id, &self.p2p).disconnected_by(self.disconnected.as_ref())
    }

    /// Coop network between lobby members. `open` and `close` block;
    /// `send`, `receive` and `poll_events` never wait on the network.
    pub fn net(&self) -> Net<'_> {
        Net::new(&self.game_id, &self.net).disconnected_by(self.disconnected.as_ref())
    }

    /// Snapshot of the play session; reads memory only.
    pub fn session(&self) -> SessionSnapshot {
        self.session.snapshot()
    }

    /// End the play session now. Blocks (2 s timeout on the playtime report).
    /// Dropping the last clone does the same, best effort.
    pub fn shutdown(self) {
        self.net().close();
        self.session.end();
    }

    fn from_check(game_id: &str, check: OwnershipCheck) -> Self {
        let p2p = Arc::new(P2pState::new());
        let friends = Arc::new(FriendsState::new());
        Self {
            game_id: game_id.to_string(),
            user_id: check.user_id,
            device_hash: check.device_hash,
            ownership: check.status,
            ticket_expires_at: check.ticket_expires_at,
            trial: check.trial,
            checked_at: now_unix(),
            session: Arc::new(Session::dormant(
                game_id,
                Arc::clone(&p2p),
                Arc::clone(&friends),
            )),
            achievements: Arc::new(AchievementCache::new()),
            friends,
            p2p,
            net: Arc::new(NetState::new()),
            disconnected: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_portal_shaped_ids() {
        for id in [
            "9a1f8c3e-4b27-4d1a-9f6e-2c8b5d70a413",
            "game.01_beta",
            "ABC",
            "0",
        ] {
            assert!(validate_game_id(id).is_ok(), "rejected {id}");
        }
    }

    #[test]
    fn rejects_an_empty_id() {
        let err = validate_game_id("").unwrap_err();
        assert_eq!(err.code(), "invalid_game_id");
        assert!(err.hint().is_some());
    }

    #[test]
    fn rejects_an_oversized_id() {
        let err = validate_game_id(&"a".repeat(MAX_GAME_ID_LEN + 1)).unwrap_err();
        assert_eq!(err.code(), "invalid_game_id");
        assert!(err
            .context()
            .iter()
            .any(|(k, v)| k == "length" && v == &(MAX_GAME_ID_LEN + 1).to_string()));
    }

    #[test]
    fn rejects_characters_that_would_escape_a_url_or_path() {
        for id in [
            ".",
            "..",
            "a..b",
            "9a1f8c3e/../evil",
            "9a1f8c3e 4b27",
            "9a1f8c3e?x=1",
            "9a1f8c3e#frag",
            "9a1f8c3e\n",
            " 9a1f8c3e",
            "9a1f8c3e ",
            "9a1f8c3é",
        ] {
            let err = validate_game_id(id).unwrap_err();
            assert_eq!(err.code(), "invalid_game_id", "accepted {id:?}");
        }
    }

    #[test]
    fn reports_where_the_bad_character_is() {
        let err = validate_game_id("9a1f8/c3e").unwrap_err();
        let context: Vec<_> = err
            .context()
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        assert!(context.contains(&("index", "5")));
        assert!(context.contains(&("character", "'/'")));
    }
}
