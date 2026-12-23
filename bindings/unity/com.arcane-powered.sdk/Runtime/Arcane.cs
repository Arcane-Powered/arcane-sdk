// SPDX-License-Identifier: MIT OR Apache-2.0
using System;
using System.Collections.Generic;
using System.Threading.Tasks;
using ArcanePowered.Json;
using ArcanePowered.Native;

namespace ArcanePowered
{
    /// <summary>Static entry point; <see cref="ArcaneRuntime"/> initialises it by default.</summary>
    public static class Arcane
    {
        private static readonly ArcaneAchievements AchievementsApi = new ArcaneAchievements();
        private static readonly ArcaneSaves SavesApi = new ArcaneSaves();
        private static readonly ArcaneFriends FriendsApi = new ArcaneFriends();
        private static readonly ArcaneLobbies LobbiesApi = new ArcaneLobbies();
        private static readonly ArcaneNet NetApi = new ArcaneNet();
        private static readonly Queue<Action> MainThreadWork = new Queue<Action>();

        /// <summary>False when the native plugin is missing from the project.</summary>
        public static bool IsPluginAvailable
        {
            get { return ArcaneNative.IsAvailable; }
        }

        public static bool IsInitialized
        {
            get { return ArcaneNative.IsAvailable && ArcaneNative.arcane_sdk_is_initialized() == 1; }
        }

        public static ArcaneAchievements Achievements
        {
            get { return AchievementsApi; }
        }

        public static ArcaneSaves Saves
        {
            get { return SavesApi; }
        }

        public static ArcaneFriends Friends
        {
            get { return FriendsApi; }
        }

        public static ArcaneLobbies Lobbies
        {
            get { return LobbiesApi; }
        }

        public static ArcaneNet Net
        {
            get { return NetApi; }
        }

        /// <summary>Ownership check; false, not a throw, when the player may not play. Blocks, and may wait for the desktop app to launch.</summary>
        public static bool TryInit(out ArcaneError error)
        {
            return ArcaneCall.Run(ArcaneNative.arcane_sdk_init, out error);
        }

        /// <summary>Like <see cref="TryInit"/> but throws <see cref="ArcaneException"/>.</summary>
        public static void Init()
        {
            ArcaneError error;
            if (!TryInit(out error))
            {
                throw new ArcaneException(error);
            }
        }

        /// <summary>
        /// Only for a title with DRM off in the portal: runs for anyone, owner or not. Without Arcane the client is
        /// disconnected, see <see cref="DisconnectedReason"/> and documentation/concepts/ownership.mdx.
        /// False only if the plugin is missing or the SDK fails. With AutoInitialize, use <see cref="DeclareDrmFree"/>.
        /// </summary>
        public static bool TryInitDrmFree(out ArcaneError error)
        {
            try
            {
                return ArcaneCall.Run(ArcaneNative.arcane_sdk_init_drm_free, out error);
            }
            catch (EntryPointNotFoundException)
            {
                error = ArcaneError.PluginMissing();
                return false;
            }
        }

        public static void InitDrmFree()
        {
            ArcaneError error;
            if (!TryInitDrmFree(out error))
            {
                throw new ArcaneException(error);
            }
        }

        /// <summary>
        /// Makes auto-init use <see cref="TryInitDrmFree"/>. Only for DRM-off titles; call it from a
        /// <c>[RuntimeInitializeOnLoadMethod(RuntimeInitializeLoadType.SubsystemRegistration)]</c> method.
        /// </summary>
        public static void DeclareDrmFree()
        {
            DrmFreeDeclared = true;
        }

        internal static bool DrmFreeDeclared { get; private set; }

        /// <summary>Why <see cref="TryInitDrmFree"/> left the client disconnected; null if connected or not initialised.</summary>
        public static ArcaneError DisconnectedReason
        {
            get
            {
                try
                {
                    string json = ArcaneCall.ReadValue(
                        ArcaneNative.arcane_sdk_disconnected_reason_json,
                        ArcaneBuffer.ErrorJsonBufferSize);
                    return json == null ? null : ArcaneError.FromJson(json);
                }
                catch (EntryPointNotFoundException)
                {
                    return ArcaneError.PluginMissing();
                }
            }
        }

        /// <summary>Ends the play session and drops the client. Safe without one; <see cref="ArcaneRuntime"/> calls it on quit.</summary>
        public static void Shutdown()
        {
            if (!ArcaneNative.IsAvailable)
            {
                return;
            }

            ArcaneNative.arcane_sdk_shutdown();
        }

        /// <summary>Re-runs the ownership check. On failure the client keeps its previous state.</summary>
        public static bool TryRefresh(out ArcaneError error)
        {
            return ArcaneCall.Run(ArcaneNative.arcane_sdk_refresh, out error);
        }

        public static void Refresh()
        {
            ArcaneError error;
            if (!TryRefresh(out error))
            {
                throw new ArcaneException(error);
            }
        }

        /// <summary>Background <see cref="TryRefresh"/>; false on failure.</summary>
        public static Task<bool> RefreshAsync()
        {
            return Task.Run(() =>
            {
                ArcaneError ignored;
                return TryRefresh(out ignored);
            });
        }

        /// <summary>Counts a frame for FPS sampling; cheap. Only needed if <see cref="ArcaneSettings.CountFrames"/> is off.</summary>
        public static void Frame()
        {
            if (!ArcaneNative.IsAvailable)
            {
                return;
            }

            ArcaneNative.arcane_sdk_frame();
        }

