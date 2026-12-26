// SPDX-License-Identifier: MIT OR Apache-2.0
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Text;
using System.Threading.Tasks;
using ArcanePowered.Json;
using ArcanePowered.Native;

namespace ArcanePowered
{
    /// <summary>Arcane hosts the lobby and join code; connecting players is your netcode. Calls block (not from Update), except PollEvents and an already read LaunchJoinCode. Events are raised on the main thread while <see cref="ArcaneSettings.PumpLobbyEvents"/> is on.</summary>
    public sealed class ArcaneLobbies
    {
        internal ArcaneLobbies()
        {
        }

        public event Action<ArcaneLobbyEvent> InviteReceived;

        /// <summary>Connect to the new member's payload.</summary>
        public event Action<ArcaneLobbyEvent> MemberJoined;

        public event Action<ArcaneLobbyEvent> MemberLeft;

        /// <summary>Host closed it, or left or lost their session in a <see cref="ArcaneHostLeave.Close"/> lobby.</summary>
        public event Action<ArcaneLobbyEvent> LobbyClosed;

        /// <summary>Lobby metadata changed.</summary>
        public event Action<ArcaneLobbyEvent> LobbyUpdated;

        /// <summary>New host of a Transfer lobby. The coop network closes (<c>host_changed</c>): reopen it.</summary>
        public event Action<ArcaneLobbyEvent> HostChanged;

        /// <summary>Events were lost: re-read your lobbies with <see cref="Get"/>.</summary>
        public event Action<ArcaneLobbyEvent> ResyncRequested;

        /// <summary>Code from a friend's "Join" in the launcher, or null.</summary>
        public string LaunchJoinCode
        {
            get { return ArcaneCall.ReadValue(ArcaneNative.arcane_sdk_launch_join_code, 16); }
        }

        /// <summary>Hosts a lobby for 2 to 64 players, host included. Payload: your connection blob, max <see cref="ArcaneLobby.MaxPayloadBytes"/> bytes, or null.</summary>
        public bool TryCreate(
            int maxPlayers,
            ArcaneLobbyVisibility visibility,
            byte[] payload,
            out ArcaneLobby lobby,
            out ArcaneError error)
        {
            lobby = null;

            if (maxPlayers < 1 || maxPlayers > 255)
            {
                error = ArcaneError.Argument(
                    "A lobby holds between 1 and 255 players.",
                    "Pass the capacity your game supports, host included.");
                return false;
            }

            byte[] encoded;
            if (!TryEncodePayload(payload, out encoded, out error))
            {
                return false;
            }

            byte capacity = (byte)maxPlayers;
            int rawVisibility = (int)visibility;

            return ReadLobby(
                (buffer, length) =>
                    ArcaneNative.arcane_sdk_lobby_create(capacity, rawVisibility, encoded, buffer, length),
                out lobby,
                out error,
                false);
        }

        public ArcaneLobby Create(int maxPlayers, ArcaneLobbyVisibility visibility, byte[] payload)
        {
            ArcaneLobby lobby;
            ArcaneError error;
            if (!TryCreate(maxPlayers, visibility, payload, out lobby, out error))
            {
                throw new ArcaneException(error);
            }

            return lobby;
        }

        /// <summary>Background <see cref="Create(int, ArcaneLobbyVisibility, byte[])"/>; null on failure.</summary>
        public Task<ArcaneLobby> CreateAsync(int maxPlayers, ArcaneLobbyVisibility visibility, byte[] payload)
        {
            return Task.Run(() =>
            {
                ArcaneLobby lobby;
                ArcaneError ignored;
                TryCreate(maxPlayers, visibility, payload, out lobby, out ignored);
                return lobby;
            });
        }

