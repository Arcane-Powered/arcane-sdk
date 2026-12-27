// SPDX-License-Identifier: MIT OR Apache-2.0
using UnityEditor;

namespace ArcanePowered.Editor
{
    // The Editor keeps the native library loaded: without a shutdown the play session outlives play mode.
    [InitializeOnLoad]
    internal static class ArcaneEditorLifecycle
    {
        static ArcaneEditorLifecycle()
        {
            EditorApplication.playModeStateChanged -= OnPlayModeChanged;
            EditorApplication.playModeStateChanged += OnPlayModeChanged;

            AssemblyReloadEvents.beforeAssemblyReload -= OnBeforeAssemblyReload;
            AssemblyReloadEvents.beforeAssemblyReload += OnBeforeAssemblyReload;
        }

        private static void OnPlayModeChanged(PlayModeStateChange change)
        {
            if (change == PlayModeStateChange.ExitingPlayMode)
            {
                Arcane.Shutdown();
            }
        }

        private static void OnBeforeAssemblyReload()
        {
            Arcane.Shutdown();
        }
    }
}
