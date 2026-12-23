use std::fmt;

/// Failure category; [`as_str`](ErrorCode::as_str) is its stable code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorCode {
    TicketMissing,
    /// Past `exp`, beyond clock skew.
    TicketExpired,
    /// Bad JWT or JWKS, wrong title or account, or `own=false`.
    TicketInvalid,
    DeviceMismatch,
    ClockRollback,
    NotOwned,
    /// Free period over.
    AccessExpired,
    /// Pre-order copy before the release date.
    NotReleased,
    /// Demo copy, full-game build installed.
    DemoBuildRequired,
    NetworkRequired,
    NotAuthenticated,
    ArcaneUnavailable,
    /// The desktop app is too old for this call.
    FeatureUnavailable,
    UnknownAchievement,
    LobbyNotFound,
    LobbyFull,
    LobbyClosed,
    NotFriends,
    NotHost,
    UserNotFound,
    /// Also when a request is pending either way.
    AlreadyFriends,
    NotInLobby,
    /// No play session open, so the coop network cannot start.
    NoOpenSession,
    RateLimited,
    /// `ARCANE_GAME_ID` unset.
    MissingGameId,
    InvalidGameId,
    InvalidArgument,
    /// Several cached accounts and none recorded as signed in.
    AmbiguousSession,
    /// C ABI only.
    NotInitialized,
    /// Not kebab-case, empty or too long.
    SlotInvalid,
    /// Over 32 MiB.
    SlotTooLarge,
    /// Over 8 slots.
    TooManySlots,
    /// Save calls are disabled by ARCANE_OFFLINE_ONLY.
    Offline,
    /// Resolve in the launcher.
    Conflict,
    /// Cloud storage or device limit.
    Quota,
    Internal,
}

impl ErrorCode {
    /// Stable wire string: public contract, never change.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TicketMissing => "ticket_missing",
            Self::TicketExpired => "ticket_expired",
            Self::TicketInvalid => "ticket_invalid",
            Self::DeviceMismatch => "device_mismatch",
            Self::ClockRollback => "clock_rollback",
            Self::NotOwned => "not_owned",
            Self::AccessExpired => "access_expired",
            Self::NotReleased => "not_released",
            Self::DemoBuildRequired => "demo_build_required",
            Self::NetworkRequired => "network_required",
            Self::NotAuthenticated => "not_authenticated",
            Self::ArcaneUnavailable => "arcane_unavailable",
            Self::FeatureUnavailable => "feature_unavailable",
            Self::UnknownAchievement => "unknown_achievement",
            Self::LobbyNotFound => "lobby_not_found",
            Self::LobbyFull => "lobby_full",
            Self::LobbyClosed => "lobby_closed",
            Self::NotFriends => "not_friends",
            Self::NotHost => "not_host",
            Self::UserNotFound => "user_not_found",
            Self::AlreadyFriends => "already_friends",
            Self::NotInLobby => "not_in_lobby",
            Self::NoOpenSession => "no_open_session",
            Self::RateLimited => "rate_limited",
            Self::MissingGameId => "missing_game_id",
            Self::InvalidGameId => "invalid_game_id",
            Self::InvalidArgument => "invalid_argument",
            Self::AmbiguousSession => "ambiguous_session",
            Self::NotInitialized => "not_initialized",
            Self::SlotInvalid => "slot_invalid",
            Self::SlotTooLarge => "slot_too_large",
            Self::TooManySlots => "too_many_slots",
            Self::Offline => "offline",
            Self::Conflict => "conflict",
            Self::Quota => "quota",
            Self::Internal => "internal",
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Result of a successful ownership check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnershipStatus {
    Owned,
    DrmDisabled,
}

impl OwnershipStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Owned => "owned",
            Self::DrmDisabled => "drm_disabled",
        }
    }
}

impl fmt::Display for OwnershipStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Match on [`SdkError::code`]; `message` is player-safe, `hint` and `context` are for logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdkError {
    code: ErrorCode,
    message: String,
    hint: Option<String>,
    context: Vec<(String, String)>,
    permanent: bool,
}

