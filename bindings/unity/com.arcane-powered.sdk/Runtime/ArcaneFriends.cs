// SPDX-License-Identifier: MIT OR Apache-2.0
using System;
using System.Collections.Generic;
using System.Threading.Tasks;
using ArcanePowered.Json;
using ArcanePowered.Native;

namespace ArcanePowered
{
    /// <summary>One of this player's friends on Arcane, with their presence.</summary>
    public sealed class ArcaneFriend
    {
        private ArcaneFriend()
        {
        }

        /// <summary>Their Arcane account id — what <see cref="ArcaneLobbies.Invite"/> takes.</summary>
        public string UserId { get; private set; }

        /// <summary>Their display name on Arcane.</summary>
        public string Pseudo { get; private set; }

        /// <summary>Whether they are online.</summary>
        public bool Online { get; private set; }

        /// <summary>Whether they are playing <em>this</em> title right now.</summary>
        public bool InGame { get; private set; }

        /// <summary>
        /// Whether <see cref="LobbyId"/> has a free slot — check it before passing
        /// <see cref="LobbyId"/> to <see cref="ArcaneLobbies.Join"/>.
        /// </summary>
        public bool Joinable { get; private set; }

        /// <summary>
        /// Their lobby of this title other than a code lobby, full or not, or <see langword="null"/>.
        /// </summary>
        public string LobbyId { get; private set; }

        /// <summary>
        /// The title they are playing, whichever it is, or <see langword="null"/>
        /// when they are in none. <see cref="InGame"/> is this compared against
        /// your own game id; this is what tells "online" apart from "online but
        /// busy in another game".
        /// </summary>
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

    /// <summary>What a <see cref="ArcaneFriendEvent"/> is about.</summary>
    public enum ArcaneFriendEventType
    {
        /// <summary>An event type this package does not know — ignore it.</summary>
        Unknown = 0,

        /// <summary>A friend came online, went offline, started or stopped playing, or changed lobby.</summary>
        Presence,

        /// <summary>
        /// Changes were lost before this client read them. Re-read the list with
        /// <see cref="ArcaneFriends.List"/>; nothing else is implied.
        /// </summary>
        Resync,
    }

    /// <summary>One thing that changed about a friend since the last drain.</summary>
    public sealed class ArcaneFriendEvent
    {
        private ArcaneFriendEvent()
        {
        }

        /// <summary>What this event is.</summary>
        public ArcaneFriendEventType Type { get; private set; }

        /// <summary>
        /// The friend this is about, or <see langword="null"/> for a
        /// <see cref="ArcaneFriendEventType.Resync"/>, which names nobody.
        /// </summary>
        public string UserId { get; private set; }

        /// <summary>Whether they are signed in to Arcane right now.</summary>
        public bool Online { get; private set; }

        /// <summary>Whether they are playing <em>this</em> title.</summary>
        public bool InGame { get; private set; }

        /// <summary>The title they are playing, or <see langword="null"/>.</summary>
        public string PlayingGameId { get; private set; }

        /// <summary>Whether <see cref="LobbyId"/> has a free slot.</summary>
        public bool Joinable { get; private set; }

        /// <summary>Same meaning as <see cref="ArcaneFriend.LobbyId"/>.</summary>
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

    /// <summary>A friends list, and whether it came from the desktop app's cache.</summary>
    public sealed class ArcaneFriendList
    {
        internal ArcaneFriendList(ArcaneFriend[] friends, bool stale)
        {
            Friends = friends;
            Stale = stale;
        }

        /// <summary>The friends, in the order Arcane returned them.</summary>
        public ArcaneFriend[] Friends { get; private set; }

        /// <summary>
        /// <see langword="true"/> when the desktop app answered from its cache
        /// because it is offline. The list is still usable.
        /// </summary>
        public bool Stale { get; private set; }

        internal static ArcaneFriendList Empty()
        {
            return new ArcaneFriendList(Array.Empty<ArcaneFriend>(), false);
        }
    }

    /// <summary>
    /// This player's friends. Reached through <see cref="Arcane.Friends"/>.
    /// </summary>
    /// <remarks>
    /// <see cref="List"/> makes one synchronous loopback call — call it when a
    /// menu opens or on a timer of your own, never from <c>Update</c>. The
    /// desktop app caches the answer for 15 seconds, so a tighter timer buys
    /// nothing.
    ///
    /// To follow presence live instead of re-listing, call
    /// <see cref="Subscribe"/> once and handle <see cref="PresenceChanged"/>.
    /// Nothing is collected until you subscribe.
    /// </remarks>
    public sealed class ArcaneFriends
    {
        internal ArcaneFriends()
        {
        }

