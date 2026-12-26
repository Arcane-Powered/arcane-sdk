//! Friends and their presence.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::desktop::{get_json, offline_only, post_json, DesktopCall, OFFLINE_ONLY_ENV};
use crate::error::{ErrorCode, SdkError};
use crate::p2p::validate_id;
use crate::session::SessionInner;

const CALL_TIMEOUT: Duration = Duration::from_secs(5);
const FRIENDS_PATH: &str = "/v1/friends";
const FRIEND_REQUESTS_PATH: &str = "/v1/friends/requests";
const EVENTS_PATH: &str = "/v1/friends/events";

const PRESENCE_POLL: Duration = Duration::from_secs(5);

// How long the desktop app keeps a presence event.
const DESKTOP_EVENT_TTL: Duration = Duration::from_secs(300);

const MAX_QUEUED_EVENTS: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Friend {
    pub user_id: String,
    pub pseudo: String,
    pub online: bool,
    /// Playing this title.
    pub in_game: bool,
    /// Their lobby has a free slot.
    pub joinable: bool,
    /// Their lobby of this title; `None` for a `code` lobby.
    pub lobby_id: Option<String>,
    /// The title they are playing, whichever it is.
    pub playing_game_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FriendList {
    pub friends: Vec<Friend>,
    /// Served from the desktop app's cache while offline.
    pub stale: bool,
}

#[derive(Debug, Deserialize)]
struct WireFriendList {
    #[serde(default)]
    friends: Vec<WireFriend>,
    #[serde(default)]
    stale: bool,
}

#[derive(Debug, Deserialize)]
struct WireFriend {
    user_id: String,
    #[serde(default)]
    pseudo: String,
    #[serde(default)]
    online: bool,
    #[serde(default)]
    playing_game_id: Option<String>,
    #[serde(default)]
    joinable: bool,
    #[serde(default)]
    lobby_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WireOk {}

/// A presence change, from [`Friends::poll_events`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FriendEvent {
    /// Online state, game or lobby changed.
    PresenceChanged {
        user_id: String,
        online: bool,
        playing_game_id: Option<String>,
        in_game: bool,
        joinable: bool,
        lobby_id: Option<String>,
    },
    /// Changes were lost: re-read [`Friends::list`].
    Resync,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresencePollingState {
    /// Never subscribed, or the play session is off.
    Off,
    /// Polled every 5 seconds.
    Active,
    /// The desktop app does not support it.
    Unavailable,
}

impl PresencePollingState {
    /// `"off"`, `"active"` or `"unavailable"`.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Active => "active",
            Self::Unavailable => "unavailable",
        }
    }
}

impl std::fmt::Display for PresencePollingState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug)]
struct Shared {
    polling: PresencePollingState,
    cursor: Option<u64>,
    // A failed poll drops the cursor: a restarted desktop app counts ids from 1 again.
    lost: bool,
    last_resync: Option<(u64, Instant)>,
    events: VecDeque<(u64, FriendEvent)>,
    next_seq: u64,
}

impl Shared {
    fn push(&mut self, event: FriendEvent) {
        let seq = self.next_seq;
        self.next_seq += 1;
        self.events.push_back((seq, event));
    }
}

#[derive(Debug)]
pub(crate) struct FriendsState {
    armed: AtomicBool,
    shared: Mutex<Shared>,
    waker: Mutex<Option<Weak<SessionInner>>>,
}

impl FriendsState {
    pub(crate) fn new() -> Self {
        Self {
            armed: AtomicBool::new(false),
            shared: Mutex::new(Shared {
                polling: PresencePollingState::Off,
                cursor: None,
                lost: false,
                last_resync: None,
                events: VecDeque::new(),
                next_seq: 0,
            }),
            waker: Mutex::new(None),
        }
    }

    pub(crate) fn set_waker(&self, waker: Weak<SessionInner>) {
        *self.waker.lock().unwrap_or_else(|e| e.into_inner()) = Some(waker);
    }

