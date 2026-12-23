// SPDX-License-Identifier: MIT OR Apache-2.0
using System.Collections.Generic;
using System.Text;
using ArcanePowered;
using UnityEngine;

/// <summary>Hosting and joining lobbies; connecting the players is your netcode's job.</summary>
public sealed class ArcaneLobbySample : MonoBehaviour
{
    private const int MaxPlayers = 4;

    private readonly List<string> _log = new List<string>();

    private ArcaneLobby _lobby;
    private bool _followingFriends;
    private string _joinCodeInput = string.Empty;

    private void OnEnable()
    {
        // Raised on the main thread. To pump yourself: Pump Lobby Events off, then PollEvents().
        Arcane.Lobbies.InviteReceived += OnInvite;
        Arcane.Lobbies.MemberJoined += OnMemberJoined;
        Arcane.Lobbies.MemberLeft += OnMemberLeft;
        Arcane.Lobbies.LobbyClosed += OnLobbyClosed;
        Arcane.Lobbies.HostChanged += OnHostChanged;
        Arcane.Lobbies.ResyncRequested += OnResync;

        Arcane.Friends.PresenceChanged += OnPresenceChanged;
        Arcane.Friends.ResyncRequested += OnFriendsResync;
    }

    private void Update()
    {
        // Subscribe does nothing before the SDK is initialised.
        if (_followingFriends != Arcane.IsInitialized)
        {
            _followingFriends = Arcane.IsInitialized;
            if (_followingFriends)
            {
                Arcane.Friends.Subscribe();
            }
        }
    }

    private void OnDisable()
    {
        Arcane.Lobbies.InviteReceived -= OnInvite;
        Arcane.Lobbies.MemberJoined -= OnMemberJoined;
        Arcane.Lobbies.MemberLeft -= OnMemberLeft;
        Arcane.Lobbies.LobbyClosed -= OnLobbyClosed;
        Arcane.Lobbies.HostChanged -= OnHostChanged;
        Arcane.Lobbies.ResyncRequested -= OnResync;
        Arcane.Friends.PresenceChanged -= OnPresenceChanged;
        Arcane.Friends.ResyncRequested -= OnFriendsResync;
    }

    private void Start()
    {
        // Set when the player clicked "Join" on a friend in the launcher.
        string launchCode = Arcane.Lobbies.LaunchJoinCode;
        if (!string.IsNullOrEmpty(launchCode))
        {
            Log("Launched with join code " + launchCode);
            JoinByCode(launchCode);
        }
    }

    private void OnGUI()
    {
        GUILayout.BeginArea(new Rect(16f, 16f, 520f, 460f));

        if (!Arcane.IsInitialized)
        {
            GUILayout.Label("The SDK is not initialised — see the Quick start sample.");
            GUILayout.EndArea();
            return;
        }

        ArcaneError disconnected = Arcane.DisconnectedReason;
        if (disconnected != null)
        {
            GUILayout.Label("Online features are off: " + disconnected.Message);
            GUILayout.EndArea();
            return;
        }

        if (_lobby == null)
        {
            DrawLobbyMenu();
        }
        else
        {
            DrawLobby();
        }

        GUILayout.Space(12f);
        foreach (string line in _log)
        {
            GUILayout.Label(line);
        }

        GUILayout.EndArea();
    }

    private void DrawLobbyMenu()
    {
        if (GUILayout.Button("Host a lobby"))
        {
            Host();
        }

        GUILayout.BeginHorizontal();
        _joinCodeInput = GUILayout.TextField(_joinCodeInput, 6, GUILayout.Width(96f));
        if (GUILayout.Button("Join by code"))
        {
            JoinByCode(_joinCodeInput);
        }

        GUILayout.EndHorizontal();
    }

    private void DrawLobby()
    {
        GUILayout.Label("Lobby " + _lobby.LobbyId + "  ·  " + _lobby.Members.Length + "/" + _lobby.MaxPlayers);

        // May be null.
        if (!string.IsNullOrEmpty(_lobby.JoinCode))
        {
            GUILayout.Label("Join code: " + _lobby.JoinCode);
        }

        foreach (ArcaneLobbyMember member in _lobby.Members)
        {
            GUILayout.Label("· " + member.Pseudo + "  →  " + Encoding.UTF8.GetString(member.Payload));
        }

        if (GUILayout.Button("Invite the first friend who is online"))
        {
            InviteAFriend();
        }

        if (GUILayout.Button("Leave"))
        {
            Leave();
        }
    }

