// SPDX-License-Identifier: MIT OR Apache-2.0
using System;
using System.Collections.Generic;
using System.Threading.Tasks;
using ArcanePowered.Json;
using ArcanePowered.Native;

namespace ArcanePowered
{
    /// <summary>Metadata for a single cloud-synced save slot.</summary>
    public sealed class ArcaneSaveSlot
    {
        private ArcaneSaveSlot()
        {
        }

        /// <summary>Strict kebab-case slot identifier (e.g. <c>slot-1</c>, <c>autosave</c>).</summary>
        public string Slot { get; private set; }

        /// <summary>Stored payload size in bytes.</summary>
        public long SizeBytes { get; private set; }

        /// <summary>ISO-8601 UTC timestamp of the last update, if available.</summary>
        public string UpdatedAt { get; private set; }

        internal static ArcaneSaveSlot FromJson(ArcaneJson node)
        {
            return new ArcaneSaveSlot
            {
                Slot = node["slot"].AsString(string.Empty),
                SizeBytes = node["size_bytes"].AsNullableLong() ?? 0,
                UpdatedAt = node["updated_at"].AsString(),
            };
        }
    }

    /// <summary>High-level cloud sync status for this game's saves.</summary>
    public enum ArcaneSaveSyncState
    {
        Synced = 0,
        Syncing,
        Conflict,
        Offline,
        Quota,
    }

    /// <summary>Result of <see cref="ArcaneSaves.Status"/>.</summary>
    public sealed class ArcaneSaveStatus
    {
        private ArcaneSaveStatus()
        {
        }

        public ArcaneSaveSyncState State { get; private set; }
        public bool CloudEnabled { get; private set; }
        public string Message { get; private set; }

        internal static ArcaneSaveStatus FromJson(ArcaneJson node)
        {
            string raw = node["status"].AsString("synced");
            ArcaneSaveSyncState state;
            switch (raw)
            {
                case "syncing": state = ArcaneSaveSyncState.Syncing; break;
                case "conflict": state = ArcaneSaveSyncState.Conflict; break;
                case "offline": state = ArcaneSaveSyncState.Offline; break;
                case "quota": state = ArcaneSaveSyncState.Quota; break;
                default: state = ArcaneSaveSyncState.Synced; break;
            }
            return new ArcaneSaveStatus
            {
                State = state,
                CloudEnabled = node["cloud_enabled"].AsBool(),
                Message = node["message"].AsString(),
            };
        }
    }

    /// <summary>
    /// Cloud-synced save slots for this title. Reached through
    /// <see cref="Arcane.Saves"/>.
    /// </summary>
    /// <remarks>
    /// Limits: strict kebab-case slot names (64 chars max), up to 32 MiB per slot,
    /// and 8 slots per game. All calls make synchronous loopback requests to the
    /// Arcane desktop app — use the <c>Async</c> variants or call them off the
    /// render thread.
    /// </remarks>
    public sealed class ArcaneSaves
    {
        public const int MaxSlotLength = 64;
        public const int MaxSlotBytes = 32 * 1024 * 1024;
        public const int MaxSlots = 8;

        internal ArcaneSaves()
        {
        }

        public bool TryList(out List<ArcaneSaveSlot> slots, out ArcaneError error)
        {
            slots = null;
            ArcaneJson root;
            if (!ArcaneCall.ReadJson(
                    ArcaneNative.arcane_sdk_saves_list_json,
                    ArcaneBuffer.ListBufferSize,
                    out root,
                    out error))
            {
                return false;
            }

            var list = new List<ArcaneSaveSlot>();
            foreach (var node in root["slots"].Items)
            {
                list.Add(ArcaneSaveSlot.FromJson(node));
            }
            slots = list;
            return true;
        }

        public List<ArcaneSaveSlot> List()
        {
            List<ArcaneSaveSlot> slots;
            ArcaneError error;
            if (!TryList(out slots, out error))
            {
                throw new ArcaneException(error);
            }
            return slots;
        }

        public Task<List<ArcaneSaveSlot>> ListAsync()
        {
            return Task.Run(() => List());
        }

