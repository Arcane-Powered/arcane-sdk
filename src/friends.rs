//! Friends: who this player has on Arcane, who is online, and who is in this
//! game right now.
//!
//! Two ways in. [`Friends::list`] is **synchronous on the calling thread**
//! — a single local loopback round trip, on the order of a millisecond. Call it
//! when a menu opens or on a timer of your own, never from the render loop.
//!
//! The SDK keeps no list of its own: the Arcane desktop app caches for 15
//! seconds and reports [`FriendList::stale`] when the answer came from that
//! cache while it was offline. [`Friends::send_request`] asks someone met in a
//! lobby to be friends; accepting, chat and the overlay stay in the launcher.
//!
//! [`Friends::subscribe`] is the other way: it arms the background session
//! thread, which then collects presence changes from the Arcane desktop app,
//! and [`Friends::poll_events`] drains them from memory. Use it to keep a
//! friends panel live without re-listing on a timer. Nothing is polled until a
//! game subscribes, so a title that never does pays nothing.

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

/// How often presence is collected once a game subscribed. One loopback call
/// to a ring the desktop app already holds, so it costs no cloud traffic.
const PRESENCE_POLL: Duration = Duration::from_secs(5);

/// How long the desktop app keeps a presence event.
const DESKTOP_EVENT_TTL: Duration = Duration::from_secs(300);

const MAX_QUEUED_EVENTS: usize = 256;

/// One friend of the signed-in Arcane account, with their presence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Friend {
    /// The friend's Arcane account id — the value Arcane identifies them by.
    pub user_id: String,
    /// Their display name on Arcane.
    pub pseudo: String,
    /// Whether they are signed in to Arcane right now.
    pub online: bool,
    /// Whether they are playing **this** title right now — the title named by
    /// `ARCANE_GAME_ID`.
    pub in_game: bool,
    /// Whether [`Friend::lobby_id`] has a free slot. Check it before joining
    /// with [`crate::P2p::join`].
    pub joinable: bool,
    /// The lobby they are in, when it is a lobby of this title other than a
    /// `code` lobby, full or not. `None` otherwise, including for a lobby of
    /// another title.
    pub lobby_id: Option<String>,
    /// The title they are playing, whichever it is, or `None` when they are
    /// not in a game. `in_game` is this compared against `ARCANE_GAME_ID`;
    /// this field is what tells "online" apart from "busy in another game".
    pub playing_game_id: Option<String>,
}

/// What the Arcane desktop app knows about this player's friends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FriendList {
    /// The friends, in the order the desktop app returned them.
    pub friends: Vec<Friend>,
    /// Whether the desktop app answered from its cache because it is offline.
    /// The list is still usable — presence may simply be a few minutes old.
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

/// One thing that changed about a friend since the last drain.
///
/// Delivered by [`Friends::poll_events`], newest last. Presence is the only
/// thing a game is told about: friend requests, chat and lobbies are launcher
/// or [`crate::P2p`] concerns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FriendEvent {
    /// A friend came online, went offline, or started or stopped playing, or
    /// changed lobby.
    PresenceChanged {
        /// The friend this is about — the id [`Friend::user_id`] carries.
        user_id: String,
        /// Whether they are signed in to Arcane right now.
        online: bool,
        /// The title they are playing, or `None`.
        playing_game_id: Option<String>,
        /// Whether that title is this one.
        in_game: bool,
        /// Whether `lobby_id` has a free slot, like [`Friend::joinable`].
        joinable: bool,
        /// Their lobby of this title, like [`Friend::lobby_id`].
        lobby_id: Option<String>,
    },
    /// Presence changes were lost before this client read them, so what the
    /// game built up from earlier events may be wrong. Re-read
    /// [`Friends::list`]; nothing else is implied.
    Resync,
}

/// Whether the session thread is collecting presence changes for this game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresencePollingState {
    /// Nothing is collected: the game never called [`Friends::subscribe`], or
    /// the play session itself is off, so no thread is running to collect with.
    Off,
    /// Armed: the session thread asks for presence changes every 5 seconds.
    Active,
    /// The Arcane desktop app predates the route. Collecting stopped and will
    /// not restart for this client.
    Unavailable,
}

impl PresencePollingState {
    /// Stable wire string: `"off"`, `"active"`, `"unavailable"`.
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
    /// The last poll failed. The desktop app may have restarted with ids
    /// counting from 1 again, or another account signed in, so the cursor was
    /// dropped and the next answer opens with a resync.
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

/// What the game and the `arcane-session` thread share about presence: the
/// arming flag, the cursor into the desktop app's ring, and the queue waiting
/// to be drained.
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

    /// Let the session thread be woken on arming instead of waiting out a
    /// sleep of up to a minute.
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

    /// Start collecting, unless a `feature_unavailable` already retired it for
    /// this client.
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