        /// <summary>Tags later FPS samples, e.g. "2560x1440", "high"; empty clears. Takes a lock: not per frame.</summary>
        public static bool TrySetGraphics(string resolution, string preset, out ArcaneError error)
        {
            if (!ArcaneNative.IsAvailable)
            {
                error = ArcaneError.PluginMissing();
                return false;
            }

            byte[] encodedResolution = ArcaneBuffer.ToUtf8(resolution ?? string.Empty);
            byte[] encodedPreset = ArcaneBuffer.ToUtf8(preset ?? string.Empty);

            if (ArcaneNative.arcane_sdk_set_graphics(encodedResolution, encodedPreset) == ArcaneNative.Ok)
            {
                error = null;
                return true;
            }

            error = IsInitialized
                ? ArcaneError.Argument("The Arcane SDK rejected the graphics settings.", null)
                : ArcaneError.NotInitialized();
            return false;
        }

        public static void SetGraphics(string resolution, string preset)
        {
            ArcaneError error;
            if (!TrySetGraphics(resolution, preset, out error))
            {
                throw new ArcaneException(error);
            }
        }

        /// <summary>Play session snapshot; memory only.</summary>
        public static ArcaneSessionInfo Session
        {
            get
            {
                if (!ArcaneNative.IsAvailable)
                {
                    return ArcaneSessionInfo.Empty();
                }

                string json;
                if (ArcaneBuffer.Read(
                        ArcaneNative.arcane_sdk_session_json,
                        ArcaneBuffer.SessionBufferSize,
                        out json) < 0)
                {
                    return ArcaneSessionInfo.Empty();
                }

                ArcaneJson root;
                return ArcaneJson.TryParse(json, out root)
                    ? ArcaneSessionInfo.FromJson(root)
                    : ArcaneSessionInfo.Empty();
            }
        }

        /// <summary>Ownership as of the last check.</summary>
        public static ArcaneOwnership Ownership
        {
            get
            {
                if (!ArcaneNative.IsAvailable)
                {
                    return ArcaneOwnership.NotInitialized;
                }

                switch (ArcaneNative.arcane_sdk_ownership())
                {
                    case ArcaneNative.OwnershipOwned: return ArcaneOwnership.Owned;
                    case ArcaneNative.OwnershipDrmDisabled: return ArcaneOwnership.DrmDisabled;
                    default: return ArcaneOwnership.NotInitialized;
                }
            }
        }

        /// <summary>True for a valid ticket or a DRM-free title.</summary>
        public static bool IsOwned
        {
            get
            {
                ArcaneOwnership ownership = Ownership;
                return ownership == ArcaneOwnership.Owned || ownership == ArcaneOwnership.DrmDisabled;
            }
        }

        /// <summary>Null when unknown.</summary>
        public static DateTimeOffset? TicketExpiresAt
        {
            get { return FromUnix(ArcaneNative.IsAvailable ? ArcaneNative.arcane_sdk_ticket_expires_at() : -1); }
        }

        /// <summary>Null when unknown.</summary>
        public static DateTimeOffset? CheckedAt
        {
            get { return FromUnix(ArcaneNative.IsAvailable ? ArcaneNative.arcane_sdk_checked_at() : -1); }
        }

        /// <summary>Arcane account id; null before init.</summary>
        public static string UserId
        {
            get { return ArcaneCall.ReadValue(ArcaneNative.arcane_sdk_user_id, ArcaneBuffer.IdBufferSize); }
        }

        /// <summary>Null before init.</summary>
        public static string GameId
        {
            get { return ArcaneCall.ReadValue(ArcaneNative.arcane_sdk_game_id, ArcaneBuffer.IdBufferSize); }
        }

        /// <summary>Fingerprint of this machine and account; null before init.</summary>
        public static string DeviceHash
        {
            get { return ArcaneCall.ReadValue(ArcaneNative.arcane_sdk_device_hash, ArcaneBuffer.IdBufferSize); }
        }

        /// <summary>Last failure on the calling thread; null if none since the last success. Not set by the Async methods.</summary>
        public static ArcaneError LastError
        {
            get { return ArcaneError.FromLastError(); }
        }

        /// <summary>Runs on the main thread next frame; inline on the caller if no <see cref="ArcaneRuntime"/> exists.</summary>
        public static void RunOnMainThread(Action work)
        {
            if (work == null)
            {
                return;
            }

            if (!MainThreadPumpActive)
            {
                work();
                return;
            }

            lock (MainThreadWork)
            {
                MainThreadWork.Enqueue(work);
            }
        }

        internal static bool MainThreadPumpActive { get; set; }

        internal static void DrainMainThreadWork()
        {
            while (true)
            {
                Action work;
                lock (MainThreadWork)
                {
                    if (MainThreadWork.Count == 0)
                    {
                        return;
                    }

                    work = MainThreadWork.Dequeue();
                }

                try
                {
                    work();
                }
                catch (Exception exception)
                {
                    ArcaneLog.Exception(exception);
                }
            }
        }

        private static DateTimeOffset? FromUnix(long seconds)
        {
            return seconds < 0 || seconds > 253402300799L
                ? (DateTimeOffset?)null
                : DateTimeOffset.FromUnixTimeSeconds(seconds);
        }
    }
}
