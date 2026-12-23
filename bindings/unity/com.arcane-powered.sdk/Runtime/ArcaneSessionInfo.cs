// SPDX-License-Identifier: MIT OR Apache-2.0
using ArcanePowered.Json;

namespace ArcanePowered
{
    public enum ArcaneTracking
    {
        /// <summary>Not measured: no Arcane account, or ARCANE_OFFLINE_ONLY.</summary>
        Disabled = 0,

        /// <summary>Measured, not yet accepted by the desktop app.</summary>
        Pending,

        /// <summary>Reported once a minute; FPS in 30 s windows.</summary>
        Active,
    }

    /// <summary>Whether events (lobby or friend) are polled.</summary>
    public enum ArcaneLobbyPolling
    {
        Off = 0,

        Active,

        /// <summary>Desktop app too old; polling will not restart.</summary>
        Unavailable,
    }

    public sealed class ArcaneSessionInfo
    {
        private ArcaneSessionInfo()
        {
        }

        /// <summary>Null until the desktop app accepts the run.</summary>
        public string SessionId { get; private set; }

        public ArcaneTracking Tracking { get; private set; }

        public long PlayedSeconds { get; private set; }

        public bool FpsSampling { get; private set; }

        public int SamplesTaken { get; private set; }

        /// <summary>Null before the first window closes.</summary>
        public float? LastFpsAverage { get; private set; }

        public ArcaneLobbyPolling LobbyEvents { get; private set; }

        /// <summary>Armed by <see cref="ArcaneFriends.Subscribe"/>.</summary>
        public ArcaneLobbyPolling FriendEvents { get; private set; }

        internal static ArcaneSessionInfo Empty()
        {
            return new ArcaneSessionInfo
            {
                Tracking = ArcaneTracking.Disabled,
                LobbyEvents = ArcaneLobbyPolling.Off,
                FriendEvents = ArcaneLobbyPolling.Off,
            };
        }

        internal static ArcaneSessionInfo FromJson(ArcaneJson root)
        {
            return new ArcaneSessionInfo
            {
                SessionId = root["session_id"].AsString(),
                Tracking = ParseTracking(root["tracking"].AsString()),
                PlayedSeconds = root["played_seconds"].AsLong(),
                FpsSampling = root["fps_sampling"].AsBool(),
                SamplesTaken = (int)root["samples_taken"].AsLong(),
                LastFpsAverage = root["last_fps_avg"].AsNullableFloat(),
                LobbyEvents = ParsePolling(root["lobby_events"].AsString()),
                FriendEvents = ParsePolling(root["friend_events"].AsString()),
            };
        }

        private static ArcaneTracking ParseTracking(string value)
        {
            switch (value)
            {
                case "active": return ArcaneTracking.Active;
                case "pending": return ArcaneTracking.Pending;
                default: return ArcaneTracking.Disabled;
            }
        }

        private static ArcaneLobbyPolling ParsePolling(string value)
        {
            switch (value)
            {
                case "active": return ArcaneLobbyPolling.Active;
                case "unavailable": return ArcaneLobbyPolling.Unavailable;
                default: return ArcaneLobbyPolling.Off;
            }
        }
    }
}