        /// <summary>Hosts a lobby; supports public visibility and metadata.</summary>
        public bool TryCreate(ArcaneLobbyOptions options, out ArcaneLobby lobby, out ArcaneError error)
        {
            lobby = null;

            if (options == null)
            {
                error = ArcaneError.Argument("Lobby options are required.", null);
                return false;
            }

            if (options.MaxPlayers < 2 || options.MaxPlayers > 64)
            {
                error = ArcaneError.Argument(
                    "A lobby holds between 2 and 64 players.",
                    "Pass the capacity your game supports, host included.");
                return false;
            }

            if (!TryCheckMetadata(options.Metadata, out error))
            {
                return false;
            }

            byte[] encoded;
            if (!TryEncodePayload(options.Payload, out encoded, out error))
            {
                return false;
            }

            var json = new StringBuilder("{\"max_players\":");
            json.Append(options.MaxPlayers.ToString(CultureInfo.InvariantCulture));
            json.Append(",\"visibility\":");
            AppendString(json, VisibilityName(options.Visibility));
            if (encoded != null)
            {
                json.Append(",\"payload\":");
                AppendString(json, Convert.ToBase64String(options.Payload));
            }

            json.Append(",\"metadata\":");
            AppendObject(json, options.Metadata);
            json.Append(",\"host_leave\":");
            AppendString(json, options.HostLeave == ArcaneHostLeave.Transfer ? "transfer" : "close");
            json.Append('}');

            byte[] body = ArcaneBuffer.ToUtf8(json.ToString());
            return ReadLobby(
                (buffer, length) => ArcaneNative.arcane_sdk_lobby_create_json(body, buffer, length),
                out lobby,
                out error,
                false);
        }

        public ArcaneLobby Create(ArcaneLobbyOptions options)
        {
            ArcaneLobby lobby;
            ArcaneError error;
            if (!TryCreate(options, out lobby, out error))
            {
                throw new ArcaneException(error);
            }

            return lobby;
        }

        /// <summary>Background <see cref="Create(ArcaneLobbyOptions)"/>; null on failure.</summary>
        public Task<ArcaneLobby> CreateAsync(ArcaneLobbyOptions options)
        {
            return Task.Run(() =>
            {
                ArcaneLobby lobby;
                ArcaneError ignored;
                TryCreate(options, out lobby, out ignored);
                return lobby;
            });
        }

        /// <summary>Open public lobbies, friends' first then newest. Null query: free slots only, 20 results.</summary>
        public bool TrySearch(ArcaneLobbyQuery query, out ArcaneLobbySummary[] lobbies, out ArcaneError error)
        {
            lobbies = Array.Empty<ArcaneLobbySummary>();
            query = query ?? new ArcaneLobbyQuery();

            if (query.Limit < 1 || query.Limit > ArcaneLobbyQuery.MaxResults)
            {
                error = ArcaneError.Argument(
                    "A search answers between 1 and " + ArcaneLobbyQuery.MaxResults + " lobbies.",
                    null);
                return false;
            }

            if (!TryCheckMetadata(query.Filters, out error))
            {
                return false;
            }

            var json = new StringBuilder("{\"filters\":");
            AppendObject(json, query.Filters);
            json.Append(",\"has_free_slot\":");
            json.Append(query.HasFreeSlot ? "true" : "false");
            json.Append(",\"limit\":");
            json.Append(query.Limit.ToString(CultureInfo.InvariantCulture));
            json.Append('}');

            byte[] body = ArcaneBuffer.ToUtf8(json.ToString());
            ArcaneJson root;
            if (!ArcaneCall.ReadJson(
                    (buffer, length) => ArcaneNative.arcane_sdk_lobby_search(body, buffer, length),
                    ArcaneBuffer.ListBufferSize,
                    out root,
                    out error))
            {
                return false;
            }

            var found = new List<ArcaneLobbySummary>();
            foreach (var node in root["lobbies"].Items)
            {
                found.Add(ArcaneLobbySummary.FromJson(node));
            }

            lobbies = found.ToArray();
            return true;
        }

        public ArcaneLobbySummary[] Search(ArcaneLobbyQuery query)
        {
            ArcaneLobbySummary[] lobbies;
            ArcaneError error;
            if (!TrySearch(query, out lobbies, out error))
            {
                throw new ArcaneException(error);
            }

            return lobbies;
        }

