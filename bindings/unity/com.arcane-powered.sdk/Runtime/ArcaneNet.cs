// SPDX-License-Identifier: MIT OR Apache-2.0
using System;
using System.Collections.Generic;
using System.Threading.Tasks;
using ArcanePowered.Json;
using ArcanePowered.Native;

namespace ArcanePowered
{
    public enum ArcaneNetChannel
    {
        /// <summary>Ordered, retransmitted, up to 65535 bytes.</summary>
        Reliable = 0,

        /// <summary>Unordered, never retransmitted, up to 1200 bytes.</summary>
        Unreliable = 1,
    }

    /// <summary>How a link reaches the other player.</summary>
    public enum ArcaneNetRoute
    {
        Direct,

        Relayed,
    }

    public enum ArcaneNetEventType
    {
        PeerConnected,

        Quality,

        PeerDisconnected,

        /// <summary>No direct path, and one side refused the relay.</summary>
        RelayRefused,

        /// <summary>The network closed; open it again to reconnect.</summary>
        Closed,
    }

    public struct ArcaneNetMessage
    {
        public ushort Peer;

        public ArcaneNetChannel Channel;

        public byte[] Data;
    }

    public sealed class ArcaneNetEvent
    {
        private ArcaneNetEvent()
        {
        }

        public ArcaneNetEventType Type { get; private set; }

        /// <summary>0 on <see cref="ArcaneNetEventType.Closed"/>.</summary>
        public ushort Peer { get; private set; }

        /// <summary>Empty on <see cref="ArcaneNetEventType.Closed"/>.</summary>
        public string UserId { get; private set; }

        /// <summary>Set on PeerConnected and Quality.</summary>
        public ArcaneNetRoute Route { get; private set; }

        /// <summary>Set on PeerConnected.</summary>
        public bool IsHost { get; private set; }

        /// <summary>Null until measured.</summary>
        public float? RttMs { get; private set; }

        /// <summary>0 to 100, over the last 20 probes.</summary>
        public float LossPercent { get; private set; }

        /// <summary>Null until measured.</summary>
        public float? JitterMs { get; private set; }

        /// <summary>Set on PeerDisconnected and Closed.</summary>
        public string Reason { get; private set; }

        internal static ArcaneNetEvent FromJson(ArcaneJson node)
        {
            return new ArcaneNetEvent
            {
                Type = ParseType(node["type"].AsString(string.Empty)),
                Peer = (ushort)node["peer"].AsLong(),
                UserId = node["user_id"].AsString(string.Empty),
                Route = node["route"].AsString(string.Empty) == "relayed" ? ArcaneNetRoute.Relayed : ArcaneNetRoute.Direct,
                IsHost = node["is_host"].AsBool(),
                RttMs = node["rtt_ms"].AsNullableFloat(),
                LossPercent = node["loss_pct"].AsNullableFloat() ?? 0f,
                JitterMs = node["jitter_ms"].AsNullableFloat(),
                Reason = node["reason"].AsString(string.Empty),
            };
        }

        private static ArcaneNetEventType ParseType(string type)
        {
            switch (type)
            {
                case "peer_connected": return ArcaneNetEventType.PeerConnected;
                case "quality": return ArcaneNetEventType.Quality;
                case "peer_disconnected": return ArcaneNetEventType.PeerDisconnected;
                case "relay_refused": return ArcaneNetEventType.RelayRefused;
                default: return ArcaneNetEventType.Closed;
            }
        }
    }

    /// <summary>Star around the lobby host: members send to <see cref="Host"/>. Open and Close block (not from Update); Send, Receive and PollEvents do not. Events are raised on the main thread.</summary>
    public sealed class ArcaneNet
    {
        /// <summary>Peer number of the lobby host.</summary>
        public const ushort Host = 0xFFFE;

        /// <summary>Every peer; from a member, the host only.</summary>
        public const ushort All = 0xFFFF;

        public const int MaxReliableBytes = 65535;

        public const int MaxUnreliableBytes = 1200;

        [ThreadStatic]
        private static byte[] _sendError;

        [ThreadStatic]
        private static byte[] _receiveBuffer;

        private volatile bool _opened;

        internal ArcaneNet()
        {
        }

        /// <summary>Calling <see cref="PollEvents"/> too splits the events.</summary>
        public event Action<ArcaneNetEvent> PeerConnected;

        public event Action<ArcaneNetEvent> QualityChanged;

        public event Action<ArcaneNetEvent> PeerDisconnected;

        public event Action<ArcaneNetEvent> RelayRefused;

        public event Action<ArcaneNetEvent> Closed;

        public bool IsOpen
        {
            get { return ArcaneNative.IsAvailable && ArcaneNative.arcane_sdk_net_is_open() == 1; }
        }

        /// <summary>Opens on a lobby already created or joined. With <paramref name="allowRelay"/> false, unreachable pairs get <see cref="RelayRefused"/>.</summary>
        public bool TryOpen(string lobbyId, bool allowRelay, out ArcaneError error)
        {
            byte[] id = ArcaneBuffer.ToUtf8(lobbyId);
            bool opened = ArcaneCall.Run(
                (buffer, length) => ArcaneNative.arcane_sdk_net_open(id, allowRelay ? 1 : 0, buffer, length),
                out error);
            if (opened)
            {
                _opened = true;
            }

            return opened;
        }

        public void Open(string lobbyId, bool allowRelay = true)
        {
            ArcaneError error;
            if (!TryOpen(lobbyId, allowRelay, out error))
            {
                throw new ArcaneException(error);
            }
        }

        /// <summary>Background <see cref="Open"/>; false on failure.</summary>
        public Task<bool> OpenAsync(string lobbyId, bool allowRelay = true)
        {
            return Task.Run(() =>
            {
                ArcaneError ignored;
                return TryOpen(lobbyId, allowRelay, out ignored);
            });
        }