        /// <summary>
        /// Read raw bytes from a save slot. Sets <paramref name="data"/> to
        /// <see langword="null"/> and returns <see langword="true"/> when the slot
        /// does not exist yet.
        /// </summary>
        public bool TryRead(string slot, out byte[] data, out ArcaneError error)
        {
            data = null;
            error = null;
            if (!ArcaneNative.IsAvailable)
            {
                error = ArcaneError.PluginMissing();
                return false;
            }
            if (string.IsNullOrEmpty(slot))
            {
                error = ArcaneError.Argument("A save slot name is required.", "Use kebab-case, e.g. `slot-1`.");
                return false;
            }

            byte[] slotUtf8 = ArcaneBuffer.ToUtf8(slot);
            byte[] buffer = new byte[64 * 1024];
            UIntPtr required;
            int rc = ArcaneNative.arcane_sdk_saves_read(slotUtf8, buffer, (UIntPtr)buffer.Length, out required);

            if (rc == ArcaneNative.ErrBufferTooSmall)
            {
                ulong requiredBytes = required.ToUInt64();
                if (requiredBytes == 0 || requiredBytes > (ulong)MaxSlotBytes)
                {
                    error = ArcaneError.InvalidResponse(
                        "The save slot payload size (" + requiredBytes + " bytes) exceeds the " + MaxSlotBytes + "-byte limit.");
                    return false;
                }
                int needed = checked((int)requiredBytes);
                buffer = new byte[needed];
                rc = ArcaneNative.arcane_sdk_saves_read(slotUtf8, buffer, (UIntPtr)buffer.Length, out required);
            }

            if (rc >= 0)
            {
                if (rc == buffer.Length)
                {
                    data = buffer;
                }
                else
                {
                    data = new byte[rc];
                    Buffer.BlockCopy(buffer, 0, data, 0, rc);
                }
                return true;
            }

            if (rc == ArcaneNative.ErrNotFound)
            {
                data = null;
                return true;
            }

            if (rc == ArcaneNative.ErrUnavailable)
            {
                error = ArcaneError.FromLastError() ?? ArcaneError.InvalidResponse(
                    "Reading the save slot failed and the Arcane SDK reported no error.");
                return false;
            }

            if (rc == ArcaneNative.ErrNotInitialized)
            {
                error = ArcaneError.NotInitialized();
            }
            else if (rc == ArcaneNative.ErrBufferTooSmall)
            {
                error = ArcaneError.InvalidResponse("The save slot payload changed size while reading.");
            }
            else
            {
                error = ArcaneError.FromLastError() ?? ArcaneError.Argument(
                    "The Arcane SDK rejected the save slot.",
                    "Use kebab-case, e.g. `slot-1`.");
            }
            return false;
        }

        public byte[] Read(string slot)
        {
            byte[] data;
            ArcaneError error;
            if (!TryRead(slot, out data, out error))
            {
                throw new ArcaneException(error);
            }
            return data;
        }

        public Task<byte[]> ReadAsync(string slot)
        {
            return Task.Run(() => Read(slot));
        }

        public bool TryWrite(string slot, byte[] data, out ArcaneError error)
        {
            if (string.IsNullOrEmpty(slot))
            {
                error = ArcaneError.Argument("A save slot name is required.", "Use kebab-case, e.g. `slot-1`.");
                return false;
            }
            byte[] payload = data ?? Array.Empty<byte>();
            byte[] slotUtf8 = ArcaneBuffer.ToUtf8(slot);
            return ArcaneCall.Run(
                (errBuf, errLen) => ArcaneNative.arcane_sdk_saves_write(
                    slotUtf8,
                    payload,
                    (UIntPtr)payload.Length,
                    errBuf,
                    errLen),
                out error);
        }

        public void Write(string slot, byte[] data)
        {
            ArcaneError error;
            if (!TryWrite(slot, data, out error))
            {
                throw new ArcaneException(error);
            }
        }

        public Task WriteAsync(string slot, byte[] data)
        {
            return Task.Run(() => Write(slot, data));
        }

        public bool TryDelete(string slot, out ArcaneError error)
        {
            if (string.IsNullOrEmpty(slot))
            {
                error = ArcaneError.Argument("A save slot name is required.", "Use kebab-case, e.g. `slot-1`.");
                return false;
            }
            byte[] slotUtf8 = ArcaneBuffer.ToUtf8(slot);
            return ArcaneCall.Run(
                (errBuf, errLen) => ArcaneNative.arcane_sdk_saves_delete(slotUtf8, errBuf, errLen),
                out error);
        }

        public void Delete(string slot)
        {
            ArcaneError error;
            if (!TryDelete(slot, out error))
            {
                throw new ArcaneException(error);
            }
        }

        public Task DeleteAsync(string slot)
        {
            return Task.Run(() => Delete(slot));
        }

        public bool TryStatus(out ArcaneSaveStatus status, out ArcaneError error)
        {
            status = null;
            ArcaneJson root;
            if (!ArcaneCall.ReadJson(
                    ArcaneNative.arcane_sdk_saves_status_json,
                    ArcaneBuffer.ErrorBufferSize,
                    out root,
                    out error))
            {
                return false;
            }
            status = ArcaneSaveStatus.FromJson(root);
            return true;
        }

        public ArcaneSaveStatus Status()
        {
            ArcaneSaveStatus status;
            ArcaneError error;
            if (!TryStatus(out status, out error))
            {
                throw new ArcaneException(error);
            }
            return status;
        }

        public Task<ArcaneSaveStatus> StatusAsync()
        {
            return Task.Run(() => Status());
        }

        public bool TryFlush(out ArcaneError error)
        {
            return ArcaneCall.Run(ArcaneNative.arcane_sdk_saves_flush, out error);
        }

        public void Flush()
        {
            ArcaneError error;
            if (!TryFlush(out error))
            {
                throw new ArcaneException(error);
            }
        }

        public Task FlushAsync()
        {
            return Task.Run(() => Flush());
        }
    }
}
