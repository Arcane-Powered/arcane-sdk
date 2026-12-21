// SPDX-License-Identifier: MIT OR Apache-2.0
using System;
using System.IO;
using System.IO.Compression;
using System.Security.Cryptography;
using System.Threading;
using UnityEditor;
using UnityEngine;
using UnityEngine.Networking;

namespace ArcanePowered.Editor
{
    /// <summary>
    /// <b>Tools ▸ Arcane Powered ▸ Install native plugins</b>: downloads the
    /// Windows, macOS and Linux libraries built for this package version from
    /// its GitHub release, so no Rust toolchain is needed.
    /// </summary>
    internal static class ArcanePluginInstaller
    {
        private const string ArchiveName = "arcane-sdk-unity-plugins.zip";
        private const string ReleaseUrl =
            "https://github.com/Arcane-Powered/arcane-sdk/releases/download/v{0}/" + ArchiveName;
        private const string ChecksumsUrl =
            "https://github.com/Arcane-Powered/arcane-sdk/releases/download/v{0}/SHA256SUMS.txt";

        private const string PluginsFolder = "Assets/Plugins/Arcane";
        private const int DownloadTimeoutSeconds = 120;
        private const int MaxEntries = 64;
        private const long MaxTotalBytes = 128L * 1024 * 1024;

        [MenuItem("Tools/Arcane Powered/Install native plugins", priority = 10)]
        internal static void Install()
        {
            string version = PackageVersion();
            if (string.IsNullOrEmpty(version))
            {
                Debug.LogError("[Arcane] Could not read the package version; install the plugins with build-plugins.sh.");
                return;
            }

            string checksumsUrl = string.Format(ChecksumsUrl, version);
            byte[] checksumsBytes = Download(checksumsUrl, "Downloading plugin checksums " + version + "…");
            if (checksumsBytes == null)
            {
                return;
            }

            string expectedHash = ParseChecksum(System.Text.Encoding.UTF8.GetString(checksumsBytes), ArchiveName);
            if (string.IsNullOrEmpty(expectedHash))
            {
                Debug.LogError("[Arcane] SHA256SUMS.txt did not contain a valid digest for " + ArchiveName + ".");
                return;
            }

            string url = string.Format(ReleaseUrl, version);
            byte[] archive = Download(url, "Downloading the native plugins " + version + "…");
            if (archive == null)
            {
                return;
            }

            if (!VerifySha256(archive, expectedHash))
            {
                Debug.LogError("[Arcane] SHA-256 checksum mismatch for " + ArchiveName + "; aborting install.");
                return;
            }

            string projectRoot = Path.GetDirectoryName(Application.dataPath);
            int written = Extract(archive, projectRoot);

            AssetDatabase.Refresh();
            Debug.Log("[Arcane] Installed " + written + " native plugin(s) " + version + " into " + PluginsFolder +
                      ". Restart the Editor if a previous plugin was already loaded.");
        }

        private static byte[] Download(string url, string statusText)
        {
            using (UnityWebRequest request = UnityWebRequest.Get(url))
            {
                request.timeout = DownloadTimeoutSeconds;
                UnityWebRequestAsyncOperation operation = request.SendWebRequest();
                try
                {
                    while (!operation.isDone)
                    {
                        if (EditorUtility.DisplayCancelableProgressBar(
                                "Arcane Powered", statusText,
                                request.downloadProgress))
                        {
                            request.Abort();
                            return null;
                        }

                        Thread.Sleep(50);
                    }
                }
                finally
                {
                    EditorUtility.ClearProgressBar();
                }

                if (request.result != UnityWebRequest.Result.Success)
                {
                    Debug.LogError("[Arcane] Download failed from " + url + ": " + request.error);
                    return null;
                }

                return request.downloadHandler.data;
            }
        }

        internal static string ParseChecksum(string manifest, string fileName)
        {
            if (string.IsNullOrEmpty(manifest))
            {
                return null;
            }

            foreach (string rawLine in manifest.Split(new[] { '\r', '\n' }, StringSplitOptions.RemoveEmptyEntries))
            {
                string line = rawLine.Trim();
                int sep = line.IndexOf(' ');
                if (sep < 0)
                {
                    sep = line.IndexOf('\t');
                }
                if (sep != 64)
                {
                    continue;
                }

                string hex = line.Substring(0, 64);
                string name = line.Substring(sep).Trim().TrimStart('*');
                if (string.Equals(name, fileName, StringComparison.Ordinal))
                {
                    return hex.ToLowerInvariant();
                }
            }

            return null;
        }

        internal static bool VerifySha256(byte[] data, string expectedHex)
        {
            if (data == null || expectedHex == null || expectedHex.Length != 64)
            {
                return false;
            }

            byte[] actualBytes;
            using (SHA256 sha = SHA256.Create())
            {
                actualBytes = sha.ComputeHash(data);
            }

            var actualHex = BitConverter.ToString(actualBytes).Replace("-", string.Empty).ToLowerInvariant();
            string expected = expectedHex.ToLowerInvariant();
            int diff = 0;
            for (int i = 0; i < 64; i++)
            {
                diff |= actualHex[i] ^ expected[i];
            }
            return diff == 0;
        }

        internal static int Extract(byte[] archive, string projectRoot)
        {
            string allowedRoot = Path.GetFullPath(Path.Combine(projectRoot, PluginsFolder)) + Path.DirectorySeparatorChar;
            int written = 0;
            int seenEntries = 0;
            long totalBytes = 0;
            var copyBuffer = new byte[81920];

            using (var stream = new MemoryStream(archive))
            using (var zip = new ZipArchive(stream, ZipArchiveMode.Read))
            {
                foreach (ZipArchiveEntry entry in zip.Entries)
                {
                    seenEntries++;
                    if (seenEntries > MaxEntries)
                    {
                        throw new InvalidDataException("Plugin archive contains more than " + MaxEntries + " entries.");
                    }

                    if (string.IsNullOrEmpty(entry.Name))
                    {
                        continue;
                    }

                    string destination = Path.GetFullPath(Path.Combine(projectRoot, entry.FullName));
                    if (!destination.StartsWith(allowedRoot, StringComparison.Ordinal) ||
                        !ArcanePluginImporter.IsArcanePlugin(entry.FullName))
                    {
                        continue;
                    }

                    Directory.CreateDirectory(Path.GetDirectoryName(destination));
                    using (Stream source = entry.Open())
                    using (FileStream target = File.Create(destination))
                    {
                        int read;
                        while ((read = source.Read(copyBuffer, 0, copyBuffer.Length)) > 0)
                        {
                            totalBytes += read;
                            if (totalBytes > MaxTotalBytes)
                            {
                                throw new InvalidDataException("Plugin archive exceeds maximum extracted size of " + MaxTotalBytes + " bytes.");
                            }
                            target.Write(copyBuffer, 0, read);
                        }
                    }

                    written++;
                }
            }

            return written;
        }

        private static string PackageVersion()
        {
            var info = UnityEditor.PackageManager.PackageInfo.FindForAssetPath("Packages/com.arcane-powered.sdk");
            return info == null ? null : info.version;
        }
    }
}
