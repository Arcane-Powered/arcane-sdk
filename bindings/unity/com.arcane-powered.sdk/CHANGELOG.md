# Changelog

This package tracks the version of the native SDK it wraps.

## 0.22.0

### Changed

- Breaking: `Arcane.Init` and `Arcane.TryInit` take the game id. With
  `AutoInitialize`, declare it with `Arcane.DeclareGame`.
- Breaking: the Editor game id setting and `ArcaneErrorCode.MissingGameId` are
  gone. An `ARCANE_GAME_ID` that differs from the id in code fails with
  `InvalidGameId`.
- Breaking: the SDK no longer reads signing keys from the player's disk.
- Breaking: the C export `arcane_sdk_init` is now `arcane_sdk_init_game`.
  Rebuild the native plugin.
- A declared game is checked even with `AutoInitialize` off.
- A title sold without DRM needs no other call: Arcane adds a proof file, and
  `Arcane.DisconnectedReason` says why the game runs without Arcane.

## 0.21.0

### Changed

- Breaking: a title with DRM turned off now needs a signed offline ticket with
  `drm: false` and `own: true`. Without one, `Init` fails with `ticket_missing`.
  It needs an Arcane desktop app that issues such tickets.
- The offline ticket is bound to the machine on every OS, Proton and Wine
  included, which read the host Linux machine id.
- Environment variable overrides are ignored unless the SDK was built with the
  `dev-overrides` feature.

## 0.20.1

### Fixed

- The coop network closes with the reason `host_changed` when the lobby changed
  host, as documented. It said `desktop_closed`. It needs an Arcane desktop app
  that gives the reason; with an older one, use `Arcane.Lobbies.HostChanged`.
- The Lobbies sample no longer brings back a lobby the player left while it was
  being read.

## 0.20.0

### Added

- The host leaves, transfer or close. `ArcaneLobbyOptions.HostLeave` takes
  `ArcaneHostLeave.Close` (the default: the lobby ends when its host leaves) or
  `ArcaneHostLeave.Transfer` (the longest-standing member still in the game
  becomes host, and the lobby closes when nobody is left). `ArcaneLobby.HostLeave`
  reads it back. Check it after creating: an older Arcane desktop app ignores
  `Transfer`, answers `Close`, and the lobby ends with its host.
- `Arcane.Lobbies.HostChanged` (`ArcaneLobbyEventType.HostChanged`): the new host
  is in `UserId`. The members get `MemberLeft` for the old host first.
  `Close` always ends a lobby, whatever its setting.
- The coop network goes through the host, so a host change closes it with the
  reason `host_changed`. Open it again on the same lobby. The state of the match
  is the game's own business.
- C ABI: `arcane_sdk_lobby_create_json` takes `"host_leave"`; the lobby JSON
  carries it, and the events JSON has `host_changed`. No new function.
- Rust: `HostLeave`, `LobbyOptions::host_leave`, `Lobby::host_leave`,
  `LobbyEvent::HostChanged`. JavaScript: `hostLeave` and the `host_changed`
  event. Unreal: `HostLeave` and the `HostChanged` lobby event.

### Changed

- Breaking in Rust: `LobbyOptions` and `Lobby` gain a field and `LobbyEvent` a
  variant, so struct literals and exhaustive matches need updating.
  `create_lobby` is unchanged.
- "There is no host migration" is no longer true. It still holds for the default.

## 0.19.2

### Fixed

- Lobby events reach the game: invitations, members who join or leave, closed
  and updated lobbies. The SDK refused the answer of the Arcane desktop app,
  which sent event ids as numbers.
- An invitation reaches a player who is in no lobby yet within about 5 seconds,
  instead of up to a minute.
- "Join" in the launcher reaches a game that is already running, even when only
  the join code is known. `LobbyId` is then empty: use `JoinCode`.

## 0.19.1

### Fixed

- Live friend presence no longer stops after `Arcane.Refresh()`.
- `Arcane.Friends.Subscribe()` starts collecting at once. It could wait for up
  to a minute when it raced the SDK's background thread.
- The Lobbies sample subscribes to presence once the SDK is initialised, and
  handles the friends `ResyncRequested`.

### Changed

- C ABI: `arcane_sdk_friends_subscribe` returns `1` instead of `-1` before
  init, like every other action.

## 0.19.0

### Added

- **Live friend presence.** Call `Arcane.Friends.Subscribe()` once and handle
  `PresenceChanged`: a friend who comes online, goes offline, starts or stops
  playing, or changes lobby is reported within about 5 seconds, on the main
  thread. `ResyncRequested` means changes were lost: call `List` again, and
  keep applying the events that follow.
  `PollEvents` drains the same queue by hand.
- `ArcaneFriend.PlayingGameId`, the title a friend is in, whichever it is.
- `ArcaneSessionInfo.FriendEvents`, the state of the presence feed.

### Fixed

- The macOS native plugin built by `build-plugins.sh` loads again on recent
  macOS, instead of failing with `plugin_missing`.

## 0.15.0

