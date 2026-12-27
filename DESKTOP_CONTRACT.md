# Arcane desktop ↔ SDK contract

What the Arcane Powered desktop app must provide for `arcane-sdk` to work.

This is an **internal** contract between the launcher and the SDK. It is
deliberately not on the Mintlify docs site — games never call these endpoints
directly, and documenting them as game APIs would invite exactly that.

The SDK is written so it **works with today's desktop build without any change**,
with two exceptions, both of which the desktop must provide or no DRM-enabled
game can start: §0, the ids a launched game identifies itself with, and §12, the
device fingerprints it verifies its ticket against. Everything else marked *new*
is additive: absent fields simply leave the corresponding client state as `None`.

---

## 0. Launch environment — the ids the game is started with

**Status: new, required.**

The desktop app sets both variables on the game process when it launches a game
(`launch_owned_game_impl`):

```
ARCANE_GAME_ID={game_id}
ARCANE_USER_ID={user_id}
ARCANE_SDK_TOKEN={token}
```

- `{game_id}` is the same value the desktop puts in the `{game_id}` path segment
  of every route below.
- `{user_id}` is the cloud account id — the same value that names
  `tickets/{user_id}/` and that `session.json` records. It is **not** the auth
  `sub`.
- `{token}` is a per-launch secret bound to `{game_id}`. The desktop refuses every
  `/v1/games/{game_id}/…` and `/v1/friends` call that does not carry it as
  `Authorization: Bearer {token}` (`401 sdk_token_required`, `403 sdk_token_mismatch`
  for another game's token). The SDK sends it on every loopback call when the
  variable is set; a game started outside Arcane has none and gets those refusals.
- All three are set on the "Join" launch path too; nothing else about that path changes.

`ArcaneClient::init` takes the game id written in the game's code. A developer
running a build by hand needs no `ARCANE_GAME_ID`.

### How the SDK behaves for each state

| State | SDK behaviour |
|---|---|
| `ARCANE_GAME_ID` equal to the id in code, unset or empty | The id in code is checked, and is what `game_id()` reports. |
| `ARCANE_GAME_ID` different from the id in code | `invalid_game_id`, naming both. Raised before any filesystem or network work. |
| `ARCANE_USER_ID` set | Reads exactly `tickets/{user_id}/{game_id}.ticket`, **no fallback**. `user_id()` comes from the verified ticket. |
| `ARCANE_USER_ID` unset or malformed | Ignored. The SDK falls back to `session.json`, then to scanning `tickets/*/` (§1). |

`ARCANE_USER_ID` selects a **file**, never a right: the ticket it points at is
verified in full (signature, `gid`, `dev`), so a forged value grants nothing.
See §6.

---

## 1. `session.json` — required for correct multi-account behaviour

**Status: new. Required alongside §0: it is what the SDK falls back to offline,
and when a developer runs a build without `ARCANE_USER_ID`.**

```
{app_data}/Arcane Powered/drm/session.json
```

```json
{ "user_id": "3f2a…", "updated_at": 1786480000 }
```

- Written **on sign-in**, with the account's cloud user id.
- Rewritten **on sign-out** with `"user_id": null` (or the key omitted).
- Must be kept in sync with `tickets/{user_id}/`.

### Why

The SDK cannot ask the desktop who is signed in while **offline**, and offline is
exactly when the ownership ticket matters. `session.json` is the only offline
source of truth.

Without it the SDK falls back to scanning `tickets/*/` for a matching ticket —
which is what the pre-0.4 SDK always did, and it is wrong on a shared machine:

> User A buys the title and signs out. User B signs in. A's ticket is still on
> disk, the scan finds it first, and B plays on A's entitlement. The ticket is
> correctly signed and correctly bound to the device, so nothing rejects it.

### How the SDK behaves for each state

Consulted only when `ARCANE_USER_ID` (§0) named no account.

| `session.json` | SDK behaviour |
|---|---|
| Names a user | Reads exactly `tickets/{user_id}/{game_id}.ticket`. **No fallback** — another account's ticket must never satisfy this one. |
| Present, `user_id` null/empty | `not_authenticated` — nobody is signed in, so no ownership can be attributed. |
| Absent (older desktop) | Scans `tickets/*/`. Exactly one match is used. Several matches → `ambiguous_session` rather than a guess. |

---

## 2. `GET /v1/health` — add `user_id`

**Status: new field, additive.**

```json
{ "ok": true, "authenticated": true, "user_id": "3f2a…" }
```

`user_id` is *optional*. The SDK does not read it.

Existing fields are unchanged and still required:

- `ok` — the loopback SDK server is healthy. `false` → SDK returns `arcane_unavailable`.
- `authenticated` — somebody is signed in. `false` → SDK returns `not_authenticated`
  **before** it sends the refresh request.

---

## 3. `POST /v1/games/{game_id}/ownership/refresh` — add `user_id`

**Status: new field, additive. The route itself is now on the critical path of
every launch, not just of a launch with a cold cache.**

The SDK sends no request body.

### When the SDK calls it

`init` calls this **first**, before it looks at any cached ticket. A game is
started by the desktop app, and minting a fresh ticket is what that launch is
for — so the desktop is a precondition here, not a fallback.

The cached ticket answers exactly one case: this route returns `offline` (or the
cloud is unreachable), meaning the desktop app is running but cannot reach the
cloud. Then `init` verifies the ticket the last launch left on disk, in full.
Every other failure stops the launch — `not_owned` and `not_authenticated` are
answers rather than gaps, and `arcane_unavailable` means the desktop never spoke.

Two things follow for the desktop app:

- **Mint on launch, not in the background.** A ticket should reach
  `tickets/{user_id}/{game_id}.ticket` as part of starting a game, and not
  otherwise. Sweeping the cache to keep it warm when connectivity returns is no
  longer wanted: it writes tickets for titles nobody is playing, which is the
  opposite of "the cache is the offline fallback for a launch that happened".
- **An offline launch must still start the game.** Failing the launch because
  the cloud is unreachable defeats the fallback: the desktop cannot mint, so it
  should start the game anyway and let the SDK verify the cached ticket. Only a
  real refusal — `not_owned`, `not_authenticated` — should stop a launch.

  When it starts a game without a fresh answer, `ARCANE_USER_ID` (§0) has no
  refresh response to come from; the signed-in session id is the right fallback,
  and omitting the variable is better than guessing, since the SDK then resolves
  the account from `session.json` itself.

### Success (2xx)

```json
{
  "ok": true,
  "drm_enabled": true,
  "user_id": "3f2a…",
  "game_id": "canonical-title-id"
}
```

| Field | Required | Meaning |
|---|---|---|
| `ok` | yes | Refresh completed. |
| `drm_enabled` | yes | Whether this title enforces DRM. |
| `user_id` | *new*, optional | Signed-in account. The SDK ignores it. |
| `game_id` | optional | Echo of the `{game_id}` path segment. The SDK ignores it: `ArcaneClient::game_id()` is the id passed to `init`. |

Two behaviours worth knowing:

- `ok: false` **with** `drm_enabled: true` → the SDK fails with `ticket_invalid`.
- `ok: false` **with** `drm_enabled: false` → treated as success.
- A title with DRM off is **not** trusted from `flags/{game_id}.json` alone. The
  desktop must also write a signed ticket whose claims are `own: true` and
  `drm: false`; the SDK verifies it like any other ticket and then resolves to
  `DrmDisabled`. With no such ticket the SDK fails with `ticket_missing`. A
  ticket with `drm: false` and `own: false` is rejected. This needs the desktop
  and backend of arcane-powered-mvp#427.

### Failure (non-2xx)

```json
{ "error": "not_owned", "message": "This account does not own the requested game." }
```

`error` must be one of the codes below. `message` is developer-facing detail and
is carried into the SDK error's `context.detail`.

| `error` | SDK code | Retryable |
|---|---|---|
| `not_owned` | `not_owned` | no |
| `offline` | `network_required` | yes |
| `not_authenticated` | `not_authenticated` | yes |
| `access_expired` | `access_expired` | no |
| `not_released` | `not_released` | no |
| `demo_build_required` | `demo_build_required` | no |
| `game_not_found` | `ticket_invalid` | no |
| `cloud_unreachable` | `network_required` | yes |
| `cloud_error` | `network_required` | yes |
| `internal` | `internal` | no |
| *anything else* | `ticket_invalid`, with the original string in `context.desktop_error` | no |

`access_expired` (a free-period copy whose access ended), `not_released` (a
pre-order copy before the release date) and `demo_build_required` (a demo copy
with the full build installed) are `403`s of the cloud DRM ticket route. The
desktop must forward them as `error` unchanged; the DRM ticket of a free-period
copy also carries `acc: "trial"`, which the SDK reads as `is_trial()`.

New `error` values are safe to introduce: an older SDK degrades to
`ticket_invalid` and preserves the original code in its error context.

---

## 4. Deep link

```
arcane-powered://sdk/ownership?game_id={game_id}
```

Opened when the loopback is not reachable. The SDK then polls `/v1/health` every
400 ms for up to 25 s before giving up with `arcane_unavailable`.

With a valid DRM-free proof (§5.1) the SDK never opens it: it probes
`/v1/health` once, allows it 1 s, and starts disconnected when nothing answers.
When the app does answer, the calls are those of a DRM title.

The game id is interpolated raw, but the SDK validates it against
`[A-Za-z0-9_.-]{1,256}` before any URL is built, so it cannot carry a query
separator, a path traversal, or whitespace.

---

## 5. On-disk layout the SDK reads

```
{app_data}/Arcane Powered/drm/
├── jwks.json                               read by `dev-overrides` builds only
├── session.json                            written by the desktop  ← new
├── device/{user_id}.json                   written by the desktop  ← new, see §12
├── flags/{game_id}.json                    { "drm_enabled": bool }  not read by the SDK
└── tickets/{user_id}/{game_id}.ticket
```

The SDK writes nothing under this root. It used to keep a `machine_id` file here
and hash it into a device fingerprint; that file is now unused and can be
deleted. §12 says what replaced it and why.

Ticket file:

```json
{
  "ticket": "<ES256 JWT>",
  "cached_at": "2026-01-01T00:00:00Z",
  "expires_at": "2027-01-01T00:00:00Z",
  "game_id": "canonical-title-id",
  "user_id": "3f2a…",
  "device_hash": "…",
  "drm_enabled": true,
  "last_seen_wall_time": 1786480000
}
```

The SDK reads `user_id` from this file to populate the client, so it should be
filled even when `drm_enabled` is `false`. `game_id` stays in the layout for the
desktop's own use; the SDK does not read it, since the game passes its id to
`init`.

`device_hash` is **not enforced**. It is unsigned, so it proves nothing the `dev`
claim does not, and it may legitimately hold a fingerprint the account is not
presenting right now. Keep writing it — it is useful in a bug report — but the
signed claim is what decides.

JWT claims enforced by the SDK: `gid` must equal the game id passed to `init`,
`own` must be `true`, `dev` must name one of the fingerprints of §12, `iss` =
`arcane-drm`, `aud` = `arcane-game-sdk`, ES256, ±300 s skew on `iat`/`nbf`/`exp`.

`dev` is accepted as **either a string or an array of strings**. The backend
mints an array — every fingerprint the account could present when the ticket was
issued, so a later key rotation does not invalidate a ticket already on a
player's disk — and older backends minted a bare string. The check passes when
any claimed fingerprint matches any of §12's, compared case-insensitively; an
empty array matches nothing. `device_hash()` then reports the fingerprint that
actually matched, not the first one either side listed.

### 5.1 DRM-free proof

For a title sold without DRM, the server answers `drm_free_proof` on the ticket
routes and the desktop writes it to `arcane-drm-free.jwt` at the root of the
install folder: plain text, one JWT.

- Header: `alg` `ES256`, `kid`, `typ` `JWT`.
- Claims: `iss` `arcane-drm`, `aud` `arcane-drm-free`, `gid` the game id,
  `drm` `false`, `iat`. No `exp`, no `sub`.
- The SDK looks in the folder of the running executable, then up to 6 parents.
  For an AppImage it then looks in the AppImage file's folder, then up to 6
  parents.
  The first valid file wins. A file over 16 KiB is ignored.
- An invalid file is ignored. If `init` then fails, the error context carries
  `drm_free_proof` with the reason.
- The key that signs it must be one the SDK was built with (§5.2).

### 5.2 Signing keys

Tickets and proofs are checked against keys compiled into the SDK: the
production key, or `ARCANE_PINNED_DRM_JWKS_JSON` at build time for another
environment. A normal build never reads `jwks.json`. A build with the
`dev-overrides` feature does. An unknown `kid` is `ticket_invalid`: rotating the
production key needs a game update first.

---

## 6. Not in scope: verifying the calling process

The game id is **not a secret and is not a credential**. It is a public
identifier — it names a title, exactly like the `{game_id}` already in every
route above — and knowing it grants nothing. The same holds for the
`ARCANE_USER_ID` of §0: it names which cached ticket to open, and the ticket
itself is what is verified. Ownership is proven by the signed
ownership ticket alone: an ES256 JWT minted by the backend, bound to an account
and to a device, which no caller can forge from the id. A desktop build must
never treat the id in a request as evidence of anything beyond which title is
being asked about.

The SDK does **not** attempt to prove that the process calling the loopback is
the game matching the game id, and it should not: any secret compiled into a
game binary is extractable, and an attacker can simply patch out the init call.
Real enforcement belongs on the server, where entitlement checks cannot be
edited by the client.

The desktop loopback checks every caller: `Host` must be `127.0.0.1:39284` or
`localhost:39284`, a request carrying `Origin` or `Sec-Fetch-*` is refused, every
POST needs `Content-Type: application/json` even with no body (`415`), and every
`/v1/games/{game_id}/**` and `/v1/friends*` route needs
`Authorization: Bearer <ARCANE_SDK_TOKEN>` (`401 sdk_token_required`,
`403 sdk_token_mismatch`). The SDK sends the token on every call when the
variable is set and a JSON content type on every POST; a refused token reads as
`arcane_unavailable`.

---

## 7. Environment read by the SDK

| Variable | Effect |
|---|---|
| `ARCANE_GAME_ID` | Must match the id passed to `init` when set (§0). *Set by the desktop.* |
| `ARCANE_USER_ID` | The account whose ticket to read (§0). *Set by the desktop; a developer may set it by hand.* |
| `ARCANE_SDK_TOKEN` | The per-launch secret sent as `Authorization: Bearer` on every loopback call (§6). *Set by the desktop; a game started by hand has none and cannot reach the game routes.* |
| `ARCANE_DRM_ROOT` | Replaces `{app_data}/Arcane Powered/drm`. |
| `ARCANE_SDK_PORT` | Replaces the loopback port `39284`. |
| `ARCANE_DRM_FREE_PROOF` | Path of the only DRM-free proof file to read. |
| `ARCANE_OFFLINE_ONLY` | `1`/`true`: never contact or launch the desktop app, so the cached ticket decides. Dev builds only (`dev-overrides`). Also disables the session thread entirely. |
| `ARCANE_SESSION_TICK_MS` | Replaces the 60 s session heartbeat period, so a test does not have to wait a minute. Does not change the FPS window schedule. |

The last five are developer/QA overrides and must never be set by a shipped game.
The first three are the launch environment, and are expected in production.

The five overrides are compiled in only with the `dev-overrides` cargo feature.
A normal build ignores them, so setting them in production has no effect.

The `mid` claim is the machine hash `hex(sha256("arcane-machine-v1:" + id)[..16])`
where `id` is the trimmed OS machine id: `/etc/machine-id` (then
`/var/lib/dbus/machine-id`) on Linux, the `IOPlatformUUID` from `ioreg` on macOS,
`HKLM\SOFTWARE\Microsoft\Cryptography\MachineGuid` on Windows. A Windows
process running under Wine or Proton uses the host Linux id, read from
`Z:\etc\machine-id` (then `Z:\var\lib\dbus\machine-id`); when neither file can
be read it falls back to `MachineGuid`.

A ticket carrying a non-empty `mid` is checked against the local id. When the
local id cannot be read, the check fails with `device_mismatch` on the offline and
cached-ticket path (including the fallback taken when the desktop reports the
cloud as unreachable). It is tolerated only immediately after the desktop has
completed an online refresh during the same launch.

---

## 8. Game sessions

**Status: new. Required for playtime and FPS; absent routes degrade, they never fail `init`.**

All routes are on `http://127.0.0.1:39284`, JSON bodies, `{ "error", "message", "details?" }`
error bodies as everywhere else. The SDK maps a `404` **without** a JSON body
(unknown route, desktop too old) to `feature_unavailable`.

```
POST /v1/games/{game_id}/session/start
→ 200 { "session_id": "uuid", "user_id": "…", "game_id": "…", "fps_sampling": true }
→ 401 not_authenticated · 403 not_owned · 404 game_not_found

POST /v1/games/{game_id}/session/heartbeat
{ "session_id": "uuid", "seconds": 120,
  "samples": [ { "sample_id": "uuid", "taken_at": 1786480000, "fps_avg": 59.8,
                 "window_seconds": 30, "frames": 1794,
                 "resolution": "2560x1440", "graphics_preset": "high" } ] }
→ 200 { "ok": true, "fps_sampling": true }
→ 404 unknown_session (the desktop expired the session → the SDK starts a new one)

POST /v1/games/{game_id}/session/end
{ "session_id": "uuid", "seconds": 1830, "samples": [ … ] }
→ 200 { "ok": true }
```

- `seconds` is **cumulative since the start of the session**, not a delta: a lost or
  replayed heartbeat changes nothing, the desktop keeps the max.
- `samples`: the windows closed since the last **acknowledged** heartbeat (usually 0
  or 1). Each sample carries a `sample_id` generated by the SDK so the desktop and
  the backend can deduplicate a re-send. `[]` when `frame()` is never called or when
  `fps_sampling` is `false`.
- `resolution` / `graphics_preset`: optional, the value of `set_graphics()` at the
  time of the window. Omitted when the game never called it.
- `fps_sampling` reflects the player's setting in the desktop app; the SDK applies it
  as soon as it reads the response.
- The desktop expires a session after 3 missed heartbeats (180 s) and flushes what it
  has.

### What the SDK does around this

| Situation | SDK behaviour |
|---|---|
| Desktop unreachable at `init` | `init` still succeeds on ownership alone. Tracking is `Pending`, `session/start` is retried every 60 s. The deep link is **never** opened for a session. |
| Desktop older than these routes | `404` without a JSON body → `feature_unavailable`, tracking stays `Pending`, retried silently. |
| `unknown_session` on a heartbeat | The SDK drops the session id and starts a new session immediately. |
| Never reachable for the whole run | That session's playtime is lost. The SDK buffers nothing on disk. |

---

## 9. Achievements

**Status: new. Absent routes degrade to `feature_unavailable`; they never fail `init`.**

Same conventions as §8: `http://127.0.0.1:39284`, JSON bodies, `{ "error", "message",
"details?" }` error bodies. A `404` **without** a JSON body (unknown route, desktop too
old) maps to `feature_unavailable`.

```
GET /v1/games/{game_id}/achievements
→ 200 { "achievements": [ { "key": "first_blood", "title": "…", "description": "…",
         "icon_url": "…|null", "hidden": false, "unlocked_at": "2026-…|null" } ] }

POST /v1/games/{game_id}/achievements/{key}/unlock
→ 200 { "key": "first_blood", "unlocked_at": "…", "already_unlocked": false, "queued": false }
→ 404 unknown_achievement · 403 not_owned
```

- `unlocked_at` is RFC 3339 on the wire. The SDK exposes it as a Unix timestamp
  (`i64`); a timestamp it cannot parse reads as "still locked" rather than a wrong date.
- `queued: true` means the desktop app is offline and has stored the unlock for later.
  The SDK treats it as a success and updates its cache.
- The unlock is **idempotent**: a repeat answers `200` with `already_unlocked: true`,
  carrying the original `unlocked_at`. A game may call it every time its condition holds.
- `{key}` is interpolated raw, and the SDK validates it against the same charset the
  backend and the desktop enforce — `^[a-z0-9_.-]{1,64}$`, minus keys made only of dots
  (`.`, `..`) which an HTTP client would normalise into a different route — before
  building the URL, so an invalid key never leaves the process (`invalid_argument`).
  A `400 invalid_key` from the desktop maps to the same code.
- Both calls are synchronous on the calling thread, one round trip each. The SDK never
  polls achievements in the background and never opens the deep link for them.
- `GET /achievements` is not required to reflect an unlock that is still queued, so a
  game that lists right after an offline unlock may see that key locked again until the
  queue drains. The SDK's own cache keeps the unlock until the next `list`.

### What the SDK does around this

| Situation | SDK behaviour |
|---|---|
| Desktop unreachable | `arcane_unavailable` on both calls. Nothing is retried, nothing is buffered on disk |
| Desktop older than these routes | Bare `404` → `feature_unavailable` |
| `404 unknown_achievement` | `unknown_achievement`, with the key in the error context |
| `ARCANE_OFFLINE_ONLY` set | `network_required`, raised before any call |
| `list` never called | `is_unlocked` answers `None` — the SDK does not guess |

---

## 10. Friends

**Status: new. Absent routes degrade to `feature_unavailable`; they never fail `init`.**

Same conventions as §8 and §9: `http://127.0.0.1:39284`, JSON bodies, `{ "error",
"message", "details?" }` error bodies. A `404` **without** a JSON body (unknown route,
desktop too old) maps to `feature_unavailable`.

```
GET /v1/friends
→ 200 { "friends": [ { "user_id": "…", "pseudo": "…", "online": true,
         "playing_game_id": "…|null", "joinable": false, "lobby_id": "…|null" } ],
       "stale": false }
→ 401 not_authenticated

POST /v1/friends/requests { "user_id": "<uuid>" }
→ 200 { "ok": true }
→ 400 invalid_request · 400 friend_request_self · 404 user_not_found
→ 409 already_friends · 401 not_authenticated

GET /v1/friends/events?after={cursor}
→ 200 { "events": [ { "id": 12, "type": "presence", "user_id": "…", "online": true,
         "playing_game_id": "…|null", "joinable": false, "lobby_id": "…|null" } ],
       "cursor": 12, "dropped": false }
→ 401 not_authenticated
```

- The route is **not** scoped to a title: it answers for the signed-in account, and the
  SDK derives `in_game = playing_game_id == game_id()` per friend, where `game_id()` is
  the id passed to `init`.
- `stale: true` means the desktop app is offline and served its own cache. The SDK
  passes it through as `FriendList::stale`; it is a successful answer, not an error.
- The desktop app caches the list for 15 seconds. The SDK caches nothing and calls the
  route every time the game asks, so the cache is the desktop's to size.
- `playing_game_id` is the `game_id` of the title the friend is playing — the same value
  the desktop puts in `ARCANE_GAME_ID` and the SDK puts in the `{game_id}` routes. The desktop sets
  that presence itself, so nothing here depends on the game.
- `lobby_id` and `joinable` mirror the friend's presence: set while they are online in a
  lobby of any visibility but `code`, `joinable` while it has a free slot. The desktop app sends them for any title; the SDK keeps them only when
  `in_game`, so a game never sees a lobby of another title. The same holds for events.
- `POST /v1/friends/requests` relays to cloud `POST /friends/request { user_id }`. The
  request shows in the other player's launcher; accepting, chat and the overlay stay
  launcher flows.
- `GET /v1/friends` and the request are one synchronous round trip on the calling thread,
  and the SDK never opens the deep link for them.
- `GET /v1/friends/events` is the presence queue the desktop keeps per signed-in account,
  fed by the `presence` WebSocket events: 256 events at most, each kept 5 minutes.
  `after` is the last `id` read (0 or absent for everything still queued); `dropped` is
  `true` when events newer than `after` were already evicted, and the caller should read
  `/v1/friends` again. The web bridge reads it (§14), and so does the native SDK.
- The native SDK polls it only once the game called `friends().subscribe()`, never because
  of `list()`, every 5 seconds. It is a loopback call to a queue the desktop already
  holds, so it costs no cloud traffic.
- `dropped: true` becomes one `FriendEvent::Resync`, delivered **before** the events of
  that same answer. It is not repeated while the cursor stays put.
- After a failed poll the SDK drops its cursor and opens the next answer with a `Resync`:
  a restarted desktop app counts ids from 1 again, so the old cursor would hide them.

### What the SDK does around this

| Situation | SDK behaviour |
|---|---|
| Desktop unreachable | `arcane_unavailable`. Nothing is retried, nothing is buffered on disk |
| Desktop older than this route | Bare `404` → `feature_unavailable` |
| `401 not_authenticated` | `not_authenticated`, retryable — the player can sign in and retry |
| `ARCANE_OFFLINE_ONLY` set | `network_required`, raised before any call |
| A friend is playing another title | Their `in_game` is `false`; `online` and `playing_game_id` still come through, `joinable` is `false` and `lobby_id` is `None` |
| `send_request` to this player's own id | `invalid_argument`, raised before any call |
| `404 user_not_found` · `409 already_friends` | The matching SDK code, with `user_id` in the error context |
| Game never calls `friends().subscribe()` | `/friends/events` is never requested. `session().friend_events` is `off` |
| Desktop older than `/friends/events` | Bare `404` stops the feed **silently** and for good: `session().friend_events` becomes `unavailable`, `poll_events()` stays empty, and `list()` keeps working |

---

## 11. P2P lobbies

**Status: new. Absent routes degrade to `feature_unavailable`; they never fail `init`.**

Same conventions as §8–§10: `http://127.0.0.1:39284`, JSON bodies, `{ "error", "message",
"details?" }` error bodies. A `404` **without** a JSON body (unknown route, desktop too
old) maps to `feature_unavailable`.

```
POST /v1/games/{game_id}/lobbies
{ "max_players": 4, "visibility": "friends" | "code" | "friends_and_code" | "public", "payload": "<base64 ≤ 4 KiB>",
  "metadata": { "mode": "coop" }, "host_leave": "close" | "transfer" }
→ 200 { "lobby_id", "join_code": "K7P3QX" | null, "host_user_id", "host_payload", "visibility", "max_players",
         "members": [ { "user_id", "pseudo", "payload" } ], "metadata": { … }, "host_leave": "close" | "transfer",
         "expires_at" }

POST /v1/games/{game_id}/lobbies/join       { "join_code": "K7P3QX", "payload": "…" }   → 200 same lobby object
POST /v1/games/{game_id}/lobbies/{id}/join  { "payload": "…" }                          → 200 same lobby object
GET  /v1/games/{game_id}/lobbies/{id}                                                   → 200 same lobby object
→ 404 lobby_not_found · 409 lobby_full · 410 lobby_closed · 403 not_friends

POST /v1/games/{game_id}/lobbies/{id}/invite  { "to_user_id": "…" }   → 200 { "ok": true }
POST /v1/games/{game_id}/lobbies/{id}/leave                             → 200 { "ok": true }
DELETE /v1/games/{game_id}/lobbies/{id}                                  → 200 { "ok": true }  (host)
PATCH  /v1/games/{game_id}/lobbies/{id}/metadata  { "metadata": { … } }  → 200 same lobby object  (host)
→ 403 not_host · 422 invalid_metadata

GET  /v1/games/{game_id}/lobbies/search?has_free_slot=true&limit=20&meta.mode=coop
→ 200 { "lobbies": [ { "lobby_id", "host_user_id", "host_pseudo", "members", "max_players",
         "metadata": { … }, "host_is_friend" } ] }
→ 403 not_owned · 429 rate_limited { "retry_after_seconds" }

GET  /v1/games/{game_id}/lobbies/events?after={cursor}
→ 200 { "events": [ { "id": "…", "type": "invite" | "member_joined" | "member_left" | "host_changed" | "lobby_closed" | "lobby_updated",
         "lobby_id", "join_code": "…|null", "from_user_id": "…|null", "user_id": "…|null",
         "pseudo": "…|null", "payload": "…|null", "metadata": { … }? } ], "cursor": "…", "dropped": false }

GET  /v1/games/{game_id}/launch-context   → 200 { "join_code": "K7P3QX" | null }
```

- The lobby itself is the **meeting point only**: game traffic is the game's own
  netcode, or the coop network of §13, which brings the transport, NAT traversal and
  relay. Whether the lobby survives its host is the `host_leave` setting below.
  Only a `public` lobby is listed, by `/lobbies/search`, and only to accounts that own
  the game. The lobby carries who is in it and one opaque blob per member.
- `payload` is that blob — an address, a ticket from the game's netcode, whatever it
  wants. It is **base64 (standard alphabet, padded)** on the wire, at most **4096 raw
  bytes**. The SDK refuses a longer one with `invalid_argument` before any call, and
  never interprets the content. A payload the desktop app cannot relay verbatim fails
  the lobby call with `arcane_unavailable`; inside an event it arrives empty, since the
  session thread has no caller to report to.
- `join_code`: 6 characters from `[A-HJ-NP-Z2-9]` (no `I`, `O`, `0`, `1`), unique among a
  title's open lobbies, generated by the backend. The SDK uppercases what the player
  typed and validates the shape before any call. `join_code` is `null` in a lobby object
  for a non-host member of a `friends` lobby.
- `{id}` and `to_user_id` are interpolated raw, and the SDK validates them as
  `^[A-Za-z0-9-]{1,64}$` first, so a malformed id never leaves the process
  (`invalid_argument`).
- `host_leave` (create body, optional) is `"close"` or `"transfer"`; absent means
  `"close"`. **Every lobby object carries it**; an app that does not know the field
  omits it, and the SDK reads that as `"close"`, as it reads any value it does not know.
  - `close`: the lobby ends when the host calls `leave`, or their play session (§8)
    expires. Members get a `lobby_closed` event. This is the default and the behaviour
    of every desktop app that predates the setting.
  - `transfer`: when the host calls `leave`, or their play session ends, the
    **longest-standing member still in the game** becomes host. The members get
    `member_left` for the old host **first**, then `host_changed` with `lobby_id` and
    `user_id` (the new host). With nobody left, the lobby closes (`lobby_closed`).
  - `DELETE` always closes the lobby, whatever `host_leave` says.
  - The coop network (§13) goes through the host, so a host change closes it with the
    reason `host_changed` (a `closed` network event). The game opens it again on the same
    lobby. The state of the match is the game's own business: neither the desktop app
    nor Arcane carries it over.
  - An SDK older than 0.20.0 drops `host_changed` as an unknown event, without a resync:
    a member running one learns the new host only by reading the lobby again.
- `/lobbies/events` is the only polled route in the SDK, and only once the game has
  called `p2p()` at least once. `cursor` and every event `id` are opaque **strings**
  (the SDK also reads a number, which desktop apps sent until December 2026; SDKs up to
  0.19.1 refuse the whole answer then): the first call omits `after`, and
  every later call sends back the `cursor` of the previous answer. The desktop app must
  deliver each event **once** for a given cursor chain; the SDK also drops an `id` it
  has already delivered, so a replay costs the game nothing.
- `dropped: true` means the desktop app's ring buffer evicted events this client never
  fetched. The SDK turns it into one `LobbyEvent::Resync` (`"type": "resync"` in the C
  ABI), delivered **before** the events of that same answer, and the cursor keeps its
  usual meaning. A game that gets one re-reads the lobbies it is in with `GET
  /lobbies/{id}` rather than trusting what the earlier events built up.
- `metadata` is at most 16 pairs, keys `^[a-z0-9_]{1,32}$`, values at most 128
  characters, and 2048 bytes in all once serialized as a JSON object. The SDK validates it before any call (`invalid_argument`). `PATCH
  …/metadata` replaces the whole set and sends `lobby_updated` to the other members.
  `search` filters with `meta.<key>=<value>` query parameters, every pair matched
  exactly; friends' lobbies come first, then the newest, at most 50 (`limit`, default
  20). The desktop app caches an identical search for 5 s.