        /// <summary>Background <see cref="Search"/>; empty array on failure.</summary>
        public Task<ArcaneLobbySummary[]> SearchAsync(ArcaneLobbyQuery query)
        {
            return Task.Run(() =>
            {
                ArcaneLobbySummary[] lobbies;
                ArcaneError ignored;
                TrySearch(query, out lobbies, out ignored);
                return lobbies;
            });
        }

        /// <summary>Host only. Replaces the whole set; empty clears it.</summary>
        public bool TrySetMetadata(
            string lobbyId,
            IDictionary<string, string> metadata,
            out ArcaneLobby lobby,
            out ArcaneError error)
        {
            lobby = null;

            if (string.IsNullOrEmpty(lobbyId))
            {
                error = ArcaneError.Argument("A lobby id is required.", null);
                return false;
            }

            if (!TryCheckMetadata(metadata, out error))
            {
                return false;
            }

            var json = new StringBuilder("{\"metadata\":");
            AppendObject(json, metadata);
            json.Append('}');

            byte[] id = ArcaneBuffer.ToUtf8(lobbyId);
            byte[] body = ArcaneBuffer.ToUtf8(json.ToString());
            return ReadLobby(
                (buffer, length) => ArcaneNative.arcane_sdk_lobby_set_metadata(id, body, buffer, length),
                out lobby,
                out error,
                false);
        }

        public ArcaneLobby SetMetadata(string lobbyId, IDictionary<string, string> metadata)
        {
            ArcaneLobby lobby;
            ArcaneError error;
            if (!TrySetMetadata(lobbyId, metadata, out lobby, out error))
            {
                throw new ArcaneException(error);
            }

            return lobby;
        }

        /// <summary>Background <see cref="SetMetadata"/>; null on failure.</summary>
        public Task<ArcaneLobby> SetMetadataAsync(string lobbyId, IDictionary<string, string> metadata)
        {
            return Task.Run(() =>
            {
                ArcaneLobby lobby;
                ArcaneError ignored;
                TrySetMetadata(lobbyId, metadata, out lobby, out ignored);
                return lobby;
            });
        }

        /// <summary>Joins by the id an invite carries.</summary>
        public bool TryJoin(string lobbyId, byte[] payload, out ArcaneLobby lobby, out ArcaneError error)
        {
            lobby = null;

            if (string.IsNullOrEmpty(lobbyId))
            {
                error = ArcaneError.Argument("A lobby id is required.", "Use the id an invite event carried.");
                return false;
            }

            byte[] encoded;
            if (!TryEncodePayload(payload, out encoded, out error))
            {
                return false;
            }

            byte[] id = ArcaneBuffer.ToUtf8(lobbyId);
            return ReadLobby(
                (buffer, length) => ArcaneNative.arcane_sdk_lobby_join(id, encoded, buffer, length),
                out lobby,
                out error,
                false);
        }

        public ArcaneLobby Join(string lobbyId, byte[] payload)
        {
            ArcaneLobby lobby;
            ArcaneError error;
            if (!TryJoin(lobbyId, payload, out lobby, out error))
            {
                throw new ArcaneException(error);
            }

            return lobby;
        }

        /// <summary>Background <see cref="Join"/>; null on failure.</summary>
        public Task<ArcaneLobby> JoinAsync(string lobbyId, byte[] payload)
        {
            return Task.Run(() =>
            {
                ArcaneLobby lobby;
                ArcaneError ignored;
                TryJoin(lobbyId, payload, out lobby, out ignored);
                return lobby;
            });
        }

        /// <summary>Joins by six-character code, case-insensitive.</summary>
        public bool TryJoinByCode(string joinCode, byte[] payload, out ArcaneLobby lobby, out ArcaneError error)
        {
            lobby = null;

            if (string.IsNullOrEmpty(joinCode))
            {
                error = ArcaneError.Argument(
                    "A join code is required.",
                    "Join codes are six characters of A–H J–N P–Z 2–9.");
                return false;
            }

            byte[] encoded;
            if (!TryEncodePayload(payload, out encoded, out error))
            {
                return false;
            }

            byte[] code = ArcaneBuffer.ToUtf8(joinCode);
            return ReadLobby(
                (buffer, length) => ArcaneNative.arcane_sdk_lobby_join_code(code, encoded, buffer, length),
                out lobby,
                out error,
                false);
        }

