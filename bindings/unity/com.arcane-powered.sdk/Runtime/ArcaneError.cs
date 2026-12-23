// SPDX-License-Identifier: MIT OR Apache-2.0
using System;
using System.Collections.Generic;
using System.Text;
using ArcanePowered.Json;
using ArcanePowered.Native;

namespace ArcanePowered
{
    /// <summary>Stable failure codes. Newer SDK codes read as Unknown; <see cref="ArcaneError.CodeName"/> keeps the string.</summary>
    public enum ArcaneErrorCode
    {
        Unknown = 0,

        /// <summary>No ticket for this account, or an empty one while DRM is on.</summary>
        TicketMissing,

        TicketExpired,

        TicketInvalid,

        DeviceMismatch,

        ClockRollback,

        NotOwned,

        /// <summary>A free-period copy whose access ended.</summary>
        AccessExpired,

        /// <summary>Pre-order launched before release.</summary>
        NotReleased,

        /// <summary>A demo copy running the full build.</summary>
        DemoBuildRequired,

        /// <summary>No usable offline ticket; refresh needs the network.</summary>
        NetworkRequired,

        NotAuthenticated,

        /// <summary>Desktop app unreachable or could not be launched.</summary>
        ArcaneUnavailable,

        /// <summary>Desktop app too old for this call.</summary>
        FeatureUnavailable,

        UnknownAchievement,

        LobbyNotFound,

        LobbyFull,

        /// <summary>Host closed it, or their play session expired.</summary>
        LobbyClosed,

        NotFriends,

        /// <summary><c>ARCANE_GAME_ID</c> unset: started outside Arcane.</summary>
        MissingGameId,

        InvalidGameId,

        InvalidArgument,

        /// <summary>Several accounts hold a ticket; which is signed in is unknown.</summary>
        AmbiguousSession,

        NotInitialized,

        Internal,

        /// <summary>Raised by this package: native plugin not loaded.</summary>
        PluginMissing,

        /// <summary>Raised by this package: unreadable SDK answer.</summary>
        InvalidResponse,

        NotHost,

        RateLimited,

        UserNotFound,

        AlreadyFriends,

        NotInLobby,

        NoOpenSession,

        SlotInvalid,

        SlotTooLarge,

        TooManySlots,

        /// <summary>Save calls are disabled by ARCANE_OFFLINE_ONLY.</summary>
        Offline,

        /// <summary>Local and cloud saves differ; resolve in the launcher.</summary>
        Conflict,

        /// <summary>Cloud storage quota or device limit exceeded.</summary>
        Quota,
    }

    /// <summary>A failure: stable code, player-safe message, hint and context for logs.</summary>
    public sealed class ArcaneError
    {
        private static readonly Dictionary<string, string> NoContext = new Dictionary<string, string>(0);

        private ArcaneError(
            ArcaneErrorCode code,
            string codeName,
            string message,
            string hint,
            bool retryable,
            Dictionary<string, string> context)
        {
            Code = code;
            CodeName = codeName ?? "unknown";
            Message = message ?? string.Empty;
            Hint = hint;
            Retryable = retryable;
            Context = context ?? NoContext;
        }

        public ArcaneErrorCode Code { get; private set; }

        public string CodeName { get; private set; }

        /// <summary>Safe to show a player.</summary>
        public string Message { get; private set; }

        /// <summary>For logs; may be null.</summary>
        public string Hint { get; private set; }

        /// <summary>Retrying can succeed once the player fixes something.</summary>
        public bool Retryable { get; private set; }

        public IDictionary<string, string> Context { get; private set; }

        public override string ToString()
        {
            var builder = new StringBuilder();
            builder.Append(CodeName).Append(": ").Append(Message);

            if (!string.IsNullOrEmpty(Hint))
            {
                builder.Append(" — ").Append(Hint);
            }

            if (Context.Count > 0)
            {
                builder.Append(" (");
                bool first = true;
                foreach (var entry in Context)
                {
                    if (!first)
                    {
                        builder.Append(", ");
                    }

                    builder.Append(entry.Key).Append('=').Append(entry.Value);
                    first = false;
                }

                builder.Append(')');
            }

            return builder.ToString();
        }

        internal static ArcaneError Local(ArcaneErrorCode code, string codeName, string message, string hint)
        {
            return new ArcaneError(code, codeName, message, hint, false, null);
        }

        internal static ArcaneError PluginMissing()
        {
            return Local(
                ArcaneErrorCode.PluginMissing,
                "plugin_missing",
                "The Arcane SDK native plugin could not be loaded.",
                "Build it with bindings/unity/build-plugins.sh, which writes it to " +
                "Assets/Plugins/Arcane, then let Unity import it.");
        }

        internal static ArcaneError NotInitialized()
        {
            return Local(
                ArcaneErrorCode.NotInitialized,
                "not_initialized",
                "The Arcane SDK client is not initialised.",
                "Call Arcane.Init() once at launch before reading client state.");
        }

        internal static ArcaneError Argument(string message, string hint)
        {
            return Local(ArcaneErrorCode.InvalidArgument, "invalid_argument", message, hint);
        }

        internal static ArcaneError InvalidResponse(string message)
        {
            return Local(
                ArcaneErrorCode.InvalidResponse,
                "invalid_response",
                message,
                "Check that the native plugin and this package are from the same SDK release.");
        }