- `GET /lobbies/{id}` answers the same lobby object as create and join, for exactly
  that: reading a lobby without joining or leaving anything.
- A `payload` longer than 4096 raw bytes is refused on the way in as well as on the way
  out: it fails a lobby object with `arcane_unavailable` and arrives empty inside an
  event. A lobby object without a `lobby_id` is refused the same way.
- `launch-context` is set by the launcher when it starts the game from a friend's "Join",
  and the desktop app **clears it once served**. The SDK reads it at most once per
  client and caches the answer.

### What the SDK does around this

| Situation | SDK behaviour |
|---|---|
| Game never calls `p2p()` | Nothing is polled and no lobby route is ever called. `session().lobby_events` is `off` |
| `p2p()` called | The `arcane-session` thread polls `/lobbies/events` every 5 s. Heartbeats keep their own 60 s schedule |
| Desktop older than these routes | Bare `404` on `/lobbies/events` disarms polling **silently** and for good: `session().lobby_events` becomes `unavailable` and nothing else is requested. The game-facing calls return `feature_unavailable` |
| Desktop unreachable | `arcane_unavailable` on the game-facing calls; the poll records the failure and retries on the next tick |
| `404 lobby_not_found` · `409 lobby_full` · `410 lobby_closed` · `403 not_friends` · `403 not_host` · `429 rate_limited` | The matching SDK code, with `lobby_id` or `join_code` in the error context |
| `ARCANE_OFFLINE_ONLY` set | `network_required` on every lobby call, raised before any request; `launch_join_code()` answers `None` |
| Events never polled by the game | The queue keeps the 256 most recent events and drops the oldest |