    fn notify(&self) {
        let waker = self
            .waker
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(Weak::upgrade);
        if let Some(session) = waker {
            session.wake_now();
        }
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn arm(&self) {
        if self.armed.load(Ordering::Relaxed) {
            return;
        }
        let mut shared = self.lock();
        if shared.polling == PresencePollingState::Unavailable {
            return;
        }
        shared.polling = PresencePollingState::Active;
        self.armed.store(true, Ordering::Relaxed);
        drop(shared);
        self.notify();
    }

    pub(crate) fn armed(&self) -> bool {
        self.armed.load(Ordering::Relaxed)
    }

    pub(crate) fn polling(&self) -> PresencePollingState {
        self.lock().polling
    }

    fn take_events(&self) -> Vec<FriendEvent> {
        let mut shared = self.lock();
        shared.events.drain(..).map(|(_, event)| event).collect()
    }

    // Returns the last sequence rendered so the caller drops only what it wrote.
    pub(crate) fn events_json(&self) -> (String, Option<u64>) {
        let shared = self.lock();
        let rendered = render_events(shared.events.iter().map(|(_, event)| event));
        (rendered, shared.events.back().map(|(seq, _)| *seq))
    }

    pub(crate) fn discard(&self, through: u64) {
        let mut shared = self.lock();
        while shared
            .events
            .front()
            .is_some_and(|(seq, _)| *seq <= through)
        {
            shared.events.pop_front();
        }
    }

    fn ingest(&self, events: Vec<FriendEvent>, cursor: Option<u64>) {
        let mut shared = self.lock();
        if let Some(cursor) = cursor {
            shared.cursor = Some(cursor);
        }
        for event in events {
            shared.push(event);
        }
        if shared.events.len() > MAX_QUEUED_EVENTS {
            while shared.events.len() >= MAX_QUEUED_EVENTS {
                shared.events.pop_front();
            }
            // Reuse the replaced event's sequence so `discard` sees an ordered queue.
            let seq = shared.events.front().map_or(0, |(seq, _)| seq - 1);
            shared.events.push_front((seq, FriendEvent::Resync));
        }
    }

    fn lose(&self) {
        let mut shared = self.lock();
        shared.cursor = None;
        shared.lost = true;
    }

    // `dropped` repeats on every poll while the cursor lags: resync once.
    fn needs_resync(&self, dropped: bool, now: Instant) -> bool {
        let mut shared = self.lock();
        let after = shared.cursor.unwrap_or(0);
        let lost = std::mem::take(&mut shared.lost);
        let repeated = shared.last_resync.is_some_and(|(cursor, at)| {
            cursor == after && now.duration_since(at) < DESKTOP_EVENT_TTL
        });
        if dropped || lost {
            shared.last_resync = Some((after, now));
        }
        lost || (dropped && !repeated)
    }

    pub(crate) fn poll_period(&self, tick: Duration) -> Duration {
        PRESENCE_POLL.min(tick)
    }

    fn retire(&self) {
        let mut shared = self.lock();
        self.armed.store(false, Ordering::Relaxed);
        shared.polling = PresencePollingState::Unavailable;
    }
}

#[derive(Debug, Deserialize)]
struct WireEvents {
    #[serde(default)]
    events: Vec<WireEvent>,
    #[serde(default)]
    cursor: Option<u64>,
    #[serde(default)]
    dropped: bool,
}

#[derive(Debug, Deserialize)]
struct WireEvent {
    #[serde(default, rename = "type")]
    event_type: String,
    #[serde(default)]
    user_id: String,
    #[serde(default)]
    online: bool,
    #[serde(default)]
    playing_game_id: Option<String>,
    #[serde(default)]
    joinable: bool,
    #[serde(default)]
    lobby_id: Option<String>,
}

fn map_event(wire: WireEvent, game_id: &str) -> Option<FriendEvent> {
    if wire.event_type != "presence" || wire.user_id.is_empty() {
        return None;
    }
    let in_game = is_in_game(wire.playing_game_id.as_deref(), game_id);
    let (joinable, lobby_id) = own_title_lobby(in_game, wire.joinable, wire.lobby_id);
    Some(FriendEvent::PresenceChanged {
        in_game,
        joinable,
        lobby_id,
        user_id: wire.user_id,
        online: wire.online,
        playing_game_id: wire.playing_game_id,
    })
}

fn events_path(cursor: Option<u64>) -> String {
    match cursor {
        Some(cursor) => format!("{EVENTS_PATH}?after={cursor}"),
        None => EVENTS_PATH.to_string(),
    }
}

pub(crate) fn poll_once(game_id: &str, state: &FriendsState) -> Option<SdkError> {
    let cursor = state.lock().cursor;
    let response: WireEvents = match get_json(&events_path(cursor), CALL_TIMEOUT) {
        Ok(response) => response,
        Err(call) => {
            let err = call.into_sdk_error();
            if err.error_code() == ErrorCode::FeatureUnavailable {
                state.retire();
                return None;
            }
            state.lose();
            return Some(err);
        }
    };

    let mut events: Vec<FriendEvent> = Vec::new();
    // The resync goes before the events of the same answer.
    if state.needs_resync(response.dropped, Instant::now()) {
        events.push(FriendEvent::Resync);
    }
    events.extend(
        response
            .events
            .into_iter()
            .filter_map(|event| map_event(event, game_id)),
    );
    state.ingest(events, response.cursor);
    None
}

/// Friends calls, from [`crate::ArcaneClient::friends`].
#[derive(Debug)]
pub struct Friends<'a> {
    game_id: &'a str,
    user_id: Option<&'a str>,
    state: &'a FriendsState,
    disconnected: Option<&'a SdkError>,
}