        public ArcaneLobby JoinByCode(string joinCode, byte[] payload)
        {
            ArcaneLobby lobby;
            ArcaneError error;
            if (!TryJoinByCode(joinCode, payload, out lobby, out error))
            {
                throw new ArcaneException(error);
            }

            return lobby;
        }

        /// <summary>Background <see cref="JoinByCode"/>; null on failure.</summary>
        public Task<ArcaneLobby> JoinByCodeAsync(string joinCode, byte[] payload)
        {
            return Task.Run(() =>
            {
                ArcaneLobby lobby;
                ArcaneError ignored;
                TryJoinByCode(joinCode, payload, out lobby, out ignored);
                return lobby;
            });
        }

        /// <summary>Reads a lobby without joining or leaving it.</summary>
        public bool TryGet(string lobbyId, out ArcaneLobby lobby, out ArcaneError error)
        {
            lobby = null;

            if (string.IsNullOrEmpty(lobbyId))
            {
                error = ArcaneError.Argument("A lobby id is required.", null);
                return false;
            }

            byte[] id = ArcaneBuffer.ToUtf8(lobbyId);
            return ReadLobby(
                (buffer, length) => ArcaneNative.arcane_sdk_lobby_get(id, buffer, length),
                out lobby,
                out error);
        }

        public ArcaneLobby Get(string lobbyId)
        {
            ArcaneLobby lobby;
            ArcaneError error;
            if (!TryGet(lobbyId, out lobby, out error))
            {
                throw new ArcaneException(error);
            }

            return lobby;
        }

        /// <summary>Background <see cref="Get"/>; null on failure.</summary>
        public Task<ArcaneLobby> GetAsync(string lobbyId)
        {
            return Task.Run(() =>
            {
                ArcaneLobby lobby;
                ArcaneError ignored;
                TryGet(lobbyId, out lobby, out ignored);
                return lobby;
            });
        }

        /// <summary>Invites one friend.</summary>
        public bool TryInvite(string lobbyId, string toUserId, out ArcaneError error)
        {
            if (string.IsNullOrEmpty(lobbyId) || string.IsNullOrEmpty(toUserId))
            {
                error = ArcaneError.Argument(
                    "A lobby id and the friend's user id are both required.",
                    "User ids come from Arcane.Friends.List().");
                return false;
            }

            byte[] id = ArcaneBuffer.ToUtf8(lobbyId);
            byte[] target = ArcaneBuffer.ToUtf8(toUserId);
            return ArcaneCall.Run(
                (buffer, length) => ArcaneNative.arcane_sdk_lobby_invite(id, target, buffer, length),
                out error);
        }

        public void Invite(string lobbyId, string toUserId)
        {
            ArcaneError error;
            if (!TryInvite(lobbyId, toUserId, out error))
            {
                throw new ArcaneException(error);
            }
        }

        /// <summary>Background <see cref="Invite"/>; false on failure.</summary>
        public Task<bool> InviteAsync(string lobbyId, string toUserId)
        {
            return Task.Run(() =>
            {
                ArcaneError ignored;
                return TryInvite(lobbyId, toUserId, out ignored);
            });
        }

        /// <summary>A Close lobby ends if the host leaves; a Transfer lobby passes to the longest-standing member.</summary>
        public bool TryLeave(string lobbyId, out ArcaneError error)
        {
            if (string.IsNullOrEmpty(lobbyId))
            {
                error = ArcaneError.Argument("A lobby id is required.", null);
                return false;
            }

            byte[] id = ArcaneBuffer.ToUtf8(lobbyId);
            return ArcaneCall.Run(
                (buffer, length) => ArcaneNative.arcane_sdk_lobby_leave(id, buffer, length),
                out error);
        }