---

## 12. `device/{user_id}.json` — the fingerprints the ticket is checked against

**Status: new, required. Without it every DRM-enabled `init` fails with
`device_mismatch`.**

```
{app_data}/Arcane Powered/drm/device/{user_id}.json
```

```json
{
  "user_id": "3f2a…",
  "updated_at": 1786480000,
  "fingerprints": [
    { "kind": "account_key_fpr", "value": "<64 hex chars>" },
    { "kind": "device_id",       "value": "0x…" }
  ]
}
```

Written **on sign-in** and on **every ticket write**, mode 0600. Not removed on
sign-out: the values are public, and `session.json` is what gates which ticket a
game may read.

### Why

The desktop mints a ticket whose `dev` claim is
`sha256(account_key.public_key_fpr)[..16]`. The SDK has to arrive at that same
value locally, and it cannot compute it: the account key is sealed in the OS
keyring, which a game process has no business opening.

So the desktop publishes the **pre-images** — public key fingerprints, no secret
— and the SDK hashes them itself. It never trusts a hash handed to it in a file:
a value it did not derive would make the whole device binding a formality.

> This is the bug the file exists to fix. Before it, the SDK derived its
> fingerprint from a random UUID it generated in `machine_id`, and the desktop
> derived its from the account key. The two could never agree, so `dev` matched
> nothing and **every** DRM-enabled title failed to start, on every machine.