impl<'a> Friends<'a> {
    pub(crate) fn new(
        game_id: &'a str,
        user_id: Option<&'a str>,
        state: &'a FriendsState,
    ) -> Self {
        Self {
            game_id,
            user_id,
            state,
            disconnected: None,
        }
    }

    pub(crate) fn disconnected_by(mut self, reason: Option<&'a SdkError>) -> Self {
        self.disconnected = reason;
        self
    }

    /// Blocking loopback call, cached 15 s by the desktop app: not for every frame.
    ///
    /// # Errors
    ///
    /// `not_authenticated`, `network_required`, `arcane_unavailable`, `feature_unavailable`.
    pub fn list(&self) -> Result<FriendList, SdkError> {
        self.guard_offline("Listing friends")?;

        let response: WireFriendList =
            get_json(FRIENDS_PATH, CALL_TIMEOUT).map_err(DesktopCall::into_sdk_error)?;

        Ok(map_list(response, self.game_id))
    }

    /// Sends a friend request, accepted or declined in the launcher. Blocking.
    ///
    /// # Errors
    ///
    /// `invalid_argument` (bad or own id), `user_not_found`, `already_friends` (or pending),
    /// plus the codes of [`Friends::list`].
    pub fn send_request(&self, user_id: &str) -> Result<(), SdkError> {
        validate_id("user_id", user_id)?;
        if self
            .user_id
            .is_some_and(|own| own.eq_ignore_ascii_case(user_id))
        {
            return Err(SdkError::invalid_argument(
                "A player cannot send a friend request to themselves.",
            )
            .with_hint("Compare the id against ArcaneClient::user_id before the call.")
            .with_context("user_id", user_id));
        }
        self.guard_offline("Sending a friend request")?;

        let body = serde_json::json!({ "user_id": user_id });
        let _: WireOk = post_json(FRIEND_REQUESTS_PATH, Some(body), CALL_TIMEOUT)
            .map_err(|call| call.into_sdk_error().with_context("user_id", user_id))?;
        Ok(())
    }

    /// Starts collecting presence changes in the background. Never blocks or fails.
    pub fn subscribe(&self) {
        self.state.arm();
    }

    /// Takes the changes collected since the last call, oldest first. No I/O.
    /// Empty without [`Friends::subscribe`]; past 256, the oldest become a [`FriendEvent::Resync`].
    pub fn poll_events(&self) -> Vec<FriendEvent> {
        self.state.take_events()
    }

    pub(crate) fn events_json(&self) -> (String, Option<u64>) {
        self.state.events_json()
    }

