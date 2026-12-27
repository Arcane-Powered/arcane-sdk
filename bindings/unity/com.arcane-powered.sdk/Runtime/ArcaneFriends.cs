// SPDX-License-Identifier: MIT OR Apache-2.0
using System;
using System.Collections.Generic;
using System.Threading.Tasks;
using ArcanePowered.Json;
using ArcanePowered.Native;

namespace ArcanePowered
{
    /// <summary>A friend and their presence.</summary>
    public sealed class ArcaneFriend
    {
        private ArcaneFriend()
        {
        }

        public string UserId { get; private set; }

        public string Pseudo { get; private set; }

        public bool Online { get; private set; }

        /// <summary>Playing this title.</summary>
        public bool InGame { get; private set; }

        /// <summary><see cref="LobbyId"/> has a free slot; check before <see cref="ArcaneLobbies.Join"/>.</summary>
        public bool Joinable { get; private set; }

        /// <summary>Their lobby of this title (never a code-only one), full or not, or null.</summary>
        public string LobbyId { get; private set; }

        /// <summary>Whatever title they play, or null.</summary>
        public string PlayingGameId { get; private set; }

        internal static ArcaneFriend FromJson(ArcaneJson node)
        {
            return new ArcaneFriend
            {
                UserId = node["user_id"].AsString(string.Empty),
                Pseudo = node["pseudo"].AsString(string.Empty),
                Online = node["online"].AsBool(),
                InGame = node["in_game"].AsBool(),
                Joinable = node["joinable"].AsBool(),
                LobbyId = node["lobby_id"].AsString(null),
                PlayingGameId = node["playing_game_id"].AsString(null),
            };
        }
    }

    /// <summary>What an <see cref="ArcaneFriendEvent"/> is about.</summary>
    public enum ArcaneFriendEventType
    {
        /// <summary>Ignore it.</summary>
        Unknown = 0,

        Presence,

        /// <summary>Changes were lost: re-read <see cref="ArcaneFriends.List"/>.</summary>
        Resync,
    }

    /// <summary>A presence change.</summary>
    public sealed class ArcaneFriendEvent
    {
        private ArcaneFriendEvent()
        {
        }

        public ArcaneFriendEventType Type { get; private set; }

        /// <summary>Null on Resync.</summary>
        public string UserId { get; private set; }

        public bool Online { get; private set; }

        public bool InGame { get; private set; }

        /// <summary>Null when not playing.</summary>
        public string PlayingGameId { get; private set; }

        public bool Joinable { get; private set; }

        /// <summary>Same as <see cref="ArcaneFriend.LobbyId"/>.</summary>
        public string LobbyId { get; private set; }

        internal static ArcaneFriendEvent FromJson(ArcaneJson node)
        {
            return new ArcaneFriendEvent
            {
                Type = ParseType(node["type"].AsString(string.Empty)),
                UserId = node["user_id"].AsString(null),
                Online = node["online"].AsBool(),
                InGame = node["in_game"].AsBool(),
                PlayingGameId = node["playing_game_id"].AsString(null),
                Joinable = node["joinable"].AsBool(),
                LobbyId = node["lobby_id"].AsString(null),
            };
        }

        private static ArcaneFriendEventType ParseType(string raw)
        {
            switch (raw)
            {
                case "presence":
                    return ArcaneFriendEventType.Presence;
                case "resync":
                    return ArcaneFriendEventType.Resync;
                default:
                    return ArcaneFriendEventType.Unknown;
            }
        }
    }

    /// <summary>Friends list and its freshness.</summary>
    public sealed class ArcaneFriendList
    {
        internal ArcaneFriendList(ArcaneFriend[] friends, bool stale)
        {
            Friends = friends;
            Stale = stale;
        }

        public ArcaneFriend[] Friends { get; private set; }

        /// <summary>Served from the desktop app cache while offline.</summary>
        public bool Stale { get; private set; }

        internal static ArcaneFriendList Empty()
        {
            return new ArcaneFriendList(Array.Empty<ArcaneFriend>(), false);
        }
    }

    /// <summary><see cref="List"/> blocks: not from Update (the desktop app caches 15 s). For live presence call <see cref="Subscribe"/>.</summary>
    public sealed class ArcaneFriends
    {
        internal ArcaneFriends()
        {
        }

        /// <summary>Raised on the main thread after <see cref="Subscribe"/>. With no handler, the queue is left to <see cref="PollEvents"/>.</summary>
        public event Action<ArcaneFriendEvent> PresenceChanged;

        /// <summary>Events were lost: re-read <see cref="List"/>. Raised on the main thread.</summary>
        public event Action<ArcaneFriendEvent> ResyncRequested;