### `kind`, and how each one is hashed

| `kind` | `value` | SDK derivation |
|---|---|---|
| `account_key_fpr` | the 32-byte SPKI fingerprint, hex | `sha256(hex_decode(value))[..16]` |
| `device_id` | the keyring device id, as written | `sha256(value.as_bytes())[..16]` |
| anything else | — | skipped |

A new `kind` is therefore safe to introduce: an older SDK ignores what it cannot
rehash. It is only safe as an **addition** — a build that publishes nothing but
kinds the SDK does not know fails as if the file were missing.

### What goes in the list

Every fingerprint this machine can **durably** present for the account, most
current first. More than one is normal and is what makes key rotation additive:
a ticket minted before a rotation names the old fingerprint, and stays verifiable
offline until it expires.

The live **ephemeral** session key is deliberately excluded. It exists only in
the desktop process's memory and expires with its TTL; on disk it would let a
ticket bound to it keep passing long after the key was gone.

### How the SDK behaves for each state

| `device/{user_id}.json` | SDK behaviour |
|---|---|
| Lists a fingerprint matching the ticket's `dev` | The check passes. `device_hash()` reports the matching value — the one the ticket was minted for. |
| Lists fingerprints, none matching `dev` | `device_mismatch`, with both sides in the error context. |
| Absent | `device_mismatch`, naming the account and the path it looked at. |
| Present but no `kind` this SDK can rehash | `device_mismatch` — never an empty candidate set treated as a match. |
| Absent, and the ticket is a signed `drm: false` one | Not an error. `device_hash()` is empty and nothing depends on it. |