    pub(crate) fn discard(&self, through: u64) {
        self.state.discard(through);
    }

    fn guard_offline(&self, action: &str) -> Result<(), SdkError> {
        if let Some(reason) = self.disconnected {
            return Err(SdkError::disconnected(reason));
        }
        if !offline_only() {
            return Ok(());
        }
        Err(SdkError::network_required(format!(
            "{action} needs the Arcane desktop app, and the SDK is running in offline-only mode."
        ))
        .with_hint(format!(
            "Unset {OFFLINE_ONLY_ENV} to let the SDK contact the Arcane desktop app."
        ))
        .with_context("env", OFFLINE_ONLY_ENV))
    }
}

fn map_list(wire: WireFriendList, game_id: &str) -> FriendList {
    FriendList {
        friends: wire
            .friends
            .into_iter()
            .map(|friend| {
                let in_game = is_in_game(friend.playing_game_id.as_deref(), game_id);
                let (joinable, lobby_id) =
                    own_title_lobby(in_game, friend.joinable, friend.lobby_id);
                Friend {
                    user_id: friend.user_id,
                    pseudo: friend.pseudo,
                    online: friend.online,
                    in_game,
                    joinable,
                    lobby_id,
                    playing_game_id: friend.playing_game_id,
                }
            })
            .collect(),
        stale: wire.stale,
    }
}

fn own_title_lobby(
    in_game: bool,
    joinable: bool,
    lobby_id: Option<String>,
) -> (bool, Option<String>) {
    let lobby_id = lobby_id.filter(|id| in_game && !id.is_empty());
    (joinable && lobby_id.is_some(), lobby_id)
}

fn is_in_game(playing_game_id: Option<&str>, game_id: &str) -> bool {
    playing_game_id == Some(game_id)
}

// Not `json!`: it sorts keys, and the header fixes their order.
#[derive(Serialize)]
struct JsonFriendList<'a> {
    friends: Vec<JsonFriend<'a>>,
    stale: bool,
}

#[derive(Serialize)]
struct JsonFriend<'a> {
    user_id: &'a str,
    pseudo: &'a str,
    online: bool,
    in_game: bool,
    joinable: bool,
    lobby_id: Option<&'a str>,
    playing_game_id: Option<&'a str>,
}

#[derive(Serialize)]
struct JsonEvents<'a> {
    events: Vec<JsonEvent<'a>>,
}

#[derive(Serialize)]
struct JsonEvent<'a> {
    #[serde(rename = "type")]
    event_type: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    user_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    online: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    in_game: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    playing_game_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    joinable: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lobby_id: Option<&'a str>,
}

