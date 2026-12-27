// SPDX-License-Identifier: MIT OR Apache-2.0
#if UNITY_5_3_OR_NEWER
using UnityEngine;

namespace ArcanePowered
{
    /// <summary>Created automatically, survives scene loads; do not add it to a scene. Configured by <see cref="ArcaneSettings"/>.</summary>
    [DisallowMultipleComponent]
    [AddComponentMenu("")]
    public sealed class ArcaneRuntime : MonoBehaviour
    {
        private static ArcaneRuntime _instance;

        private float _sinceLastPoll;
        private string _reportedResolution;
        private string _reportedPreset;

        public static bool IsRunning
        {
            get { return _instance != null; }
        }

        /// <summary>False when no game was declared.</summary>
        public static bool AutoInitializeRan { get; private set; }

        /// <summary>Why auto-init failed, or null. Read it from your first scene.</summary>
        public static ArcaneError InitializationError { get; private set; }

        /// <summary>Returns the runtime, creating it if missing.</summary>
        public static ArcaneRuntime Ensure()
        {
            if (_instance != null)
            {
                return _instance;
            }

            var host = new GameObject("[Arcane Powered]");
            host.hideFlags = HideFlags.DontSave;
            DontDestroyOnLoad(host);
            return host.AddComponent<ArcaneRuntime>();
        }

        [RuntimeInitializeOnLoadMethod(RuntimeInitializeLoadType.BeforeSceneLoad)]
        private static void Bootstrap()
        {
            // Statics survive between Editor runs when domain reload is off.
            AutoInitializeRan = false;
            InitializationError = null;

            string gameId = Arcane.TakeDeclaredGame();
            ArcaneSettings settings = ArcaneSettings.Instance;

            if (settings.AutoInitialize || !string.IsNullOrEmpty(gameId))
            {
                settings.ApplyEditorEnvironment();
                AutoInitialize(gameId);
            }

            Ensure();
        }

        private static void AutoInitialize(string gameId)
        {
            if (string.IsNullOrEmpty(gameId))
            {
                InitializationError = ArcaneError.Argument(
                    "No game declared, so the SDK was not initialised.",
                    "Add these two lines to a class of your game:\n" +
                    "[RuntimeInitializeOnLoadMethod(RuntimeInitializeLoadType.SubsystemRegistration)]\n" +
                    "static void DeclareArcaneGame() => ArcanePowered.Arcane.DeclareGame(\"your-game-id\");");
                ArcaneLog.Error(InitializationError.ToString());
                return;
            }

            ArcaneError error;
            if (Arcane.TryInit(gameId, out error))
            {
                ArcaneError disconnected = Arcane.DisconnectedReason;
                ArcaneLog.Info(disconnected == null
                    ? "Initialised for game " + Arcane.GameId + " as " + Arcane.UserId + "."
                    : "Running without Arcane: " + disconnected);
            }
            else
            {
                InitializationError = error;
                ArcaneLog.Warning("Not initialised — " + error + ". Read ArcaneRuntime.InitializationError.");
            }

            AutoInitializeRan = true;
        }

        private void Awake()
        {
            if (_instance != null && _instance != this)
            {
                Destroy(gameObject);
                return;
            }

            _instance = this;
            Arcane.MainThreadPumpActive = true;
        }

        private void Update()
        {
            ArcaneSettings settings = ArcaneSettings.Instance;

            if (settings.CountFrames)
            {
                Arcane.Frame();
            }

            Arcane.DrainMainThreadWork();
            Arcane.Net.PumpEvents();

            _sinceLastPoll += Time.unscaledDeltaTime;
            if (_sinceLastPoll < settings.LobbyPollInterval)
            {
                return;
            }

            _sinceLastPoll = 0f;

            if (settings.PumpLobbyEvents)
            {
                Arcane.Lobbies.PumpEvents();
            }

            Arcane.Friends.PumpEvents();

            if (settings.ReportGraphicsSettings)
            {
                ReportGraphicsIfChanged();
            }
        }

        private void OnApplicationQuit()
        {
            if (ArcaneSettings.Instance.ShutdownOnQuit)
            {
                Arcane.Shutdown();
            }
        }

        private void OnDestroy()
        {
            if (_instance != this)
            {
                return;
            }

            _instance = null;
            Arcane.MainThreadPumpActive = false;
        }

        private void ReportGraphicsIfChanged()
        {
            if (!Arcane.IsInitialized)
            {
                return;
            }

            string resolution = Screen.width + "x" + Screen.height;
            string preset = CurrentQualityPreset();

            if (resolution == _reportedResolution && preset == _reportedPreset)
            {
                return;
            }

            ArcaneError error;
            if (Arcane.TrySetGraphics(resolution, preset, out error))
            {
                _reportedResolution = resolution;
                _reportedPreset = preset;
            }
        }

        private static string CurrentQualityPreset()
        {
            string[] names = QualitySettings.names;
            int level = QualitySettings.GetQualityLevel();
            return level >= 0 && level < names.Length ? names[level] : string.Empty;
        }
    }
}
#endif