`{user_id}` names a file, so the SDK validates it as `[A-Za-z0-9-]{1,256}`
before building the path — a ticket file naming a traversal sequence cannot
reach outside the DRM root.

---

## 13. Coop network

**Status: new. An absent route degrades to `feature_unavailable`; it never fails `init`.**

The desktop app runs the WebRTC links of a lobby — STUN first, Arcane's TURN relay
when no direct path is found — and hands the game two loopback sockets. The game
never sees an address, an ICE candidate or a relay credential. The topology is a
star around the lobby host.

```
POST /v1/games/{game_id}/net/open   { "lobby_id": "…", "allow_relay": true }
→ 200 { "udp_port": 50123, "tcp_port": 50124, "session_key": "<32 hex chars>" }
→ 403 not_in_lobby · 409 no_open_session · 502 offline · 500 net_unavailable
  + the lobby codes of §11 (lobby_not_found, lobby_closed, …)

POST /v1/games/{game_id}/net/close  → 200 { "ok": true }
```

One network per game: opening again replaces the previous one. The desktop also
closes it when the play session ends, when the host leaves (reason `host_changed` when
the lobby passes to another member, §11) and when the lobby closes.

### Frames

Both sockets carry the same frame, big endian:

```
version u8 (1) · kind u8 · peer u16 · length u32 · data[length]
```

