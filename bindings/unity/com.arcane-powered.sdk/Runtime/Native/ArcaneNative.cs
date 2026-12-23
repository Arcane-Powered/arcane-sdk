// SPDX-License-Identifier: MIT OR Apache-2.0
using System;
using System.Runtime.InteropServices;

namespace ArcanePowered.Native
{
    // Strings cross as NUL-terminated UTF-8 bytes: the default ANSI marshalling mangles non-ASCII.
    internal static class ArcaneNative
    {
#if (UNITY_IOS || UNITY_TVOS || UNITY_VISIONOS || UNITY_WEBGL) && !UNITY_EDITOR
        internal const string Lib = "__Internal";
#else
        internal const string Lib = "arcane_sdk";
#endif

        internal const int Ok = 0;
        internal const int ErrArgument = 1;
        internal const int ErrSdk = 2;

        internal const int ErrNotInitialized = -1;
        internal const int ErrBadBuffer = -2;
        internal const int ErrBufferTooSmall = -3;
        internal const int ErrUnavailable = -4;
        internal const int ErrNotFound = -5;

        internal const int OwnershipOwned = 0;
        internal const int OwnershipDrmDisabled = 1;

        internal const int LobbyFriends = 0;
        internal const int LobbyCode = 1;
        internal const int LobbyFriendsAndCode = 2;
        internal const int LobbyPublic = 3;

        private const CallingConvention Cdecl = CallingConvention.Cdecl;

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_init(byte[] err_buf, UIntPtr err_len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_init_drm_free(byte[] err_buf, UIntPtr err_len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_disconnected_reason_json(byte[] buf, UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_refresh(byte[] err_buf, UIntPtr err_len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern void arcane_sdk_shutdown();

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_is_initialized();

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern void arcane_sdk_frame();

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_set_graphics(byte[] resolution, byte[] preset);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_session_json(byte[] buf, UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_ownership();

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern long arcane_sdk_ticket_expires_at();

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern long arcane_sdk_checked_at();

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_user_id(byte[] buf, UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_game_id(byte[] buf, UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_device_hash(byte[] buf, UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_achievements_json(byte[] buf, UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_achievement_unlock(byte[] key, byte[] err_buf, UIntPtr err_len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_achievement_is_unlocked(byte[] key);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_friends_json(byte[] buf, UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_friend_request(byte[] user_id, byte[] err_buf, UIntPtr err_len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_friends_subscribe();

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_friend_events_json(byte[] buf, UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_lobby_create(
            byte max_players,
            int visibility,
            byte[] payload_b64,
            byte[] buf,
            UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_lobby_create_json(byte[] options_json, byte[] buf, UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_lobby_set_metadata(byte[] lobby_id, byte[] metadata_json, byte[] buf, UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_lobby_search(byte[] query_json, byte[] buf, UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_lobby_join(byte[] lobby_id, byte[] payload_b64, byte[] buf, UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_lobby_join_code(byte[] join_code, byte[] payload_b64, byte[] buf, UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_lobby_get(byte[] lobby_id, byte[] buf, UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_lobby_invite(byte[] lobby_id, byte[] to_user_id, byte[] err_buf, UIntPtr err_len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_lobby_leave(byte[] lobby_id, byte[] err_buf, UIntPtr err_len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_lobby_close(byte[] lobby_id, byte[] err_buf, UIntPtr err_len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_lobby_events_json(byte[] buf, UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_launch_join_code(byte[] buf, UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_net_open(byte[] lobby_id, int allow_relay, byte[] err_buf, UIntPtr err_len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_net_send(
            ushort peer,
            int channel,
            byte[] data,
            UIntPtr data_len,
            byte[] err_buf,
            UIntPtr err_len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_net_receive(out ushort peer, out int channel, byte[] buf, UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_net_events_json(byte[] buf, UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern void arcane_sdk_net_close();

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_net_is_open();

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_saves_list_json(byte[] buf, UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_saves_read(byte[] slot, byte[] buf, UIntPtr len, out UIntPtr out_size);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_saves_write(
            byte[] slot,
            byte[] data,
            UIntPtr data_len,
            byte[] err_buf,
            UIntPtr err_len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_saves_delete(byte[] slot, byte[] err_buf, UIntPtr err_len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_saves_status_json(byte[] buf, UIntPtr len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_saves_flush(byte[] err_buf, UIntPtr err_len);

        [DllImport(Lib, CallingConvention = Cdecl)]
        internal static extern int arcane_sdk_last_error_json(byte[] buf, UIntPtr len);

        private static bool _probed;
        private static bool _available;

        internal static bool IsAvailable
        {
            get
            {
                if (_probed)
                {
                    return _available;
                }

                try
                {
                    arcane_sdk_is_initialized();
                    _available = true;
                }
                catch (DllNotFoundException)
                {
                    _available = false;
                }
                catch (EntryPointNotFoundException)
                {
                    _available = false;
                }

                _probed = true;
                return _available;
            }
        }
    }
}
