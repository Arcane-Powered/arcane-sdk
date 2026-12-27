// SPDX-License-Identifier: MIT OR Apache-2.0
using System;
using System.Text;

namespace ArcanePowered.Native
{
    internal static class ArcaneBuffer
    {
        internal delegate int Getter(byte[] buffer, UIntPtr length);

        internal const int ErrorBufferSize = 512;

        internal const int IdBufferSize = 64;

        internal const int SessionBufferSize = 256;

        internal const int ErrorJsonBufferSize = 1024;

        internal const int ListBufferSize = 8192;

        // Fits a full 64-player lobby: growing and retrying would run the action twice.
        internal const int LobbyBufferSize = 512 * 1024;

        internal const int MaxBufferSize = 4 * 1024 * 1024;

        private static readonly UTF8Encoding Utf8 = new UTF8Encoding(false, false);

        internal static byte[] ToUtf8(string value)
        {
            if (value == null)
            {
                return null;
            }
            if (value.IndexOf('\0') >= 0)
            {
                throw new ArgumentException("String argument must not contain embedded NUL characters.", nameof(value));
            }

            int count = Utf8.GetByteCount(value);
            var bytes = new byte[count + 1];
            Utf8.GetBytes(value, 0, value.Length, bytes, 0);
            bytes[count] = 0;
            return bytes;
        }

        // A short buffer consumes nothing (queued events stay), so retrying a getter is safe.
        internal static int Read(Getter getter, int initialSize, out string value, bool retryOnTooSmall = true)
        {
            value = null;
            int size = Math.Max(initialSize, 8);

            while (true)
            {
                var buffer = new byte[size];
                int written = getter(buffer, (UIntPtr)buffer.Length);

                if (written >= 0)
                {
                    value = Utf8.GetString(buffer, 0, Math.Min(written, buffer.Length));
                    return written;
                }

                if (!retryOnTooSmall || written != ArcaneNative.ErrBufferTooSmall || size >= MaxBufferSize)
                {
                    return written;
                }

                size = Math.Min(size * 2, MaxBufferSize);
            }
        }

        internal static byte[] ErrorBuffer()
        {
            return new byte[ErrorBufferSize];
        }

        internal static string DecodeCString(byte[] buffer)
        {
            if (buffer == null)
            {
                return string.Empty;
            }

            int end = Array.IndexOf(buffer, (byte)0);
            if (end < 0)
            {
                end = buffer.Length;
            }

            return Utf8.GetString(buffer, 0, end);
        }
    }
}
