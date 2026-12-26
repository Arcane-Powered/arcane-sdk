// SPDX-License-Identifier: MIT OR Apache-2.0
using System;
using System.Collections.Generic;
using ArcanePowered.Json;

namespace ArcanePowered
{
    /// <summary>Only a Public lobby is listed by search.</summary>
    public enum ArcaneLobbyVisibility
    {
        /// <summary>Friends join from the launcher.</summary>
        Friends = 0,

        /// <summary>Only players with the six-character code can join.</summary>
        Code = 1,

        /// <summary>Friends, or anyone with the code.</summary>
        FriendsAndCode = 2,

        /// <summary>Any owner finds it by search and joins by id; friends see it in the launcher.</summary>
        Public = 3,
    }

    /// <summary>What happens when the host leaves or their session ends. <see cref="ArcaneLobbies.Close(string)"/> always ends the lobby.</summary>
    public enum ArcaneHostLeave
    {
        /// <summary>The lobby ends. Default.</summary>
        Close = 0,

        /// <summary>Longest-standing member becomes host: MemberLeft, then HostChanged. Closes if nobody is left.</summary>
        Transfer = 1,
    }

    public sealed class ArcaneLobbyMember
    {
        private ArcaneLobbyMember()
        {
        }

        public string UserId { get; private set; }

        public string Pseudo { get; private set; }

        /// <summary>What their game passed on create or join.</summary>
        public byte[] Payload { get; private set; }

        internal static ArcaneLobbyMember FromJson(ArcaneJson node)
        {
            return new ArcaneLobbyMember
            {
                UserId = node["user_id"].AsString(string.Empty),
                Pseudo = node["pseudo"].AsString(string.Empty),
                Payload = ArcaneLobby.DecodePayload(node["payload"].AsString()),
            };
        }
    }

    /// <summary>A snapshot; later changes arrive as lobby events.</summary>
    public sealed class ArcaneLobby
    {
        /// <summary>Before base64.</summary>
        public const int MaxPayloadBytes = 4096;

        private ArcaneLobby()
        {
        }

        public string LobbyId { get; private set; }

        /// <summary>May be null.</summary>
        public string JoinCode { get; private set; }

        public string HostUserId { get; private set; }

        /// <summary>What a joining player connects to.</summary>
        public byte[] HostPayload { get; private set; }

        public ArcaneLobbyMember[] Members { get; private set; }

        public int MaxPlayers { get; private set; }

        public IReadOnlyDictionary<string, string> Metadata { get; private set; }

        /// <summary>Close when Arcane does not say (older desktop app).</summary>
        public ArcaneHostLeave HostLeave { get; private set; }

        internal static ArcaneLobby FromJson(ArcaneJson root)
        {
            var members = new List<ArcaneLobbyMember>();
            foreach (var node in root["members"].Items)
            {
                members.Add(ArcaneLobbyMember.FromJson(node));
            }

            return new ArcaneLobby
            {
                LobbyId = root["lobby_id"].AsString(string.Empty),
                JoinCode = root["join_code"].AsString(),
                HostUserId = root["host_user_id"].AsString(string.Empty),
                HostPayload = DecodePayload(root["host_payload"].AsString()),
                Members = members.ToArray(),
                MaxPlayers = (int)root["max_players"].AsLong(),
                Metadata = ReadMetadata(root["metadata"]),
                HostLeave = root["host_leave"].AsString() == "transfer"
                    ? ArcaneHostLeave.Transfer
                    : ArcaneHostLeave.Close,
            };
        }

        internal static IReadOnlyDictionary<string, string> ReadMetadata(ArcaneJson node)
        {
            var metadata = new Dictionary<string, string>();
            foreach (var member in node.Members())
            {
                string value = member.Value.AsString();
                if (value != null)
                {
                    metadata[member.Key] = value;
                }
            }

            return metadata;
        }

        // A bad blob decodes to empty rather than throwing into the game frame.
        internal static byte[] DecodePayload(string base64)
        {
            if (string.IsNullOrEmpty(base64))
            {
                return Array.Empty<byte>();
            }

            try
            {
                return Convert.FromBase64String(base64);
            }
            catch (FormatException)
            {
                return Array.Empty<byte>();
            }
        }
    }

    public enum ArcaneLobbyEventType
    {
        /// <summary>Ignore it.</summary>
        Unknown = 0,

        Invite,

        MemberJoined,

        /// <summary>When the host of a Transfer lobby leaves, <see cref="HostChanged"/> follows.</summary>
        MemberLeft,

        /// <summary>Host closed it, left or dropped from a Close lobby, or left a Transfer lobby with nobody behind.</summary>
        LobbyClosed,

        LobbyUpdated,

        /// <summary>Events were lost: re-read your lobbies with <see cref="ArcaneLobbies.Get"/>.</summary>
        Resync,

        /// <summary><see cref="ArcaneLobbyEvent.UserId"/> is the new host. The coop network closes (<c>host_changed</c>): reopen it.</summary>
        HostChanged,
    }