| kind | name | direction | data |
|---|---|---|---|
| 1 | `HELLO` | game → desktop | the 16-byte session key |
| 2 | `SEND` | game → desktop | the message |
| 16 | `MESSAGE` | desktop → game | the message |
| 17 | `PEER_CONNECTED` | desktop → game (TCP) | JSON `{ user_id, route, is_host }` |
| 18 | `QUALITY` | desktop → game (TCP) | JSON `{ user_id, route, rtt_ms, loss_pct, jitter_ms }` |
| 19 | `PEER_DISCONNECTED` | desktop → game (TCP) | JSON `{ user_id, reason }` |
| 20 | `RELAY_REFUSED` | desktop → game (TCP) | JSON `{ user_id }` |
| 21 | `CLOSED` | desktop → game (TCP) | JSON `{ reason }` |

- The game connects to `tcp_port` and sends `HELLO` first; anything else, or a
  wrong key, and the desktop drops the connection. It sends `HELLO` to `udp_port`
  from its UDP socket, which is how the desktop learns where to send unreliable
  messages; the SDK repeats it every 2 s.
- TCP is the reliable channel (at most 65,535 bytes a message), UDP the unreliable
  one (at most 1,200 bytes). Larger messages are dropped by the desktop.
- `peer` is a peer index the desktop assigns per user for the session.
  `0xFFFE` addresses the host, `0xFFFF` every peer (host only). On a frame from
  the desktop it is the sender's index.
