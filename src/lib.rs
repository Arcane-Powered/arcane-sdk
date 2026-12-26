//! Arcane game SDK core: build one [`ArcaneClient`] at launch.
//!
//! ```no_run
//! use arcane_sdk::ArcaneClient;
//!
//! let client = ArcaneClient::init("9a1f8c3e-4b27-4d1a-9f6e-2c8b5d70a413")?;
//! if client.is_owned() {
//!     client.achievements().unlock("first-blood")?;
//! }
//! # Ok::<(), arcane_sdk::SdkError>(())
//! ```
//!
//! Failures are [`SdkError`]; match on [`code`](SdkError::code).

mod achievements;
mod client;
mod desktop;
mod device;
mod error;
mod friends;
mod net;
mod p2p;
mod paths;
mod proof;
mod saves;
mod session;
mod ticket;

pub use achievements::{Achievement, Achievements, Unlock, MAX_ACHIEVEMENT_KEY_LEN};
pub use client::{ArcaneClient, MAX_GAME_ID_LEN};
pub use error::{ErrorCode, OwnershipStatus, SdkError};
pub use friends::{Friend, FriendEvent, FriendList, Friends, PresencePollingState};
pub use net::{
    Channel, Net, NetEvent, NetMessage, NetOptions, Peer, Route, MAX_RELIABLE_MESSAGE, MAX_UNRELIABLE_MESSAGE,
};
pub use p2p::{
    HostLeave, Lobby, LobbyEvent, LobbyMember, LobbyOptions, LobbyPollingState, LobbyQuery, LobbySummary, P2p,
    Visibility, JOIN_CODE_LEN, MAX_LOBBY_METADATA_BYTES, MAX_LOBBY_METADATA_KEY_LEN, MAX_LOBBY_METADATA_PAIRS,
    MAX_LOBBY_METADATA_VALUE_LEN, MAX_LOBBY_PAYLOAD_LEN, MAX_LOBBY_SEARCH_RESULTS,
};
pub use saves::{
    SaveFlush, SaveSlot, SaveStatus, SaveSyncState, Saves, MAX_SAVE_SLOTS, MAX_SAVE_SLOT_BYTES,
    MAX_SAVE_SLOT_LEN,
};
pub use session::{SessionSnapshot, TrackingState};

pub mod ffi;