        /// <summary>A friend came online, went offline, started or stopped playing, or changed lobby.</summary>
        /// <remarks>
        /// Raised on Unity's main thread by <see cref="ArcaneRuntime"/>, once
        /// you have called <see cref="Subscribe"/>. Handling this event is also
        /// what turns the pump on: with no handler attached the queue is left
        /// for <see cref="PollEvents"/> to drain yourself.
        /// </remarks>
        public event Action<ArcaneFriendEvent> PresenceChanged;

        /// <summary>
        /// Presence changes were lost before this client read them — re-read
        /// <see cref="List"/>. Nothing else is implied.
        /// </summary>
        /// <remarks>Raised on Unity's main thread, like <see cref="PresenceChanged"/>.</remarks>
        public event Action<ArcaneFriendEvent> ResyncRequested;

        /// <summary>Start collecting presence changes on the SDK's background thread.</summary>
        /// <remarks>
        /// Call it once, when your friends UI opens and after <see cref="Arcane.Init"/>
        /// succeeded: before that it does nothing. It never blocks and never
        /// throws: a desktop app that predates the route retires collecting
        /// silently, which shows up as <c>"unavailable"</c> in
        /// <see cref="ArcaneSessionInfo.FriendEvents"/>. Calling it again is free.
        /// </remarks>
        public void Subscribe()
        {
            if (!ArcaneNative.IsAvailable)
            {
                return;
            }

            ArcaneNative.arcane_sdk_friends_subscribe();
        }

        /// <summary>Take every presence change collected since the last call, oldest first.</summary>
        /// <remarks>
        /// Memory only — the SDK's background thread does the asking — so this
        /// is cheap enough to call once a second. It <em>drains</em> the queue:
        /// subscribe to <see cref="PresenceChanged"/> and let
        /// <see cref="ArcaneRuntime"/> pump it, or attach no handler and call
        /// this yourself. Doing both means each event reaches only one of them.
        /// Always empty until <see cref="Subscribe"/> has been called.
        /// </remarks>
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

        /// <summary>
        /// Drain the queue and raise the C# events. Called by
        /// <see cref="ArcaneRuntime"/> on the main thread.
        /// </summary>
        /// <remarks>
        /// A no-op while nobody handles the events, so a game that drains with
        /// <see cref="PollEvents"/> itself never has them taken from under it.
        /// </remarks>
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

        /// <summary>
        /// Raise one handler chain. A subscriber that throws must not swallow
        /// the events queued behind it, so the failure is reported and the pump
        /// carries on.
        /// </summary>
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

        /// <summary>The friends list, answering <see langword="false"/> instead of throwing.</summary>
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

        /// <summary>The friends list, throwing <see cref="ArcaneException"/> on failure.</summary>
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

        /// <summary>
        /// Send a friend request, answering <see langword="false"/> instead of throwing.
        /// </summary>
        /// <remarks>
        /// <paramref name="userId"/> is typically an <see cref="ArcaneLobbyMember.UserId"/>.
        /// The request shows up in their launcher, where they accept it.
        /// </remarks>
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

        /// <summary>Send a friend request, throwing on failure.</summary>
        public void SendRequest(string userId)
        {
            ArcaneError error;
            if (!TrySendRequest(userId, out error))
            {
                throw new ArcaneException(error);
            }
        }

        /// <summary>Send a friend request on a background thread.</summary>
        /// <remarks>
        /// Completes off Unity's main thread, so hand the result back with
        /// <see cref="Arcane.RunOnMainThread"/> before you touch the scene. A failure
        /// answers <see langword="false"/> and leaves the reason in <see cref="Arcane.LastError"/> —
        /// use the <c>Try…</c> form to be handed the error itself.
        /// </remarks>
        public Task<bool> SendRequestAsync(string userId)
        {
            return Task.Run(() =>
            {
                ArcaneError ignored;
                return TrySendRequest(userId, out ignored);
            });
        }

        /// <summary>The friends list, fetched on a background thread.</summary>
        /// <remarks>
        /// Completes off Unity's main thread, so hand the result back with
        /// <see cref="Arcane.RunOnMainThread"/> before you touch the scene. A failure
        /// answers an empty list and leaves the reason in <see cref="Arcane.LastError"/> —
        /// use the <c>Try…</c> form to be handed the error itself.
        /// </remarks>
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