impl SdkError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            hint: None,
            context: Vec::new(),
            permanent: false,
        }
    }

    #[must_use]
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    #[must_use]
    pub fn with_context(mut self, key: impl Into<String>, value: impl fmt::Display) -> Self {
        self.context.push((key.into(), value.to_string()));
        self
    }

    /// Stable code, e.g. `"not_owned"`.
    pub fn code(&self) -> &'static str {
        self.code.as_str()
    }

    pub fn error_code(&self) -> ErrorCode {
        self.code
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn hint(&self) -> Option<&str> {
        self.hint.as_deref()
    }

    pub fn context(&self) -> &[(String, String)] {
        &self.context
    }

    /// The same call may succeed later (network, Arcane or sign-in back).
    /// Always `false` for a disconnected client.
    pub fn is_retryable(&self) -> bool {
        if self.permanent {
            return false;
        }
        matches!(
            self.code,
            ErrorCode::TicketMissing
                | ErrorCode::TicketExpired
                | ErrorCode::NetworkRequired
                | ErrorCode::NotAuthenticated
                | ErrorCode::ArcaneUnavailable
                | ErrorCode::RateLimited
                | ErrorCode::NoOpenSession
        )
    }

    /// `{code, message, hint, retryable, context}`.
    pub fn to_json(&self) -> String {
        let context: serde_json::Map<String, serde_json::Value> = self
            .context
            .iter()
            .map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone())))
            .collect();
        let value = serde_json::json!({
            "code": self.code.as_str(),
            "message": self.message,
            "hint": self.hint,
            "retryable": self.is_retryable(),
            "context": context,
        });
        value.to_string()
    }

    /// Only this failure lets the cached ticket answer.
    pub(crate) fn is_cloud_unreachable(&self) -> bool {
        matches!(self.code, ErrorCode::NetworkRequired)
    }

    pub(crate) fn ticket_missing(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::TicketMissing, message)
    }

    pub(crate) fn ticket_expired(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::TicketExpired, message)
    }

    pub(crate) fn ticket_invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::TicketInvalid, message)
    }

    pub(crate) fn device_mismatch(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::DeviceMismatch, message)
    }

    pub(crate) fn clock_rollback(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::ClockRollback, message)
    }

    pub(crate) fn not_owned(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotOwned, message)
    }

    pub(crate) fn network_required(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NetworkRequired, message)
    }

    pub(crate) fn not_authenticated(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotAuthenticated, message)
    }

    pub(crate) fn arcane_unavailable(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::ArcaneUnavailable, message)
    }

    pub(crate) fn disconnected(reason: &SdkError) -> Self {
        let mut error = Self::arcane_unavailable(
            "This game is running without Arcane, so online features are off.",
        );
        error.permanent = true;
        error
            .with_hint(
                "Read ArcaneClient::disconnected_reason for the cause. The client does not \
                 reconnect: start the game again from Arcane Powered.",
            )
            .with_context("disconnected_reason", reason.code())
    }

    pub(crate) fn feature_unavailable(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::FeatureUnavailable, message)
    }

    pub(crate) fn unknown_achievement(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::UnknownAchievement, message)
    }

    pub(crate) fn lobby_not_found(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::LobbyNotFound, message)
    }

    pub(crate) fn lobby_full(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::LobbyFull, message)
    }

    pub(crate) fn lobby_closed(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::LobbyClosed, message)
    }

    pub(crate) fn not_friends(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotFriends, message)
    }

    pub(crate) fn not_host(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotHost, message)
    }

    pub(crate) fn user_not_found(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::UserNotFound, message)
    }

    pub(crate) fn already_friends(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::AlreadyFriends, message)
    }

    pub(crate) fn not_in_lobby(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotInLobby, message)
    }

    pub(crate) fn no_open_session(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NoOpenSession, message)
    }

    pub(crate) fn access_expired(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::AccessExpired, message)
    }

    pub(crate) fn not_released(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotReleased, message)
    }

    pub(crate) fn demo_build_required(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::DemoBuildRequired, message)
    }

    pub(crate) fn rate_limited(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::RateLimited, message)
    }

    pub(crate) fn missing_game_id(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::MissingGameId, message)
    }

    pub(crate) fn invalid_game_id(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidGameId, message)
    }

    pub(crate) fn invalid_argument(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidArgument, message)
    }

    pub(crate) fn ambiguous_session(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::AmbiguousSession, message)
    }

    pub(crate) fn not_initialized(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotInitialized, message)
    }

    pub(crate) fn slot_invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::SlotInvalid, message)
    }

    pub(crate) fn slot_too_large(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::SlotTooLarge, message)
    }

    pub(crate) fn too_many_slots(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::TooManySlots, message)
    }

    pub(crate) fn offline(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Offline, message)
    }

    pub(crate) fn conflict(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Conflict, message)
    }

    pub(crate) fn quota(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Quota, message)
    }

    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, message)
    }
}