- `route` is `direct` or `relayed`. `rtt_ms` and `jitter_ms` are `null` until
  measured. `QUALITY` is sent only when the route changes, the round trip moves
  by more than 20 %, or loss crosses 2 % or 10 %.
- The desktop closing the TCP connection is the end of the network; the SDK
  reports it as a `closed` event. `CLOSED`, sent just before, gives that event its
  reason: `host_changed`, `lobby_closed`, `session_ended`, `left`. Without it the
  reason is `desktop_closed`, which is also what a desktop app older than this frame
  gives on a host change: rely on the `host_changed` lobby event to cover both.

### How the SDK behaves

| State | SDK behaviour |
|---|---|
| Route absent (older desktop) | `feature_unavailable` from `Net::open`. |
| `allow_relay: false` and no direct path | `relay_refused` event for that player; nothing is relayed. |
| More than 64 MiB of messages waiting | New unreliable messages are dropped; a reliable one closes the network with `receive_overflow`. |
| `ARCANE_OFFLINE_ONLY` | `network_required` from `Net::open`; no call is made. |

## 14. Browser games — the `postMessage` bridge

An HTML5 build runs in a cross-origin iframe of the desktop's `play-<game_id>` window and
has no loopback port. `@arcane/sdk-web` (`bindings/js`) speaks `postMessage` to the host
page (`play.html`), which only listens when the build declared `sdk_bridge`.