    /// <summary>A lobby event or invite. Which fields are set depends on <see cref="Type"/>.</summary>
    public sealed class ArcaneLobbyEvent
    {
        private ArcaneLobbyEvent()
        {
        }

        public ArcaneLobbyEventType Type { get; private set; }

        /// <summary>Null on Resync.</summary>
        public string LobbyId { get; private set; }

        /// <summary>On Invite, if the lobby has one.</summary>
        public string JoinCode { get; private set; }

        /// <summary>On Invite.</summary>
        public string FromUserId { get; private set; }

        /// <summary>On MemberJoined, MemberLeft, HostChanged (the new host).</summary>
        public string UserId { get; private set; }

        /// <summary>On Invite and MemberJoined.</summary>
        public string Pseudo { get; private set; }

        /// <summary>On MemberJoined: connect to it.</summary>
        public byte[] Payload { get; private set; }

        /// <summary>On LobbyUpdated.</summary>
        public IReadOnlyDictionary<string, string> Metadata { get; private set; }

        internal static ArcaneLobbyEvent FromJson(ArcaneJson node)
        {
            return new ArcaneLobbyEvent
            {
                Type = ParseType(node["type"].AsString()),
                LobbyId = node["lobby_id"].AsString(),
                JoinCode = node["join_code"].AsString(),
                FromUserId = node["from_user_id"].AsString(),
                UserId = node["user_id"].AsString(),
                Pseudo = node["pseudo"].AsString(),
                Payload = ArcaneLobby.DecodePayload(node["payload"].AsString()),
                Metadata = ArcaneLobby.ReadMetadata(node["metadata"]),
            };
        }

        private static ArcaneLobbyEventType ParseType(string value)
        {
            switch (value)
            {
                case "invite": return ArcaneLobbyEventType.Invite;
                case "member_joined": return ArcaneLobbyEventType.MemberJoined;
                case "member_left": return ArcaneLobbyEventType.MemberLeft;
                case "lobby_closed": return ArcaneLobbyEventType.LobbyClosed;
                case "lobby_updated": return ArcaneLobbyEventType.LobbyUpdated;
                case "host_changed": return ArcaneLobbyEventType.HostChanged;
                case "resync": return ArcaneLobbyEventType.Resync;
                default: return ArcaneLobbyEventType.Unknown;
            }
        }
    }

    /// <summary>Options for <see cref="ArcaneLobbies.Create(ArcaneLobbyOptions)"/>.</summary>
    public sealed class ArcaneLobbyOptions
    {
        public const int MaxMetadataPairs = 16;

        /// <summary>2 to 64, host included.</summary>
        public int MaxPlayers { get; set; } = 4;

        public ArcaneLobbyVisibility Visibility { get; set; } = ArcaneLobbyVisibility.Friends;

        /// <summary>Max <see cref="ArcaneLobby.MaxPayloadBytes"/> bytes, or null.</summary>
        public byte[] Payload { get; set; }

        /// <summary>Keys: 1-32 chars of a-z, 0-9, _. Values: max 128 chars.</summary>
        public IDictionary<string, string> Metadata { get; set; } = new Dictionary<string, string>();

        public ArcaneHostLeave HostLeave { get; set; } = ArcaneHostLeave.Close;
    }

    /// <summary>What <see cref="ArcaneLobbies.Search(ArcaneLobbyQuery)"/> looks for.</summary>
    public sealed class ArcaneLobbyQuery
    {
        public const int MaxResults = 50;

        /// <summary>Every pair must match exactly.</summary>
        public IDictionary<string, string> Filters { get; set; } = new Dictionary<string, string>();

        /// <summary>Excludes full lobbies.</summary>
        public bool HasFreeSlot { get; set; } = true;

        /// <summary>1 to <see cref="MaxResults"/>.</summary>
        public int Limit { get; set; } = 20;
    }

    public sealed class ArcaneLobbySummary
    {
        private ArcaneLobbySummary()
        {
        }

        public string LobbyId { get; private set; }

        public string HostUserId { get; private set; }

        public string HostPseudo { get; private set; }

        /// <summary>Player count, host included.</summary>
        public int Members { get; private set; }

        public int MaxPlayers { get; private set; }

        public IReadOnlyDictionary<string, string> Metadata { get; private set; }

        /// <summary>Friends' lobbies come first.</summary>
        public bool HostIsFriend { get; private set; }

        internal static ArcaneLobbySummary FromJson(ArcaneJson node)
        {
            return new ArcaneLobbySummary
            {
                LobbyId = node["lobby_id"].AsString(string.Empty),
                HostUserId = node["host_user_id"].AsString(string.Empty),
                HostPseudo = node["host_pseudo"].AsString(string.Empty),
                Members = (int)node["members"].AsLong(),
                MaxPlayers = (int)node["max_players"].AsLong(),
                Metadata = ArcaneLobby.ReadMetadata(node["metadata"]),
                HostIsFriend = node["host_is_friend"].AsBool(),
            };
        }
    }
}