impl fmt::Display for SdkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)?;
        if let Some(hint) = &self.hint {
            write!(f, " — {hint}")?;
        }
        if !self.context.is_empty() {
            f.write_str(" (")?;
            for (i, (key, value)) in self.context.iter().enumerate() {
                if i > 0 {
                    f.write_str(", ")?;
                }
                write!(f, "{key}={value}")?;
            }
            f.write_str(")")?;
        }
        Ok(())
    }
}

impl std::error::Error for SdkError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_includes_code_message_hint_and_context() {
        let err = SdkError::ticket_invalid("Ticket was issued for a different title.")
            .with_hint("Check the game id in your build.")
            .with_context("expected", "game-a")
            .with_context("ticket_gid", "game-b");

        assert_eq!(
            err.to_string(),
            "ticket_invalid: Ticket was issued for a different title. \
             — Check the game id in your build. (expected=game-a, ticket_gid=game-b)"
        );
    }

    #[test]
    fn display_without_hint_or_context_is_just_code_and_message() {
        let err = SdkError::not_owned("You do not own this game.");
        assert_eq!(err.to_string(), "not_owned: You do not own this game.");
    }

    #[test]
    fn json_carries_every_field() {
        let err = SdkError::network_required("Connect to the internet once.")
            .with_hint("Open Arcane while online.")
            .with_context("port", 39284);

        let parsed: serde_json::Value = serde_json::from_str(&err.to_json()).unwrap();
        assert_eq!(parsed["code"], "network_required");
        assert_eq!(parsed["message"], "Connect to the internet once.");
        assert_eq!(parsed["hint"], "Open Arcane while online.");
        assert_eq!(parsed["retryable"], true);
        assert_eq!(parsed["context"]["port"], "39284");
    }

    #[test]
    fn json_hint_is_null_when_absent() {
        let parsed: serde_json::Value =
            serde_json::from_str(&SdkError::internal("boom").to_json()).unwrap();
        assert_eq!(parsed["hint"], serde_json::Value::Null);
        assert_eq!(parsed["retryable"], false);
    }

    #[test]
    fn only_externally_resolvable_failures_are_retryable() {
        assert!(SdkError::network_required("x").is_retryable());
        assert!(SdkError::arcane_unavailable("x").is_retryable());
        assert!(SdkError::not_authenticated("x").is_retryable());
        assert!(!SdkError::not_owned("x").is_retryable());
        assert!(!SdkError::device_mismatch("x").is_retryable());
        assert!(!SdkError::missing_game_id("x").is_retryable());
        assert!(!SdkError::invalid_game_id("x").is_retryable());
        assert!(!SdkError::invalid_argument("x").is_retryable());
        assert!(!SdkError::feature_unavailable("x").is_retryable());
        assert!(!SdkError::unknown_achievement("x").is_retryable());
        assert!(!SdkError::lobby_not_found("x").is_retryable());
        assert!(!SdkError::lobby_full("x").is_retryable());
        assert!(!SdkError::lobby_closed("x").is_retryable());
        assert!(!SdkError::not_friends("x").is_retryable());
    }

    #[test]
    fn a_disconnected_client_error_is_not_retryable() {
        let reason = SdkError::arcane_unavailable("x");
        let err = SdkError::disconnected(&reason);
        let parsed: serde_json::Value = serde_json::from_str(&err.to_json()).unwrap();

        assert!(reason.is_retryable());
        assert_eq!(err.code(), "arcane_unavailable");
        assert!(!err.is_retryable());
        assert_eq!(parsed["retryable"], false);
    }

    #[test]
    fn the_lobby_codes_are_stable() {
        assert_eq!(SdkError::lobby_not_found("x").code(), "lobby_not_found");
        assert_eq!(SdkError::lobby_full("x").code(), "lobby_full");
        assert_eq!(SdkError::lobby_closed("x").code(), "lobby_closed");
        assert_eq!(SdkError::not_friends("x").code(), "not_friends");
    }

    #[test]
    fn feature_unavailable_is_a_stable_code() {
        assert_eq!(
            SdkError::feature_unavailable("x").code(),
            "feature_unavailable"
        );
    }

    #[test]
    fn the_achievement_codes_are_stable() {
        assert_eq!(
            SdkError::unknown_achievement("x").code(),
            "unknown_achievement"
        );
        assert_eq!(SdkError::invalid_argument("x").code(), "invalid_argument");
        assert_eq!(SdkError::invalid_game_id("x").code(), "invalid_game_id");
        assert_eq!(SdkError::missing_game_id("x").code(), "missing_game_id");
    }
}