        public void Leave(string lobbyId)
        {
            ArcaneError error;
            if (!TryLeave(lobbyId, out error))
            {
                throw new ArcaneException(error);
            }
        }

        /// <summary>Background <see cref="Leave"/>; false on failure.</summary>
        public Task<bool> LeaveAsync(string lobbyId)
        {
            return Task.Run(() =>
            {
                ArcaneError ignored;
                return TryLeave(lobbyId, out ignored);
            });
        }

        /// <summary>Host only: ends the lobby for everyone.</summary>
        public bool TryClose(string lobbyId, out ArcaneError error)
        {
            if (string.IsNullOrEmpty(lobbyId))
            {
                error = ArcaneError.Argument("A lobby id is required.", null);
                return false;
            }

            byte[] id = ArcaneBuffer.ToUtf8(lobbyId);
            return ArcaneCall.Run(
                (buffer, length) => ArcaneNative.arcane_sdk_lobby_close(id, buffer, length),
                out error);
        }

        public void Close(string lobbyId)
        {
            ArcaneError error;
            if (!TryClose(lobbyId, out error))
            {
                throw new ArcaneException(error);
            }
        }

        /// <summary>Background <see cref="Close"/>; false on failure.</summary>
        public Task<bool> CloseAsync(string lobbyId)
        {
            return Task.Run(() =>
            {
                ArcaneError ignored;
                return TryClose(lobbyId, out ignored);
            });
        }

        /// <summary>Drains the queue (memory only). With <see cref="ArcaneSettings.PumpLobbyEvents"/> on the runtime drains it too, and each event reaches only one of you.</summary>
        public ArcaneLobbyEvent[] PollEvents()
        {
            ArcaneJson root;
            ArcaneError error;
            if (!ArcaneCall.ReadJson(
                    ArcaneNative.arcane_sdk_lobby_events_json,
                    ArcaneBuffer.ListBufferSize,
                    out root,
                    out error))
            {
                return Array.Empty<ArcaneLobbyEvent>();
            }

            var events = new List<ArcaneLobbyEvent>();
            foreach (var node in root["events"].Items)
            {
                events.Add(ArcaneLobbyEvent.FromJson(node));
            }

            return events.ToArray();
        }

        internal void PumpEvents()
        {
            foreach (var lobbyEvent in PollEvents())
            {
                Dispatch(lobbyEvent);
            }
        }

        private void Dispatch(ArcaneLobbyEvent lobbyEvent)
        {
            switch (lobbyEvent.Type)
            {
                case ArcaneLobbyEventType.Invite:
                    Raise(InviteReceived, lobbyEvent);
                    break;
                case ArcaneLobbyEventType.MemberJoined:
                    Raise(MemberJoined, lobbyEvent);
                    break;
                case ArcaneLobbyEventType.MemberLeft:
                    Raise(MemberLeft, lobbyEvent);
                    break;
                case ArcaneLobbyEventType.LobbyClosed:
                    Raise(LobbyClosed, lobbyEvent);
                    break;
                case ArcaneLobbyEventType.LobbyUpdated:
                    Raise(LobbyUpdated, lobbyEvent);
                    break;
                case ArcaneLobbyEventType.HostChanged:
                    Raise(HostChanged, lobbyEvent);
                    break;
                case ArcaneLobbyEventType.Resync:
                    Raise(ResyncRequested, lobbyEvent);
                    break;
            }
        }

        private static void Raise(Action<ArcaneLobbyEvent> handler, ArcaneLobbyEvent lobbyEvent)
        {
            if (handler == null)
            {
                return;
            }

            try
            {
                handler(lobbyEvent);
            }
            catch (Exception exception)
            {
                ArcaneLog.Exception(exception);
            }
        }