        internal static ArcaneError Capture(byte[] errorBuffer)
        {
            ArcaneError structured = FromLastError();
            if (structured != null)
            {
                return structured;
            }

            string rendered = ArcaneBuffer.DecodeCString(errorBuffer);
            if (!string.IsNullOrEmpty(rendered))
            {
                return FromRendered(rendered);
            }

            return Local(
                ArcaneErrorCode.Unknown,
                "unknown",
                "The Arcane SDK reported a failure with no detail.",
                null);
        }

        internal static ArcaneError FromLastError()
        {
            if (!ArcaneNative.IsAvailable)
            {
                return null;
            }

            string json;
            int written = ArcaneBuffer.Read(
                ArcaneNative.arcane_sdk_last_error_json,
                ArcaneBuffer.ErrorJsonBufferSize,
                out json);

            if (written < 0)
            {
                return null;
            }

            return FromJson(json);
        }

        internal static ArcaneError FromJson(string json)
        {
            ArcaneJson root;
            if (!ArcaneJson.TryParse(json, out root) || root.Kind != ArcaneJsonKind.Object)
            {
                return null;
            }

            string codeName = root["code"].AsString("unknown");
            var context = new Dictionary<string, string>(StringComparer.Ordinal);
            foreach (var member in root["context"].Members())
            {
                context[member.Key] = member.Value.AsString(string.Empty);
            }

            return new ArcaneError(
                ParseCode(codeName),
                codeName,
                root["message"].AsString(string.Empty),
                root["hint"].AsString(),
                root["retryable"].AsBool(),
                context);
        }

        internal static ArcaneError FromRendered(string rendered)
        {
            string codeName = "unknown";
            string rest = rendered;

            int separator = rendered.IndexOf(": ", StringComparison.Ordinal);
            if (separator > 0)
            {
                codeName = rendered.Substring(0, separator);
                rest = rendered.Substring(separator + 2);
            }

            string hint = null;
            int hintAt = rest.IndexOf(" — ", StringComparison.Ordinal);
            if (hintAt >= 0)
            {
                hint = rest.Substring(hintAt + 3);
                rest = rest.Substring(0, hintAt);
            }

            return new ArcaneError(ParseCode(codeName), codeName, rest, hint, false, null);
        }

        public static ArcaneErrorCode ParseCode(string codeName)
        {
            switch (codeName)
            {
                case "ticket_missing": return ArcaneErrorCode.TicketMissing;
                case "ticket_expired": return ArcaneErrorCode.TicketExpired;
                case "ticket_invalid": return ArcaneErrorCode.TicketInvalid;
                case "device_mismatch": return ArcaneErrorCode.DeviceMismatch;
                case "clock_rollback": return ArcaneErrorCode.ClockRollback;
                case "not_owned": return ArcaneErrorCode.NotOwned;
                case "access_expired": return ArcaneErrorCode.AccessExpired;
                case "not_released": return ArcaneErrorCode.NotReleased;
                case "demo_build_required": return ArcaneErrorCode.DemoBuildRequired;
                case "network_required": return ArcaneErrorCode.NetworkRequired;
                case "not_authenticated": return ArcaneErrorCode.NotAuthenticated;
                case "arcane_unavailable": return ArcaneErrorCode.ArcaneUnavailable;
                case "feature_unavailable": return ArcaneErrorCode.FeatureUnavailable;
                case "unknown_achievement": return ArcaneErrorCode.UnknownAchievement;
                case "lobby_not_found": return ArcaneErrorCode.LobbyNotFound;
                case "lobby_full": return ArcaneErrorCode.LobbyFull;
                case "lobby_closed": return ArcaneErrorCode.LobbyClosed;
                case "not_friends": return ArcaneErrorCode.NotFriends;
                case "missing_game_id": return ArcaneErrorCode.MissingGameId;
                case "invalid_game_id": return ArcaneErrorCode.InvalidGameId;
                case "invalid_argument": return ArcaneErrorCode.InvalidArgument;
                case "ambiguous_session": return ArcaneErrorCode.AmbiguousSession;
                case "not_initialized": return ArcaneErrorCode.NotInitialized;
                case "internal": return ArcaneErrorCode.Internal;
                case "plugin_missing": return ArcaneErrorCode.PluginMissing;
                case "invalid_response": return ArcaneErrorCode.InvalidResponse;
                case "not_host": return ArcaneErrorCode.NotHost;
                case "rate_limited": return ArcaneErrorCode.RateLimited;
                case "user_not_found": return ArcaneErrorCode.UserNotFound;
                case "already_friends": return ArcaneErrorCode.AlreadyFriends;
                case "not_in_lobby": return ArcaneErrorCode.NotInLobby;
                case "no_open_session": return ArcaneErrorCode.NoOpenSession;
                case "slot_invalid": return ArcaneErrorCode.SlotInvalid;
                case "slot_too_large": return ArcaneErrorCode.SlotTooLarge;
                case "too_many_slots": return ArcaneErrorCode.TooManySlots;
                case "offline": return ArcaneErrorCode.Offline;
                case "conflict": return ArcaneErrorCode.Conflict;
                case "quota": return ArcaneErrorCode.Quota;
                default: return ArcaneErrorCode.Unknown;
            }
        }
    }

    /// <summary>Thrown by the non-<c>Try</c> methods on failure.</summary>
    public sealed class ArcaneException : Exception
    {
        internal ArcaneException(ArcaneError error)
            : base(error == null ? "The Arcane SDK reported a failure." : error.ToString())
        {
            Error = error;
        }

        public ArcaneError Error { get; private set; }
    }
}
