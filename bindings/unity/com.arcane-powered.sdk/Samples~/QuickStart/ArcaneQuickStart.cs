// SPDX-License-Identifier: MIT OR Apache-2.0
using ArcanePowered;
using UnityEngine;

/// <summary>The runtime already ran the ownership check; read <see cref="ArcaneRuntime.InitializationError"/>.</summary>
public sealed class ArcaneQuickStart : MonoBehaviour
{
    private const string Placeholder = "your-game-id";
    private static readonly string GameId = Placeholder;

    [SerializeField]
    [Tooltip("An achievement key from the Arcane portal, unlocked with the button below.")]
    private string achievementKey = "first-blood";

    private string _status = "…";
    private ArcaneAchievement[] _achievements;
    private bool _disconnected;

    [RuntimeInitializeOnLoadMethod(RuntimeInitializeLoadType.SubsystemRegistration)]
    private static void DeclareArcaneGame()
    {
        if (GameId != Placeholder)
        {
            Arcane.DeclareGame(GameId);
        }
    }

    private void Start()
    {
        ArcaneError error = ArcaneRuntime.InitializationError;

        if (Arcane.IsInitialized)
        {
            ArcaneError disconnected = Arcane.DisconnectedReason;
            if (disconnected != null)
            {
                _disconnected = true;
                _status = "Running without Arcane: " + disconnected.Message;
                return;
            }

            _status = "Signed in as " + Arcane.UserId + " — " + Arcane.Ownership;
            LoadAchievements();
            return;
        }

        if (error == null)
        {
            _status = "Not initialised yet — call Arcane.Init(gameId) when your boot flow is ready.";
            return;
        }

        switch (error.Code)
        {
            case ArcaneErrorCode.NotOwned:
                _status = "This account does not own the game. Send the player to the store.";
                break;
            case ArcaneErrorCode.ArcaneUnavailable:
                _status = "Start the Arcane Powered desktop app, then retry.";
                break;
            case ArcaneErrorCode.NotAuthenticated:
                _status = "Sign in to the Arcane Powered desktop app, then retry.";
                break;
            default:
                _status = error.Message;
                break;
        }

        // Retryable: the player can fix it without restarting.
        if (error.Retryable)
        {
            _status += "\n(retryable)";
        }

        Debug.LogWarning("[Arcane] " + error);
    }

    private void OnGUI()
    {
        GUILayout.BeginArea(new Rect(16f, 16f, 460f, 320f));
        GUILayout.Label(_status);

        if (Arcane.IsInitialized && !_disconnected)
        {
            ArcaneSessionInfo session = Arcane.Session;
            GUILayout.Label(
                "Session: " + session.Tracking + " · " + session.PlayedSeconds + "s · " +
                (session.LastFpsAverage.HasValue ? session.LastFpsAverage.Value.ToString("F1") + " fps" : "no sample yet"));

            if (GUILayout.Button("Unlock " + achievementKey))
            {
                UnlockAchievement();
            }

            if (_achievements != null)
            {
                foreach (ArcaneAchievement achievement in _achievements)
                {
                    GUILayout.Label((achievement.IsUnlocked ? "✓ " : "· ") + achievement.Title);
                }
            }
        }
        else if (ArcaneRuntime.InitializationError != null && ArcaneRuntime.InitializationError.Retryable)
        {
            if (GUILayout.Button("Retry"))
            {
                Retry();
            }
        }

        GUILayout.EndArea();
    }

    // Idempotent: call it every time the condition holds.
    private async void UnlockAchievement()
    {
        // Off the main thread so it cannot cost a frame.
        bool unlocked = await Arcane.Achievements.UnlockAsync(achievementKey);

        // Back on the main thread to touch the scene.
        Arcane.RunOnMainThread(() =>
        {
            _status = unlocked ? "Unlocked " + achievementKey : "Could not unlock: " + Arcane.LastError;
            LoadAchievements();
        });
    }

    private async void LoadAchievements()
    {
        ArcaneAchievement[] achievements = await Arcane.Achievements.ListAsync();
        Arcane.RunOnMainThread(() => _achievements = achievements);
    }

    private void Retry()
    {
        ArcaneError error;
        _status = Arcane.TryInit(GameId, out error)
            ? "Signed in as " + Arcane.UserId
            : error.Message;
    }
}