        private static bool ReadLobby(
            ArcaneBuffer.Getter getter,
            out ArcaneLobby lobby,
            out ArcaneError error,
            bool retryOnTooSmall = true)
        {
            lobby = null;

            ArcaneJson root;
            if (!ArcaneCall.ReadJson(getter, ArcaneBuffer.LobbyBufferSize, out root, out error, retryOnTooSmall))
            {
                return false;
            }

            lobby = ArcaneLobby.FromJson(root);
            return true;
        }

        private static string VisibilityName(ArcaneLobbyVisibility visibility)
        {
            switch (visibility)
            {
                case ArcaneLobbyVisibility.Code: return "code";
                case ArcaneLobbyVisibility.FriendsAndCode: return "friends_and_code";
                case ArcaneLobbyVisibility.Public: return "public";
                default: return "friends";
            }
        }

        private static bool TryCheckMetadata(IDictionary<string, string> metadata, out ArcaneError error)
        {
            error = null;
            if (metadata == null)
            {
                return true;
            }

            if (metadata.Count > ArcaneLobbyOptions.MaxMetadataPairs)
            {
                error = ArcaneError.Argument(
                    "A lobby carries at most " + ArcaneLobbyOptions.MaxMetadataPairs + " metadata pairs.",
                    "Keep the few values players search on: a mode, a map, a region.");
                return false;
            }

            foreach (var pair in metadata)
            {
                if (!IsMetadataKey(pair.Key) || pair.Value == null || CodePoints(pair.Value) > 128)
                {
                    error = ArcaneError.Argument(
                        "The lobby metadata pair \"" + pair.Key + "\" is malformed.",
                        "Keys are 1–32 characters of a–z, 0–9 and _; values at most 128 characters.");
                    return false;
                }
            }

            return true;
        }

        private static int CodePoints(string value)
        {
            int count = 0;
            for (int i = 0; i < value.Length; i++)
            {
                if (!char.IsLowSurrogate(value[i]))
                {
                    count++;
                }
            }

            return count;
        }

        private static bool IsMetadataKey(string key)
        {
            if (string.IsNullOrEmpty(key) || key.Length > 32)
            {
                return false;
            }

            foreach (char c in key)
            {
                bool allowed = (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '_';
                if (!allowed)
                {
                    return false;
                }
            }

            return true;
        }

        private static void AppendObject(StringBuilder json, IDictionary<string, string> pairs)
        {
            json.Append('{');
            if (pairs != null)
            {
                bool first = true;
                foreach (var pair in pairs)
                {
                    if (!first)
                    {
                        json.Append(',');
                    }

                    first = false;
                    AppendString(json, pair.Key);
                    json.Append(':');
                    AppendString(json, pair.Value);
                }
            }

            json.Append('}');
        }

        private static void AppendString(StringBuilder json, string value)
        {
            json.Append('"');
            foreach (char c in value)
            {
                switch (c)
                {
                    case '"': json.Append("\\\""); break;
                    case '\\': json.Append("\\\\"); break;
                    case '\n': json.Append("\\n"); break;
                    case '\r': json.Append("\\r"); break;
                    case '\t': json.Append("\\t"); break;
                    default:
                        if (c < 0x20)
                        {
                            json.Append("\\u").Append(((int)c).ToString("x4", CultureInfo.InvariantCulture));
                        }
                        else
                        {
                            json.Append(c);
                        }

                        break;
                }
            }

            json.Append('"');
        }

        private static bool TryEncodePayload(byte[] payload, out byte[] encoded, out ArcaneError error)
        {
            error = null;

            if (payload == null || payload.Length == 0)
            {
                // The C ABI spells "no payload" as null, not as an empty string.
                encoded = null;
                return true;
            }

            if (payload.Length > ArcaneLobby.MaxPayloadBytes)
            {
                encoded = null;
                error = ArcaneError.Argument(
                    "A lobby payload is at most " + ArcaneLobby.MaxPayloadBytes + " bytes, got " + payload.Length + ".",
                    "Publish an endpoint or a token, not your game state.");
                return false;
            }

            encoded = ArcaneBuffer.ToUtf8(Convert.ToBase64String(payload));
            return true;
        }
    }
}