        /// <summary>Call after <see cref="Arcane.Init"/> (no-op before). Never blocks or throws; see <see cref="ArcaneSessionInfo.FriendEvents"/> for support.</summary>
        public void Subscribe()
        {
            if (!ArcaneNative.IsAvailable)
            {
                return;
            }

            ArcaneNative.arcane_sdk_friends_subscribe();
        }

        /// <summary>Drains the queue (memory only); empty before <see cref="Subscribe"/>. With a handler attached the runtime drains it too, and each event reaches only one of you.</summary>
        public ArcaneFriendEvent[] PollEvents()
        {
            ArcaneJson root;
            ArcaneError error;
            if (!ArcaneCall.ReadJson(
                    ArcaneNative.arcane_sdk_friend_events_json,
                    ArcaneBuffer.ListBufferSize,
                    out root,
                    out error))
            {
                return Array.Empty<ArcaneFriendEvent>();
            }

            var events = new List<ArcaneFriendEvent>();
            foreach (var node in root["events"].Items)
            {
                events.Add(ArcaneFriendEvent.FromJson(node));
            }

            return events.ToArray();
        }

        internal void PumpEvents()
        {
            if (PresenceChanged == null && ResyncRequested == null)
            {
                return;
            }

            foreach (var friendEvent in PollEvents())
            {
                Dispatch(friendEvent);
            }
        }

        private void Dispatch(ArcaneFriendEvent friendEvent)
        {
            switch (friendEvent.Type)
            {
                case ArcaneFriendEventType.Presence:
                    Raise(PresenceChanged, friendEvent);
                    break;
                case ArcaneFriendEventType.Resync:
                    Raise(ResyncRequested, friendEvent);
                    break;
            }
        }

        private static void Raise(Action<ArcaneFriendEvent> handler, ArcaneFriendEvent friendEvent)
        {
            if (handler == null)
            {
                return;
            }

            try
            {
                handler(friendEvent);
            }
            catch (Exception exception)
            {
                ArcaneLog.Exception(exception);
            }
        }

        /// <summary>Blocks: not from Update.</summary>
        public bool TryList(out ArcaneFriendList friends, out ArcaneError error)
        {
            friends = ArcaneFriendList.Empty();

            ArcaneJson root;
            if (!ArcaneCall.ReadJson(
                    ArcaneNative.arcane_sdk_friends_json,
                    ArcaneBuffer.ListBufferSize,
                    out root,
                    out error))
            {
                return false;
            }

            var parsed = new List<ArcaneFriend>();
            foreach (var node in root["friends"].Items)
            {
                parsed.Add(ArcaneFriend.FromJson(node));
            }

            friends = new ArcaneFriendList(parsed.ToArray(), root["stale"].AsBool());
            return true;
        }

        public ArcaneFriendList List()
        {
            ArcaneFriendList friends;
            ArcaneError error;
            if (!TryList(out friends, out error))
            {
                throw new ArcaneException(error);
            }

            return friends;
        }

        /// <summary>The request shows up in their launcher.</summary>
        public bool TrySendRequest(string userId, out ArcaneError error)
        {
            if (string.IsNullOrEmpty(userId))
            {
                error = ArcaneError.Argument(
                    "The player's user id is required.",
                    "User ids come from a lobby's members.");
                return false;
            }

            byte[] target = ArcaneBuffer.ToUtf8(userId);
            try
            {
                return ArcaneCall.Run(
                    (buffer, length) => ArcaneNative.arcane_sdk_friend_request(target, buffer, length),
                    out error);
            }
            catch (EntryPointNotFoundException)
            {
                error = ArcaneError.InvalidResponse(
                    "The installed Arcane native plugin predates friend requests. Reinstall the native plugins of this package version.");
                return false;
            }
        }

        public void SendRequest(string userId)
        {
            ArcaneError error;
            if (!TrySendRequest(userId, out error))
            {
                throw new ArcaneException(error);
            }
        }

        /// <summary>Background send; false on failure.</summary>
        public Task<bool> SendRequestAsync(string userId)
        {
            return Task.Run(() =>
            {
                ArcaneError ignored;
                return TrySendRequest(userId, out ignored);
            });
        }

        /// <summary>Background <see cref="List"/>; empty on failure.</summary>
        public Task<ArcaneFriendList> ListAsync()
        {
            return Task.Run(() =>
            {
                ArcaneFriendList friends;
                ArcaneError ignored;
                return TryList(out friends, out ignored) ? friends : ArcaneFriendList.Empty();
            });
        }
    }
}