fn render_events<'a>(events: impl Iterator<Item = &'a FriendEvent>) -> String {
    let rendered = JsonEvents {
        events: events
            .map(|event| match event {
                FriendEvent::PresenceChanged {
                    user_id,
                    online,
                    playing_game_id,
                    in_game,
                    joinable,
                    lobby_id,
                } => JsonEvent {
                    event_type: "presence",
                    user_id: Some(user_id),
                    online: Some(*online),
                    in_game: Some(*in_game),
                    playing_game_id: playing_game_id.as_deref(),
                    joinable: Some(*joinable),
                    lobby_id: lobby_id.as_deref(),
                },
                FriendEvent::Resync => JsonEvent {
                    event_type: "resync",
                    user_id: None,
                    online: None,
                    in_game: None,
                    playing_game_id: None,
                    joinable: None,
                    lobby_id: None,
                },
            })
            .collect(),
    };
    serde_json::to_string(&rendered).unwrap_or_else(|_| r#"{"events":[]}"#.to_string())
}

pub(crate) fn to_json(list: &FriendList) -> String {
    let rendered = JsonFriendList {
        friends: list
            .friends
            .iter()
            .map(|friend| JsonFriend {
                user_id: &friend.user_id,
                pseudo: &friend.pseudo,
                online: friend.online,
                in_game: friend.in_game,
                joinable: friend.joinable,
                lobby_id: friend.lobby_id.as_deref(),
                playing_game_id: friend.playing_game_id.as_deref(),
            })
            .collect(),
        stale: list.stale,
    };
    serde_json::to_string(&rendered)
        .unwrap_or_else(|_| r#"{"friends":[],"stale":false}"#.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIRE: &str = r#"{
        "friends": [
            {"user_id":"user-a","pseudo":"Ada","online":true,"playing_game_id":"9a1f8c3e-4b27-4d1a-9f6e-2c8b5d70a413"},
            {"user_id":"user-b","pseudo":"Bo","online":true,"playing_game_id":"another-game"},
            {"user_id":"user-c","pseudo":"Cy","online":false,"playing_game_id":null}
        ],
        "stale": false
    }"#;

    fn parse(raw: &str) -> WireFriendList {
        serde_json::from_str(raw).expect("wire friend list")
    }

    #[test]
    fn the_wire_shape_maps_onto_the_public_struct() {
        let list = map_list(parse(WIRE), "9a1f8c3e-4b27-4d1a-9f6e-2c8b5d70a413");

        assert_eq!(list.friends.len(), 3);
        assert!(!list.stale);

        assert_eq!(list.friends[0].user_id, "user-a");
        assert_eq!(list.friends[0].pseudo, "Ada");
        assert!(list.friends[0].online);
        assert!(list.friends[0].in_game);

        assert!(list.friends[1].online);
        assert!(!list.friends[1].in_game, "another title is not this one");

        assert!(!list.friends[2].online);
        assert!(!list.friends[2].in_game);
    }

    #[test]
    fn another_titles_id_marks_nobody_in_game() {
        let list = map_list(parse(WIRE), "some-other-title");

        assert!(list.friends.iter().all(|friend| !friend.in_game));
        assert!(list.friends[0].online, "presence still comes through");
    }

    #[test]
    fn stale_passes_through() {
        let list = map_list(parse(r#"{"friends":[],"stale":true}"#), "game");

        assert!(list.stale);
        assert!(list.friends.is_empty());
    }

    #[test]
    fn a_missing_body_field_reads_as_absent_rather_than_failing() {
        let list = map_list(parse(r#"{"friends":[{"user_id":"user-a"}]}"#), "game");

        assert!(!list.stale);
        assert_eq!(list.friends[0].pseudo, "");
        assert!(!list.friends[0].online);
        assert!(!list.friends[0].in_game);
    }

    #[test]
    fn only_the_same_title_counts_as_in_game() {
        assert!(is_in_game(Some("game"), "game"));
        assert!(!is_in_game(Some("another-game"), "game"));
        assert!(!is_in_game(None, "game"));
    }

    #[test]
    fn the_json_rendering_carries_every_field() {
        let rendered = to_json(&map_list(
            parse(WIRE),
            "9a1f8c3e-4b27-4d1a-9f6e-2c8b5d70a413",
        ));
        let parsed: serde_json::Value = serde_json::from_str(&rendered).expect("json");

        assert_eq!(parsed["stale"], false);
        assert_eq!(parsed["friends"][0]["user_id"], "user-a");
        assert_eq!(parsed["friends"][0]["pseudo"], "Ada");
        assert_eq!(parsed["friends"][0]["online"], true);
        assert_eq!(parsed["friends"][0]["in_game"], true);
        assert_eq!(parsed["friends"][1]["in_game"], false);
    }

    #[test]
    fn the_json_rendering_keeps_the_documented_field_order() {
        let rendered = to_json(&map_list(
            parse(WIRE),
            "9a1f8c3e-4b27-4d1a-9f6e-2c8b5d70a413",
        ));

        assert!(
            rendered.starts_with(
                r#"{"friends":[{"user_id":"user-a","pseudo":"Ada","online":true,"in_game":true,"joinable":false,"lobby_id":null,"playing_game_id":"9a1f8c3e-4b27-4d1a-9f6e-2c8b5d70a413"}"#
            ),
            "field order drifted from the header and the docs: {rendered}"
        );
        assert!(rendered.ends_with(r#"],"stale":false}"#));
    }

    fn wire_event(raw: &str) -> WireEvent {
        serde_json::from_str(raw).expect("wire event")
    }

    #[test]
    fn the_list_carries_the_title_a_friend_is_playing() {
        let list = map_list(parse(WIRE), "9a1f8c3e-4b27-4d1a-9f6e-2c8b5d70a413");

        assert_eq!(
            list.friends[0].playing_game_id.as_deref(),
            Some("9a1f8c3e-4b27-4d1a-9f6e-2c8b5d70a413")
        );
        assert!(list.friends[1].online);
        assert!(!list.friends[1].in_game);
        assert_eq!(
            list.friends[1].playing_game_id.as_deref(),
            Some("another-game")
        );
        assert_eq!(list.friends[2].playing_game_id, None);
    }

    #[test]
    fn a_presence_event_maps_onto_this_title() {
        let event = map_event(
            wire_event(
                r#"{"type":"presence","user_id":"user-a","online":true,"playing_game_id":"game"}"#,
            ),
            "game",
        )
        .expect("presence event");

        assert_eq!(
            event,
            FriendEvent::PresenceChanged {
                user_id: "user-a".into(),
                online: true,
                playing_game_id: Some("game".into()),
                in_game: true,
                joinable: false,
                lobby_id: None,
            }
        );
    }

    #[test]
    fn a_friend_in_another_title_is_not_in_game() {
        let event = map_event(
            wire_event(
                r#"{"type":"presence","user_id":"user-a","online":true,"playing_game_id":"elsewhere"}"#,
            ),
            "game",
        )
        .expect("presence event");

        match event {
            FriendEvent::PresenceChanged {
                online, in_game, ..
            } => {
                assert!(online);
                assert!(!in_game);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn an_event_the_sdk_does_not_know_is_skipped_rather_than_guessed() {
        assert!(map_event(
            wire_event(r#"{"type":"something_new","user_id":"user-a"}"#),
            "game"
        )
        .is_none());
        assert!(map_event(wire_event(r#"{"type":"presence"}"#), "game").is_none());
    }

    #[test]
    fn nothing_is_queued_until_the_game_subscribes() {
        let state = FriendsState::new();
        assert_eq!(state.polling(), PresencePollingState::Off);
        assert!(!state.armed());

        Friends::new("game", None, &state).subscribe();

        assert!(state.armed());
        assert_eq!(state.polling(), PresencePollingState::Active);
    }

    #[test]
    fn draining_hands_over_events_once_and_in_order() {
        let state = FriendsState::new();
        state.ingest(
            vec![
                FriendEvent::PresenceChanged {
                    user_id: "user-a".into(),
                    online: true,
                    playing_game_id: None,
                    in_game: false,
                    joinable: false,
                    lobby_id: None,
                },
                FriendEvent::PresenceChanged {
                    user_id: "user-b".into(),
                    online: false,
                    playing_game_id: None,
                    in_game: false,
                    joinable: false,
                    lobby_id: None,
                },
            ],
            Some(7),
        );

        let drained = Friends::new("game", None, &state).poll_events();
        assert_eq!(drained.len(), 2);
        match &drained[0] {
            FriendEvent::PresenceChanged { user_id, .. } => assert_eq!(user_id, "user-a"),
            other => panic!("unexpected event: {other:?}"),
        }
        assert_eq!(state.lock().cursor, Some(7));
        assert!(Friends::new("game", None, &state).poll_events().is_empty());
    }

    #[test]
    fn the_queue_drops_the_oldest_rather_than_growing_without_bound() {
        let state = FriendsState::new();
        for i in 0..MAX_QUEUED_EVENTS + 10 {
            state.ingest(
                vec![FriendEvent::PresenceChanged {
                    user_id: format!("user-{i}"),
                    online: true,
                    playing_game_id: None,
                    in_game: false,
                    joinable: false,
                    lobby_id: None,
                }],
                None,
            );
        }

        let drained = Friends::new("game", None, &state).poll_events();
        assert_eq!(drained.len(), MAX_QUEUED_EVENTS);
        assert_eq!(drained[0], FriendEvent::Resync, "the loss is announced");
        assert!(!drained[1..].contains(&FriendEvent::Resync));
        match &drained[1] {
            FriendEvent::PresenceChanged { user_id, .. } => assert_eq!(user_id, "user-11"),
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn a_resync_is_raised_once_while_the_cursor_does_not_move() {
        let state = FriendsState::new();
        let start = Instant::now();

        assert!(state.needs_resync(true, start));
        assert!(!state.needs_resync(true, start + PRESENCE_POLL));
        assert!(!state.needs_resync(false, start + PRESENCE_POLL));

        state.ingest(Vec::new(), Some(9));
        assert!(state.needs_resync(true, start + PRESENCE_POLL), "a new loss");
    }

    #[test]
    fn losing_the_desktop_app_restarts_the_cursor_with_one_resync() {
        let state = FriendsState::new();
        state.ingest(Vec::new(), Some(500));

        state.lose();

        assert_eq!(state.lock().cursor, None);
        assert!(state.needs_resync(false, Instant::now()));
        assert!(!state.needs_resync(false, Instant::now()));
    }

    #[test]
    fn a_lobby_of_another_title_never_reaches_the_game() {
        let raw = r#"{"type":"presence","user_id":"user-a","online":true,"playing_game_id":"game","joinable":true,"lobby_id":"lobby-1"}"#;

        for (title, expected) in [("game", Some("lobby-1")), ("other", None)] {
            match map_event(wire_event(raw), title) {
                Some(FriendEvent::PresenceChanged {
                    joinable, lobby_id, ..
                }) => {
                    assert_eq!(lobby_id.as_deref(), expected);
                    assert_eq!(joinable, expected.is_some());
                }
                other => panic!("unexpected event: {other:?}"),
            }
        }
    }

    #[test]
    fn presence_is_collected_every_five_seconds() {
        let state = FriendsState::new();
        assert_eq!(state.poll_period(Duration::from_secs(60)), PRESENCE_POLL);
        assert_eq!(
            state.poll_period(Duration::from_millis(150)),
            Duration::from_millis(150)
        );
    }

    #[test]
    fn a_retired_state_cannot_be_armed_again() {
        let state = FriendsState::new();
        state.retire();

        Friends::new("game", None, &state).subscribe();

        assert!(!state.armed());
        assert_eq!(state.polling(), PresencePollingState::Unavailable);
    }

    #[test]
    fn the_cursor_is_only_sent_once_there_is_one() {
        assert_eq!(events_path(None), "/v1/friends/events");
        assert_eq!(events_path(Some(12)), "/v1/friends/events?after=12");
    }

    #[test]
    fn the_event_rendering_matches_the_c_abi_shape() {
        let rendered = render_events(
            [
                FriendEvent::Resync,
                FriendEvent::PresenceChanged {
                    user_id: "user-a".into(),
                    online: true,
                    playing_game_id: Some("game".into()),
                    in_game: true,
                    joinable: false,
                    lobby_id: None,
                },
            ]
            .iter(),
        );
        let parsed: serde_json::Value = serde_json::from_str(&rendered).expect("json");

        let events = &parsed["events"];
        assert_eq!(events[0]["type"], "resync");
        assert!(events[0].get("user_id").is_none(), "resync names nobody");
        assert_eq!(events[1]["type"], "presence");
        assert_eq!(events[1]["user_id"], "user-a");
        assert_eq!(events[1]["online"], true);
        assert_eq!(events[1]["in_game"], true);
        assert_eq!(events[1]["playing_game_id"], "game");
    }

    #[test]
    fn a_pseudo_with_json_metacharacters_survives_the_rendering() {
        let pseudo = "A\"B\\C\nD\u{0}E 日本語 🎮";
        let list = FriendList {
            friends: vec![Friend {
                user_id: "user-a".into(),
                pseudo: pseudo.into(),
                online: true,
                in_game: false,
                joinable: false,
                lobby_id: None,
                playing_game_id: None,
            }],
            stale: false,
        };

        let parsed: serde_json::Value = serde_json::from_str(&to_json(&list)).expect("json");

        assert_eq!(parsed["friends"][0]["pseudo"], pseudo);
    }
}
