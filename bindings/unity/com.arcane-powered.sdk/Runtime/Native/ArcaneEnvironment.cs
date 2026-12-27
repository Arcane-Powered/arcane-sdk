// SPDX-License-Identifier: MIT OR Apache-2.0
using System;
using System.Runtime.InteropServices;

namespace ArcanePowered.Native
{
    // Environment.SetEnvironmentVariable may not reach native code (Rust std::env), so set both.
    internal static class ArcaneEnvironment
    {
        [DllImport("kernel32", CharSet = CharSet.Unicode, EntryPoint = "SetEnvironmentVariableW", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool SetEnvironmentVariableWindows(string name, string value);

        [DllImport("libc", EntryPoint = "setenv", SetLastError = true)]
        private static extern int SetEnvironmentVariableLibc(
            [MarshalAs(UnmanagedType.LPStr)] string name,
            [MarshalAs(UnmanagedType.LPStr)] string value,
            int overwrite);

        [DllImport("libSystem.dylib", EntryPoint = "setenv", SetLastError = true)]
        private static extern int SetEnvironmentVariableLibSystem(
            [MarshalAs(UnmanagedType.LPStr)] string name,
            [MarshalAs(UnmanagedType.LPStr)] string value,
            int overwrite);

        private static readonly object EnvLock = new object();

        internal static bool SetProcessVariable(string name, string value)
        {
            if (string.IsNullOrEmpty(name))
            {
                return false;
            }

            string text = value ?? string.Empty;
            lock (EnvLock)
            {
                if (string.Equals(Environment.GetEnvironmentVariable(name), text, StringComparison.Ordinal))
                {
                    return true;
                }

                Environment.SetEnvironmentVariable(name, text);

                try
                {
                    if (RuntimeInformation.IsOSPlatform(OSPlatform.Windows))
                    {
                        return SetEnvironmentVariableWindows(name, text);
                    }

                    return SetEnvironmentVariableLibc(name, text, 1) == 0;
                }
                catch (DllNotFoundException)
                {
                    return SetWithLibSystem(name, text);
                }
                catch (EntryPointNotFoundException)
                {
                    return SetWithLibSystem(name, text);
                }
            }
        }

        private static bool SetWithLibSystem(string name, string value)
        {
            try
            {
                return SetEnvironmentVariableLibSystem(name, value, 1) == 0;
            }
            catch (DllNotFoundException)
            {
                return false;
            }
            catch (EntryPointNotFoundException)
            {
                return false;
            }
        }
    }
}
