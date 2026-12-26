// SPDX-License-Identifier: MIT OR Apache-2.0
using System;
using System.Collections.Generic;
using System.Threading.Tasks;
using ArcanePowered.Json;
using ArcanePowered.Native;

namespace ArcanePowered
{
    /// <summary>What the local cache knows about one achievement.</summary>
    public enum ArcaneUnlockState
    {
        /// <summary>List not loaded, or key not in it.</summary>
        Unknown = 0,

        Locked,

        Unlocked,
    }

    public sealed class ArcaneAchievement
    {
        private ArcaneAchievement()
        {
        }

        public string Key { get; private set; }

        public string Title { get; private set; }

        /// <summary>Sent even while hidden and locked: mask it yourself.</summary>
        public string Description { get; private set; }

        /// <summary>Null when the portal has none.</summary>
        public string IconUrl { get; private set; }

        /// <summary>Hidden until unlocked.</summary>
        public bool Hidden { get; private set; }

        /// <summary>Null while locked.</summary>
        public DateTimeOffset? UnlockedAt { get; private set; }

        public bool IsUnlocked
        {
            get { return UnlockedAt.HasValue; }
        }

        internal static ArcaneAchievement FromJson(ArcaneJson node)
        {
            long? unlockedAt = node["unlocked_at"].AsNullableLong();

            return new ArcaneAchievement
            {
                Key = node["key"].AsString(string.Empty),
                Title = node["title"].AsString(string.Empty),
                Description = node["description"].AsString(string.Empty),
                IconUrl = node["icon_url"].AsString(),
                Hidden = node["hidden"].AsBool(),
                UnlockedAt = unlockedAt.HasValue
                    ? DateTimeOffset.FromUnixTimeSeconds(unlockedAt.Value)
                    : (DateTimeOffset?)null,
            };
        }
    }

    /// <summary><see cref="Unlock"/> and <see cref="List"/> block: not from Update. <see cref="IsUnlocked"/> is memory only.</summary>
    public sealed class ArcaneAchievements
    {
        internal ArcaneAchievements()
        {
        }

        /// <summary>Idempotent; succeeds when already unlocked or queued while offline.</summary>
        public bool TryUnlock(string key, out ArcaneError error)
        {
            if (string.IsNullOrEmpty(key))
            {
                error = ArcaneError.Argument(
                    "An achievement key is required.",
                    "Pass the key from the Arcane portal — kebab-case (`first-blood`), up to 64 bytes.");
                return false;
            }

            byte[] encoded = ArcaneBuffer.ToUtf8(key);
            return ArcaneCall.Run(
                (buffer, length) => ArcaneNative.arcane_sdk_achievement_unlock(encoded, buffer, length),
                out error);
        }

        public void Unlock(string key)
        {
            ArcaneError error;
            if (!TryUnlock(key, out error))
            {
                throw new ArcaneException(error);
            }
        }

        /// <summary>Background <see cref="Unlock"/>; false on failure.</summary>
        public Task<bool> UnlockAsync(string key)
        {
            return Task.Run(() =>
            {
                ArcaneError ignored;
                return TryUnlock(key, out ignored);
            });
        }

        /// <summary>Also fills the cache <see cref="IsUnlocked"/> reads. Blocks.</summary>
        public bool TryList(out ArcaneAchievement[] achievements, out ArcaneError error)
        {
            achievements = Array.Empty<ArcaneAchievement>();

            ArcaneJson root;
            if (!ArcaneCall.ReadJson(
                    ArcaneNative.arcane_sdk_achievements_json,
                    ArcaneBuffer.ListBufferSize,
                    out root,
                    out error))
            {
                return false;
            }

            var parsed = new List<ArcaneAchievement>();
            foreach (var node in root["achievements"].Items)
            {
                parsed.Add(ArcaneAchievement.FromJson(node));
            }

            achievements = parsed.ToArray();
            return true;
        }

        public ArcaneAchievement[] List()
        {
            ArcaneAchievement[] achievements;
            ArcaneError error;
            if (!TryList(out achievements, out error))
            {
                throw new ArcaneException(error);
            }

            return achievements;
        }

        /// <summary>Background <see cref="List"/>; empty on failure.</summary>
        public Task<ArcaneAchievement[]> ListAsync()
        {
            return Task.Run(() =>
            {
                ArcaneAchievement[] achievements;
                ArcaneError ignored;
                return TryList(out achievements, out ignored) ? achievements : Array.Empty<ArcaneAchievement>();
            });
        }

        /// <summary>Memory only; Unknown until <see cref="List"/> has succeeded.</summary>
        public ArcaneUnlockState GetUnlockState(string key)
        {
            if (string.IsNullOrEmpty(key) || !ArcaneNative.IsAvailable)
            {
                return ArcaneUnlockState.Unknown;
            }

            switch (ArcaneNative.arcane_sdk_achievement_is_unlocked(ArcaneBuffer.ToUtf8(key)))
            {
                case 1: return ArcaneUnlockState.Unlocked;
                case 0: return ArcaneUnlockState.Locked;
                default: return ArcaneUnlockState.Unknown;
            }
        }

        /// <summary>False for an unknown key too.</summary>
        public bool IsUnlocked(string key)
        {
            return GetUnlockState(key) == ArcaneUnlockState.Unlocked;
        }
    }
}
