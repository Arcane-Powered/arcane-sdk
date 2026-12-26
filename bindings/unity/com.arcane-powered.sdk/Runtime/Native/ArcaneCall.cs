// SPDX-License-Identifier: MIT OR Apache-2.0
using System;
using ArcanePowered.Json;

namespace ArcanePowered.Native
{
    internal static class ArcaneCall
    {
        internal delegate int Action(byte[] errorBuffer, UIntPtr errorLength);

        internal static bool Run(Action action, out ArcaneError error)
        {
            if (!ArcaneNative.IsAvailable)
            {
                error = ArcaneError.PluginMissing();
                return false;
            }

            var buffer = ArcaneBuffer.ErrorBuffer();
            int rc = action(buffer, (UIntPtr)buffer.Length);

            if (rc == ArcaneNative.Ok)
            {
                error = null;
                return true;
            }

            if (rc == ArcaneNative.ErrArgument)
            {
                error = ArcaneNative.arcane_sdk_is_initialized() == 1
                    ? ArcaneError.Argument(
                        "The Arcane SDK rejected an argument.",
                        "Check the ids and keys you passed — they must be non-empty UTF-8.")
                    : ArcaneError.NotInitialized();
                return false;
            }

            error = ArcaneError.Capture(buffer);
            return false;
        }

        internal static string ReadValue(ArcaneBuffer.Getter getter, int initialSize)
        {
            if (!ArcaneNative.IsAvailable)
            {
                return null;
            }

            string value;
            return ArcaneBuffer.Read(getter, initialSize, out value) < 0 ? null : value;
        }

        internal static bool ReadJson(
            ArcaneBuffer.Getter getter,
            int initialSize,
            out ArcaneJson root,
            out ArcaneError error,
            bool retryOnTooSmall = true)
        {
            root = null;

            if (!ArcaneNative.IsAvailable)
            {
                error = ArcaneError.PluginMissing();
                return false;
            }

            string json;
            int written = ArcaneBuffer.Read(getter, initialSize, out json, retryOnTooSmall);

            if (written < 0)
            {
                error = Describe(written);
                return false;
            }

            if (!ArcaneJson.TryParse(json, out root) || root.Kind != ArcaneJsonKind.Object)
            {
                error = ArcaneError.InvalidResponse("The Arcane SDK answered with a document this package cannot read.");
                return false;
            }

            error = null;
            return true;
        }

        private static ArcaneError Describe(int code)
        {
            switch (code)
            {
                case ArcaneNative.ErrNotInitialized:
                    return ArcaneError.NotInitialized();

                case ArcaneNative.ErrBadBuffer:
                    return ArcaneError.FromLastError() ?? ArcaneError.Argument(
                        "The Arcane SDK rejected an argument.",
                        "Check the ids, join code and payload you passed.");

                case ArcaneNative.ErrBufferTooSmall:
                    return ArcaneError.InvalidResponse(
                        "The Arcane SDK answer did not fit in " + (ArcaneBuffer.MaxBufferSize / 1024) + " KiB.");

                default:
                    return ArcaneError.Capture(null);
            }
        }
    }
}