        /// <summary>Discards messages not yet received.</summary>
        public void Close()
        {
            _opened = false;
            if (ArcaneNative.IsAvailable)
            {
                ArcaneNative.arcane_sdk_net_close();
            }
        }

        /// <summary>Allocates nothing on success. <paramref name="peer"/>: a peer number, <see cref="Host"/> or <see cref="All"/>.</summary>
        public bool TrySend(ushort peer, ArcaneNetChannel channel, byte[] data, int length, out ArcaneError error)
        {
            if (!ArcaneNative.IsAvailable)
            {
                error = ArcaneError.PluginMissing();
                return false;
            }

            if (data == null || length < 0 || length > data.Length)
            {
                error = ArcaneError.Argument(
                    "The message buffer or its length is invalid.",
                    "Pass a non-null array and a length between 0 and its size.");
                return false;
            }

            if (_sendError == null)
            {
                _sendError = ArcaneBuffer.ErrorBuffer();
            }

            int rc = ArcaneNative.arcane_sdk_net_send(
                peer,
                (int)channel,
                data,
                (UIntPtr)length,
                _sendError,
                (UIntPtr)_sendError.Length);

            if (rc == ArcaneNative.Ok)
            {
                error = null;
                return true;
            }

            error = rc == ArcaneNative.ErrArgument
                ? (ArcaneNative.arcane_sdk_is_initialized() == 1
                    ? ArcaneError.Argument("The Arcane SDK rejected the channel.", "Use ArcaneNetChannel.")
                    : ArcaneError.NotInitialized())
                : ArcaneError.Capture(_sendError);
            return false;
        }

        public bool TrySend(ushort peer, ArcaneNetChannel channel, byte[] data, out ArcaneError error)
        {
            return TrySend(peer, channel, data, data == null ? 0 : data.Length, out error);
        }

        public void Send(ushort peer, ArcaneNetChannel channel, byte[] data)
        {
            ArcaneError error;
            if (!TrySend(peer, channel, data, out error))
            {
                throw new ArcaneException(error);
            }
        }

        /// <summary>Call until -1 (nothing waiting). A buffer under the message size throws <see cref="ArgumentException"/> and keeps the message; <see cref="MaxReliableBytes"/> always fits.</summary>
        public int Receive(byte[] buffer, out ushort peer, out ArcaneNetChannel channel)
        {
            peer = 0;
            channel = ArcaneNetChannel.Reliable;

            if (buffer == null)
            {
                throw new ArgumentNullException("buffer");
            }

            if (!ArcaneNative.IsAvailable)
            {
                return -1;
            }

            ushort from;
            int rawChannel;
            int written = ArcaneNative.arcane_sdk_net_receive(out from, out rawChannel, buffer, (UIntPtr)buffer.Length);

            if (written == ArcaneNative.ErrBufferTooSmall)
            {
                throw new ArgumentException(
                    "The next message is larger than the buffer. Use one of MaxReliableBytes.",
                    "buffer");
            }

            if (written < 0)
            {
                return -1;
            }

            peer = from;
            channel = rawChannel == (int)ArcaneNetChannel.Unreliable
                ? ArcaneNetChannel.Unreliable
                : ArcaneNetChannel.Reliable;
            return written;
        }

        /// <summary>Next message as a new array; false when none.</summary>
        public bool TryReceive(out ArcaneNetMessage message)
        {
            message = default(ArcaneNetMessage);

            if (_receiveBuffer == null)
            {
                _receiveBuffer = new byte[MaxReliableBytes];
            }

            ushort peer;
            ArcaneNetChannel channel;
            int length = Receive(_receiveBuffer, out peer, out channel);
            if (length < 0)
            {
                return false;
            }

            var data = new byte[length];
            Buffer.BlockCopy(_receiveBuffer, 0, data, 0, length);
            message = new ArcaneNetMessage { Peer = peer, Channel = channel, Data = data };
            return true;
        }

        /// <summary>Events since the last call, oldest first.</summary>
        public ArcaneNetEvent[] PollEvents()
        {
            ArcaneJson root;
            ArcaneError error;
            if (!ArcaneCall.ReadJson(
                    ArcaneNative.arcane_sdk_net_events_json,
                    ArcaneBuffer.ListBufferSize,
                    out root,
                    out error))
            {
                return Array.Empty<ArcaneNetEvent>();
            }

            var events = new List<ArcaneNetEvent>();
            foreach (var node in root["events"].Items)
            {
                events.Add(ArcaneNetEvent.FromJson(node));
            }

            return events.ToArray();
        }

        internal void PumpEvents()
        {
            if (!_opened)
            {
                return;
            }

            foreach (var netEvent in PollEvents())
            {
                switch (netEvent.Type)
                {
                    case ArcaneNetEventType.PeerConnected:
                        Raise(PeerConnected, netEvent);
                        break;
                    case ArcaneNetEventType.Quality:
                        Raise(QualityChanged, netEvent);
                        break;
                    case ArcaneNetEventType.PeerDisconnected:
                        Raise(PeerDisconnected, netEvent);
                        break;
                    case ArcaneNetEventType.RelayRefused:
                        Raise(RelayRefused, netEvent);
                        break;
                    case ArcaneNetEventType.Closed:
                        _opened = false;
                        Raise(Closed, netEvent);
                        break;
                }
            }
        }

        private static void Raise(Action<ArcaneNetEvent> handler, ArcaneNetEvent netEvent)
        {
            if (handler == null)
            {
                return;
            }

            try
            {
                handler(netEvent);
            }
            catch (Exception exception)
            {
                ArcaneLog.Exception(exception);
            }
        }
    }
}