    /// The queued events as C ABI JSON, and the sequence number of the last one
    /// rendered, so the caller drops exactly those once they are safely in the
    /// buffer and nothing queued in between is lost.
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
            // Takes the sequence number of the event it replaces, so `discard`
            // still sees an ordered queue.
            let seq = shared.events.front().map_or(0, |(seq, _)| seq - 1);
            shared.events.push_front((seq, FriendEvent::Resync));
        }
    }

    fn lose(&self) {
        let mut shared = self.lock();
        shared.cursor = None;
        shared.lost = true;
    }

    /// Whether this answer calls for a resync. The desktop app repeats
    /// `dropped` for as long as the cursor stays behind what it evicted, which
    /// without a new event is every poll: one resync is enough.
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

    /// How long the session thread waits before asking again.
    pub(crate) fn poll_period(&self, tick: Duration) -> Duration {
        PRESENCE_POLL.min(tick)
    }

    /// Retire collecting for good: the desktop app does not know the route.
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

/// One round of presence polling, called by the `arcane-session` thread.
///
/// Returns the failure to record on the session, if any. A
/// `feature_unavailable` is not one: it retires polling silently and shows up
/// as [`PresencePollingState::Unavailable`] in the session snapshot instead.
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
    // A resync is delivered before the events of the same answer, so a game
    // that re-reads the list still applies what came after it.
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

/// The friends accessor, borrowed from the client for one call.
///
/// Build it with [`crate::ArcaneClient::friends`]; it holds no state of its own,
/// so keeping one around buys nothing.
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

    /// This player's friends, each with `online` and `in_game`.
    ///
    /// One synchronous loopback round trip. The Arcane desktop app caches the
    /// list for 15 seconds and sets [`FriendList::stale`] when it served an
    /// older copy while offline, so calling this on a menu or a timer of a few
    /// seconds is fine — calling it per frame is not.
    ///
    /// # Errors
    ///
    /// `not_authenticated` when nobody is signed in, `network_required` under
    /// `ARCANE_OFFLINE_ONLY` (raised before any call), `arcane_unavailable` when
    /// the desktop app is not running, `feature_unavailable` when it predates
    /// the route.
    pub fn list(&self) -> Result<FriendList, SdkError> {
        self.guard_offline("Listing friends")?;

        let response: WireFriendList =
            get_json(FRIENDS_PATH, CALL_TIMEOUT).map_err(DesktopCall::into_sdk_error)?;

        Ok(map_list(response, self.game_id))
    }

    /// Ask another player to be friends on Arcane — typically someone met in
    /// a lobby, whose id is [`crate::LobbyMember::user_id`].
    ///
    /// The request shows up in their launcher, where they accept or decline
    /// it. One synchronous loopback round trip.
    ///
    /// # Errors
    ///
    /// `invalid_argument` for a malformed id or for this player's own id
    /// (raised before any call), `user_not_found`, `already_friends` when you
    /// are friends or a request is already pending either way, plus the codes
    /// of [`Friends::list`].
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

    /// Start collecting presence changes on the background session thread.
    ///
    /// Call it once, when your friends UI opens. From then on the
    /// `arcane-session` thread asks the Arcane desktop app what changed every
    /// 5 seconds, and [`Friends::poll_events`] hands you the result. Calling
    /// it again is free.
    ///
    /// This never blocks and never fails: if the desktop app predates the
    /// route, collecting retires itself silently and
    /// [`crate::SessionSnapshot::friend_events`] reports
    /// [`PresencePollingState::Unavailable`]. Under `ARCANE_OFFLINE_ONLY`, or
    /// with the play session off, there is no thread to collect with and the
    /// state stays [`PresencePollingState::Off`].
    pub fn subscribe(&self) {
        self.state.arm();
    }

    /// Take every presence change collected since the last call, oldest first.
    ///
    /// Reads memory only — no I/O, no failure, no callback and no extra
    /// thread — so it is safe to call from a UI tick. Events accumulate only
    /// once the game has called [`Friends::subscribe`]; without it this is
    /// always empty.
    ///
    /// At most 256 events are kept. Beyond that the oldest are dropped and a
    /// [`FriendEvent::Resync`] arrives in their place, meaning: re-read
    /// [`Friends::list`], your picture may have drifted.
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

/// A game never sees a lobby of another title.
fn own_title_lobby(
    in_game: bool,
    joinable: bool,
    lobby_id: Option<String>,
) -> (bool, Option<String>) {
    let lobby_id = lobby_id.filter(|id| in_game && !id.is_empty());
    (joinable && lobby_id.is_some(), lobby_id)
}

/// A friend is in this game when the title they are playing is this title.
fn is_in_game(playing_game_id: Option<&str>, game_id: &str) -> bool {
    playing_game_id == Some(game_id)
}

/// The C ABI rendering, in the field order the header and the docs promise —
/// which `serde_json::json!` would not keep, as it sorts its keys.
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

/// The C ABI rendering: an object with an `events` array, the same envelope as
/// the lobby feed, so an engine binding reads both the same way.
#[derive(Serialize)]
struct JsonEvents<'a> {
    events: Vec<JsonEvent<'a>>,
}

/// One event, in the field order the header promises.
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
        // Online, playing, but not here — the case `in_game` alone cannot tell.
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