No change to the C# API: this release adds `@arcane/sdk-web`, the binding for HTML5
games, next to this package.

## 0.14.0

### Added

- **Coop network.** `Arcane.Net` carries reliable and unreliable messages
  between the members of a lobby with no port to open: the Arcane desktop app
  connects the players directly, or through Arcane's relay when it has to.
  `Open`, `Send`, `Receive` (allocation-free into your own buffer),
  `TryReceive`, `Close`, and the `PeerConnected`, `QualityChanged`,
  `PeerDisconnected`, `RelayRefused` and `Closed` events, raised every frame by
  the runtime once the network is open. `Open(lobbyId, allowRelay: false)`
  keeps every link direct.
- `ArcaneErrorCode.NotInLobby` and `ArcaneErrorCode.NoOpenSession`.

### Changed

- Needs an Arcane desktop build with the coop network routes for `Arcane.Net`;
  an older one answers `feature_unavailable`.

## 0.13.0

### Added

- **Join a friend.** `ArcaneFriend.Joinable` and `ArcaneFriend.LobbyId` say when
  a friend is in a lobby of this title other than a code lobby, and whether it
  has a free slot; pass the id of a joinable one to `Arcane.Lobbies.Join`.
- **Friend requests from the game.** `Arcane.Friends.SendRequest(userId)` (and `SendRequestAsync`) asks
  someone met in a lobby to be friends; the request waits in their launcher.
- `ArcaneErrorCode.UserNotFound` and `ArcaneErrorCode.AlreadyFriends`.

### Changed

- Needs an Arcane desktop build with the friend request route for
  `SendRequest`; an older one answers `feature_unavailable`, and its friends
  list reads every friend as not joinable.

## 0.12.0

### Added

- **Public lobbies.** `ArcaneLobbyVisibility.Public` lists a lobby to every
  player who owns the game. `Arcane.Lobbies.Search(ArcaneLobbyQuery)` finds
  them, friends' lobbies first, filtered on metadata.
- **Lobby metadata.** Up to 16 key/value pairs on a lobby, set at creation with
  `Arcane.Lobbies.Create(ArcaneLobbyOptions)` and replaced by the host with
  `SetMetadata`. Members get the new `LobbyUpdated` event; `ArcaneLobby.Metadata`
  and `ArcaneLobbyEvent.Metadata` carry it.
- `ArcaneErrorCode.NotHost` and `ArcaneErrorCode.RateLimited`.
- **Tools ▸ Arcane Powered ▸ Install native plugins** downloads the prebuilt
  Windows, macOS and Linux libraries of this version from its GitHub release.
  Building them with Rust is no longer required.

### Changed

- A panic inside the native library is caught at the C boundary and returned as
  an `internal` error instead of aborting the engine.
- Needs an Arcane desktop build with the lobby search and metadata routes for
  the new calls; an older one answers `feature_unavailable`.

### Fixed

- **Every game call failed against a current desktop app.** The SDK now sends
  the `ARCANE_SDK_TOKEN` the desktop gives each launch as a bearer token, and a
  JSON content type on POSTs without a body. Before, the desktop refused them
  with `sdk_token_required` or `415`.

## 0.11.0

### Fixed

- **Ownership checks failed on every machine.** The SDK derived its device
  fingerprint from a random local UUID while the Arcane desktop app derived the
  one it binds a ticket to from the account key, so no ticket could ever match
  and `Arcane.Ownership` reported `device_mismatch` for every DRM-enabled title.
  The desktop now publishes the public key fingerprints and the SDK rehashes
  them itself. Needs an Arcane desktop build from the same release.
- The `dev` claim is read as a string *or* a list, which is what the backend
  mints so that rotating an account key does not invalidate cached tickets.

### Changed

- **A launch always mints a fresh ticket.** `init` asks the desktop app first
  instead of trusting the cached ticket, and falls back to the cache only when
  the desktop says it cannot reach the cloud. A key rotated since the ticket was
  minted no longer locks a player out of a title they own.
- `Arcane.DeviceHash` is per machine **and** per account: the same machine
  reports a different value for a different signed-in account, and it is the
  fingerprint the ticket was actually minted for.

## 0.10.0

First release.

- `Arcane` — a static façade over the whole C ABI: ownership, identity, the play
  session, achievements, friends and lobbies.
- `ArcaneRuntime` — initialises before the first scene, counts frames, reports
  graphics settings, pumps lobby events onto the main thread, and ends the
  session on quit and on leaving play mode.
- `ArcaneSettings` — every one of those jobs as a checkbox, plus the game id and
  account the Editor runs under, which the package puts in the process
  environment where the native SDK reads them.
- `ArcaneError` — the SDK's stable codes as an enum, with the hint and context
  behind them. A code newer than this package keeps its wire string.
- `Try…` / throwing pairs for everything that can fail, and `…Async` twins for
  everything that blocks on the Arcane desktop app.
- Lobby payloads as `byte[]`; the base64 the C ABI wants never reaches your code.
- An importer that points each native plugin at the platform it was built for.