    private async void Host()
    {
        ArcaneLobby lobby = await Arcane.Lobbies.CreateAsync(
            MaxPlayers,
            ArcaneLobbyVisibility.FriendsAndCode,
            MyConnectionBlob());

        Arcane.RunOnMainThread(() =>
        {
            if (lobby == null)
            {
                Log("Could not host: " + Arcane.LastError);
                return;
            }

            _lobby = lobby;
            Log("Hosting — code " + lobby.JoinCode);
        });
    }

    private async void JoinByCode(string code)
    {
        ArcaneLobby lobby = await Arcane.Lobbies.JoinByCodeAsync(code, MyConnectionBlob());

        Arcane.RunOnMainThread(() =>
        {
            if (lobby == null)
            {
                // e.g. lobby_not_found, lobby_full, not_friends
                Log("Could not join: " + Arcane.LastError);
                return;
            }

            _lobby = lobby;
            Log("Joined " + lobby.LobbyId + " — connecting to " + Encoding.UTF8.GetString(lobby.HostPayload));
            ConnectTo(lobby.HostPayload);
        });
    }

    private void OnFriendsResync(ArcaneFriendEvent resync)
    {
        // Changes were lost: re-read with Arcane.Friends.ListAsync().
        Log("Friends resync — re-read the friends list");
    }

    private void OnPresenceChanged(ArcaneFriendEvent presence)
    {
        string where = presence.InGame
            ? "in this game"
            : presence.PlayingGameId != null ? "playing something else"
            : presence.Online ? "online" : "offline";
        Log(presence.UserId + " is now " + where);
    }

    private async void InviteAFriend()
    {
        ArcaneFriendList friends = await Arcane.Friends.ListAsync();
        string lobbyId = _lobby.LobbyId;

        foreach (ArcaneFriend friend in friends.Friends)
        {
            if (!friend.Online)
            {
                continue;
            }

            bool invited = await Arcane.Lobbies.InviteAsync(lobbyId, friend.UserId);
            Arcane.RunOnMainThread(() => Log(invited ? "Invited " + friend.Pseudo : "Invite failed: " + Arcane.LastError));
            return;
        }

        Arcane.RunOnMainThread(() => Log("No friend is online."));
    }

    private async void Leave()
    {
        string lobbyId = _lobby.LobbyId;
        _lobby = null;
        await Arcane.Lobbies.LeaveAsync(lobbyId);
        Arcane.RunOnMainThread(() => Log("Left " + lobbyId));
    }

    private void OnInvite(ArcaneLobbyEvent lobbyEvent)
    {
        Log(lobbyEvent.Pseudo + " invited you — " + (lobbyEvent.JoinCode ?? lobbyEvent.LobbyId));
    }

    private void OnMemberJoined(ArcaneLobbyEvent lobbyEvent)
    {
        Log(lobbyEvent.Pseudo + " joined");
        ConnectTo(lobbyEvent.Payload);
        Refresh();
    }

    private void OnMemberLeft(ArcaneLobbyEvent lobbyEvent)
    {
        Log(lobbyEvent.UserId + " left");
        Refresh();
    }

    private void OnLobbyClosed(ArcaneLobbyEvent lobbyEvent)
    {
        Log("The lobby closed");
        _lobby = null;
    }

    private void OnHostChanged(ArcaneLobbyEvent lobbyEvent)
    {
        // Transfer lobbies only: reopen the coop network.
        Log(lobbyEvent.UserId + " is the host now");
        Refresh();
    }

    private void OnResync(ArcaneLobbyEvent lobbyEvent)
    {
        // Events were lost: re-read the lobby.
        Log("Resync — re-reading the lobby");
        Refresh();
    }

    private async void Refresh()
    {
        if (_lobby == null)
        {
            return;
        }

        string lobbyId = _lobby.LobbyId;
        ArcaneLobby lobby = await Arcane.Lobbies.GetAsync(lobbyId);
        Arcane.RunOnMainThread(() =>
        {
            // The player may have left meanwhile.
            if (lobby != null && _lobby != null && _lobby.LobbyId == lobbyId)
            {
                _lobby = lobby;
            }
        });
    }

    private static byte[] MyConnectionBlob()
    {
        return Encoding.UTF8.GetBytes("udp://" + SystemInfo.deviceUniqueIdentifier + ":7777");
    }

    private void ConnectTo(byte[] payload)
    {
        if (payload == null || payload.Length == 0)
        {
            return;
        }

        Debug.Log("[Arcane] connect to " + Encoding.UTF8.GetString(payload));
    }

    private void Log(string line)
    {
        _log.Insert(0, line);
        if (_log.Count > 10)
        {
            _log.RemoveAt(_log.Count - 1);
        }
    }
}