Request, game → host, sent to the parent:

```json
{ "arcane": 1, "id": 7, "method": "achievements.unlock", "params": { "key": "first-blood" } }
```

Reply, host → game, posted to the game's own origin only:

```json
{ "arcane": 1, "id": 7, "result": { … } }
{ "arcane": 1, "id": 7, "error": "not_owned", "message": "…" }
{ "arcane": 1, "event": "pause" }   { "arcane": 1, "event": "resume" }
```

`@arcane/sdk-web` posts `hello` with target origin `*`, since it cannot know which webview
origin the app runs on, then sends every later call to the origin that answered `hello` and
drops messages from any other origin (`hostOrigin` pins it from the start). The host page
drops any message whose `source` is not the game's iframe or whose `origin`
is not `https://<game_id><VITE_WEB_PLAY_HOST_SUFFIX>`, answers `hello` itself with
`{ available: true, game_id, focused }`, limits each method to 20 calls per second
and all methods to 60 (`rate_limited`), answers `unavailable` when the Tauri command itself fails, and hands the rest to the Tauri command `web_play_bridge_call`.

The desktop maps a fixed allow-list of methods onto the routes above, called in-process on
the loopback router with a launch token issued when the play window opens and revoked when it
closes, so every check and every cache of the native path applies unchanged:

| Method | Route |
|---|---|
| `achievements.list` / `achievements.unlock { key }` | §9 |
| `friends.list` / `friends.sendRequest { user_id }` / `friends.events { after? }` | §10 |
| `p2p.create` · `p2p.joinByCode` · `p2p.join { lobby_id }` · `p2p.getLobby` · `p2p.setMetadata` · `p2p.search` · `p2p.invite` · `p2p.leave` · `p2p.close` · `p2p.events { after? }` · `p2p.launchContext` | §11 |

Path parameters are percent-encoded, so a `lobby_id` can never reach another route. The coop
network (§13) is not bridged.

`saves.list` · `saves.read { slot }` · `saves.write { slot, data }` · `saves.delete { slot }`
are the desktop's own: one file per slot in
`<data_dir>/Arcane Powered/web-saves/<user_id>/<game_id>/`, kebab-case slot names of 64
characters at most, 8 MB per slot, 32 slots (`invalid_slot`, `save_too_large`,
`too_many_slots`). `data` is a `Uint8Array` between the game and the host page and base64
between the host page and Rust. The first write adopts the folder as the confirmed save folder
of the game's `arcane:` subject (unless that subject is already confirmed on another folder),
and closing the window after a write backs it up, so the
slots follow the player like any Arcane game's saves.

---

## 15. Native SDK cloud saves

Installed games read and write slot-based saves through the loopback server,
authenticated with `Authorization: Bearer <ARCANE_SDK_TOKEN>`:

| Method & path | Body | Response |
|---|---|---|
| `GET /v1/games/{game_id}/saves` | — | `200` `{ "slots": [{ "slot", "size_bytes", "updated_at" }] }` |
| `GET /v1/games/{game_id}/saves/{slot}` | — | `200` `application/octet-stream` raw bytes, or `404` `slot_not_found` |
| `PUT /v1/games/{game_id}/saves/{slot}` | raw bytes (`application/octet-stream`) | `200` `{ "slot", "size_bytes", "updated_at" }` |
| `DELETE /v1/games/{game_id}/saves/{slot}` | — | `200` `{ "slot", "deleted": bool }` |
| `GET /v1/games/{game_id}/saves/status` | — | `200` `{ "status": "synced" \| "syncing" \| "conflict" \| "offline" \| "quota", "cloud_enabled": bool, "message": string \| null }` |
| `POST /v1/games/{game_id}/saves/flush` | `{}` (`application/json`) | `200` `{ "queued": bool, "status": ..., "cloud_enabled": bool }` |

Rules:
- **Folder**: `<data_dir>/Arcane Powered/game-saves/<user_id>/<game_id>/`.
- **Slot names**: strict kebab-case (`^[a-z0-9]+(?:-[a-z0-9]+)*$`), 64 chars max (`status` and `flush` reserved).
- **Limits**: 32 MiB max per slot (`slot_too_large`), 8 slots max (`too_many_slots`).
- **Atomic writes**: written to a staging file in the parent directory, synced, then renamed into place.
- **Adoption**: the first write adopts the SDK folder as the confirmed save folder for the game's `arcane:` subject (taking priority over any previously detected folder, while leaving the previous folder untouched on disk).
- **Pre-launch pull**: before launching any synced game, the desktop checks the cloud head. If the cloud is newer and local files are unchanged, it silently restores; if both sides diverged, it prompts the player (*Keep this PC's save & launch* vs *Use cloud save & launch*; closing cancels launch); if offline, it launches immediately with local saves.
- **Session end**: ending the play session (`POST /v1/games/{game_id}/session/end`) or exiting the game process triggers `spawn_check` when the `cloud-saves` flag is enabled.

