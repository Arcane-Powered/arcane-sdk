// SPDX-License-Identifier: MIT OR Apache-2.0
#include "ArcaneSubsystem.h"
#include "ArcanePoweredModule.h"

#include "Dom/JsonObject.h"
#include "Serialization/JsonReader.h"
#include "Serialization/JsonSerializer.h"
#include "Serialization/JsonWriter.h"

namespace
{
	constexpr int32 ArcaneOk = 0;
	constexpr int32 ArcaneErrBufferTooSmall = -3;
	constexpr int32 ArcaneErrNotFound = -5;

	bool ReadNativeJsonString(FArcanePoweredModule::FnGetStr Fn, FString& OutJson, FArcaneError& OutError)
	{
		if (Fn == nullptr)
		{
			OutError.Code = EArcaneErrorCode::PluginMissing;
			OutError.CodeName = TEXT("plugin_missing");
			OutError.Message = TEXT("Arcane SDK native library is not loaded.");
			return false;
		}

		TArray<ANSICHAR> Buffer;
		Buffer.SetNumZeroed(4096);
		int32 Rc = Fn(Buffer.GetData(), static_cast<size_t>(Buffer.Num()));
		while (Rc == ArcaneErrBufferTooSmall && Buffer.Num() < 4 * 1024 * 1024)
		{
			Buffer.SetNumZeroed(Buffer.Num() * 2);
			Rc = Fn(Buffer.GetData(), static_cast<size_t>(Buffer.Num()));
		}

		if (Rc >= 0)
		{
			OutJson = UTF8_TO_TCHAR(Buffer.GetData());
			OutError = FArcaneError::Ok();
			return true;
		}

		return false;
	}

	bool ParseJsonObject(const FString& Raw, TSharedPtr<FJsonObject>& OutObj)
	{
		TSharedRef<TJsonReader<>> Reader = TJsonReaderFactory<>::Create(Raw);
		return FJsonSerializer::Deserialize(Reader, OutObj) && OutObj.IsValid();
	}
}

EArcaneErrorCode FArcaneError::ParseCode(const FString& WireCode)
{
	if (WireCode == TEXT("plugin_missing")) return EArcaneErrorCode::PluginMissing;
	if (WireCode == TEXT("not_initialized")) return EArcaneErrorCode::NotInitialized;
	if (WireCode == TEXT("invalid_argument")) return EArcaneErrorCode::InvalidArgument;
	if (WireCode == TEXT("missing_game_id")) return EArcaneErrorCode::MissingGameId;
	if (WireCode == TEXT("invalid_game_id")) return EArcaneErrorCode::InvalidGameId;
	if (WireCode == TEXT("ticket_missing")) return EArcaneErrorCode::TicketMissing;
	if (WireCode == TEXT("ticket_expired")) return EArcaneErrorCode::TicketExpired;
	if (WireCode == TEXT("ticket_invalid")) return EArcaneErrorCode::TicketInvalid;
	if (WireCode == TEXT("device_mismatch")) return EArcaneErrorCode::DeviceMismatch;
	if (WireCode == TEXT("clock_rollback")) return EArcaneErrorCode::ClockRollback;
	if (WireCode == TEXT("not_owned")) return EArcaneErrorCode::NotOwned;
	if (WireCode == TEXT("access_expired")) return EArcaneErrorCode::AccessExpired;
	if (WireCode == TEXT("not_released")) return EArcaneErrorCode::NotReleased;
	if (WireCode == TEXT("demo_build_required")) return EArcaneErrorCode::DemoBuildRequired;
	if (WireCode == TEXT("network_required")) return EArcaneErrorCode::NetworkRequired;
	if (WireCode == TEXT("not_authenticated")) return EArcaneErrorCode::NotAuthenticated;
	if (WireCode == TEXT("arcane_unavailable")) return EArcaneErrorCode::ArcaneUnavailable;
	if (WireCode == TEXT("feature_unavailable")) return EArcaneErrorCode::FeatureUnavailable;
	if (WireCode == TEXT("unknown_achievement")) return EArcaneErrorCode::UnknownAchievement;
	if (WireCode == TEXT("lobby_not_found")) return EArcaneErrorCode::LobbyNotFound;
	if (WireCode == TEXT("lobby_full")) return EArcaneErrorCode::LobbyFull;
	if (WireCode == TEXT("lobby_closed")) return EArcaneErrorCode::LobbyClosed;
	if (WireCode == TEXT("not_friends")) return EArcaneErrorCode::NotFriends;
	if (WireCode == TEXT("not_host")) return EArcaneErrorCode::NotHost;
	if (WireCode == TEXT("user_not_found")) return EArcaneErrorCode::UserNotFound;
	if (WireCode == TEXT("already_friends")) return EArcaneErrorCode::AlreadyFriends;
	if (WireCode == TEXT("not_in_lobby")) return EArcaneErrorCode::NotInLobby;
	if (WireCode == TEXT("no_open_session")) return EArcaneErrorCode::NoOpenSession;
	if (WireCode == TEXT("rate_limited")) return EArcaneErrorCode::RateLimited;
	if (WireCode == TEXT("slot_invalid")) return EArcaneErrorCode::SlotInvalid;
	if (WireCode == TEXT("slot_too_large")) return EArcaneErrorCode::SlotTooLarge;
	if (WireCode == TEXT("too_many_slots")) return EArcaneErrorCode::TooManySlots;
	if (WireCode == TEXT("offline")) return EArcaneErrorCode::Offline;
	if (WireCode == TEXT("conflict")) return EArcaneErrorCode::Conflict;
	if (WireCode == TEXT("quota")) return EArcaneErrorCode::Quota;
	if (WireCode == TEXT("internal")) return EArcaneErrorCode::Internal;
	return EArcaneErrorCode::Unknown;
}

void UArcaneSubsystem::Initialize(FSubsystemCollectionBase& Collection)
{
	Super::Initialize(Collection);

	FArcaneError InitError;
	if (!TryInitialize(InitError))
	{
		UE_LOG(LogArcanePowered, Warning, TEXT("Arcane SDK init did not succeed at startup: [%s] %s"), *InitError.CodeName, *InitError.Message);
	}

#if ENGINE_MAJOR_VERSION >= 5
	TickerHandle = FTSTicker::GetCoreTicker().AddTicker(
		FTickerDelegate::CreateUObject(this, &UArcaneSubsystem::HandleTick));
#else
	TickerHandle = FTicker::GetCoreTicker().AddTicker(
		FTickerDelegate::CreateUObject(this, &UArcaneSubsystem::HandleTick));
#endif
}

void UArcaneSubsystem::Deinitialize()
{
#if ENGINE_MAJOR_VERSION >= 5
	if (TickerHandle.IsValid())
	{
		FTSTicker::GetCoreTicker().RemoveTicker(TickerHandle);
		TickerHandle.Reset();
	}
#else
	if (TickerHandle.IsValid())
	{
		FTicker::GetCoreTicker().RemoveTicker(TickerHandle);
		TickerHandle.Reset();
	}
#endif

	if (FArcanePoweredModule::IsAvailable())
	{
		FArcanePoweredModule& Mod = FArcanePoweredModule::Get();
		if (Mod.IsNativeLibraryLoaded() && Mod.ArcaneIsInitialized() == 1)
		{
			Mod.ArcaneShutdown();
		}
	}

	Super::Deinitialize();
}

bool UArcaneSubsystem::HandleTick(float DeltaTime)
{
	if (!IsInitialized())
	{
		return true;
	}

	FArcanePoweredModule& Mod = FArcanePoweredModule::Get();
	Mod.ArcaneFrame();
	PumpLobbyEvents();
	PumpNetMessages();
	return true;
}

FArcaneError UArcaneSubsystem::MakePluginMissingError()
{
	FArcaneError Err;
	Err.Code = EArcaneErrorCode::PluginMissing;
	Err.CodeName = TEXT("plugin_missing");
	Err.Message = TEXT("Arcane SDK native library is not loaded.");
	Err.Hint = TEXT("Build or copy the Arcane SDK native library into Plugins/ArcanePowered/Source/ThirdParty/ArcaneSDK/Binaries/.");
	return Err;
}

FArcaneError UArcaneSubsystem::ReadLastNativeError()
{
	if (!FArcanePoweredModule::IsAvailable() || !FArcanePoweredModule::Get().IsNativeLibraryLoaded())
	{
		return MakePluginMissingError();
	}

	FString RawJson;
	FArcaneError Dummy;
	if (!ReadNativeJsonString(FArcanePoweredModule::Get().ArcaneLastErrorJson, RawJson, Dummy))
	{
		return FArcaneError::Ok();
	}

	TSharedPtr<FJsonObject> Obj;
	if (!ParseJsonObject(RawJson, Obj))
	{
		FArcaneError Err;
		Err.Code = EArcaneErrorCode::Unknown;
		Err.CodeName = TEXT("unknown");
		Err.Message = RawJson;
		return Err;
	}

	FArcaneError Err;
	Obj->TryGetStringField(TEXT("code"), Err.CodeName);
	Err.Code = FArcaneError::ParseCode(Err.CodeName);
	Obj->TryGetStringField(TEXT("message"), Err.Message);
	Obj->TryGetStringField(TEXT("hint"), Err.Hint);
	Obj->TryGetBoolField(TEXT("retryable"), Err.bRetryable);
	return Err;
}

bool UArcaneSubsystem::TryInitialize(FArcaneError& OutError)
{
	if (!IsNativeLoaded())
	{
		OutError = MakePluginMissingError();
		return false;
	}
	ANSICHAR ErrBuf[1024] = {0};
	const int32 Rc = FArcanePoweredModule::Get().ArcaneInit(ErrBuf, sizeof(ErrBuf));
	if (Rc == ArcaneOk)
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	OutError = ReadLastNativeError();
	return false;
}

bool UArcaneSubsystem::IsNativeLoaded() const
{
	return FArcanePoweredModule::IsAvailable() && FArcanePoweredModule::Get().IsNativeLibraryLoaded();
}

bool UArcaneSubsystem::IsInitialized() const
{
	return IsNativeLoaded() && FArcanePoweredModule::Get().ArcaneIsInitialized() == 1;
}

bool UArcaneSubsystem::IsOwned() const
{
	return GetOwnershipStatus() == EArcaneOwnershipStatus::Owned;
}

EArcaneOwnershipStatus UArcaneSubsystem::GetOwnershipStatus() const
{
	if (!IsInitialized())
	{
		return EArcaneOwnershipStatus::Unknown;
	}
	const int32 Rc = FArcanePoweredModule::Get().ArcaneOwnership();
	if (Rc == 0) return EArcaneOwnershipStatus::Owned;
	if (Rc == 1) return EArcaneOwnershipStatus::DrmDisabled;
	return EArcaneOwnershipStatus::Unknown;
}

FString UArcaneSubsystem::GetUserId() const
{
	if (!IsInitialized()) return FString();
	ANSICHAR Buf[256] = {0};
	return FArcanePoweredModule::Get().ArcaneUserId(Buf, sizeof(Buf)) >= 0 ? UTF8_TO_TCHAR(Buf) : FString();
}

FString UArcaneSubsystem::GetGameId() const
{
	if (!IsInitialized()) return FString();
	ANSICHAR Buf[256] = {0};
	return FArcanePoweredModule::Get().ArcaneGameId(Buf, sizeof(Buf)) >= 0 ? UTF8_TO_TCHAR(Buf) : FString();
}

FArcaneError UArcaneSubsystem::GetLastError() const
{
	return ReadLastNativeError();
}

void UArcaneSubsystem::SetGraphics(const FString& Resolution, const FString& Preset)
{
	if (!IsInitialized()) return;
	FArcanePoweredModule::Get().ArcaneSetGraphics(TCHAR_TO_UTF8(*Resolution), TCHAR_TO_UTF8(*Preset));
}

// ── Achievements ────────────────────────────────────────────────────────────

bool UArcaneSubsystem::ListAchievements(TArray<FArcaneAchievement>& OutAchievements, FArcaneError& OutError)
{
	OutAchievements.Reset();
	if (!IsNativeLoaded()) { OutError = MakePluginMissingError(); return false; }

	FString JsonStr;
	if (!ReadNativeJsonString(FArcanePoweredModule::Get().ArcaneAchievementsJson, JsonStr, OutError))
	{
		OutError = ReadLastNativeError();
		return false;
	}

	TSharedPtr<FJsonObject> Root;
	const TArray<TSharedPtr<FJsonValue>>* Items = nullptr;
	if (!ParseJsonObject(JsonStr, Root) || !Root->TryGetArrayField(TEXT("achievements"), Items))
	{
		return false;
	}

	for (const TSharedPtr<FJsonValue>& Val : *Items)
	{
		const TSharedPtr<FJsonObject> Obj = Val->AsObject();
		if (!Obj.IsValid()) continue;
		FArcaneAchievement Entry;
		Obj->TryGetStringField(TEXT("key"), Entry.Key);
		Obj->TryGetStringField(TEXT("title"), Entry.Title);
		Obj->TryGetStringField(TEXT("description"), Entry.Description);
		Obj->TryGetStringField(TEXT("icon_url"), Entry.IconUrl);
		Obj->TryGetBoolField(TEXT("hidden"), Entry.bHidden);
		double UnlockedAt = 0.0;
		if (Obj->TryGetNumberField(TEXT("unlocked_at"), UnlockedAt))
		{
			Entry.bUnlocked = true;
			Entry.UnlockedAtUnix = static_cast<int64>(UnlockedAt);
		}
		OutAchievements.Add(MoveTemp(Entry));
	}
	OutError = FArcaneError::Ok();
	return true;
}

bool UArcaneSubsystem::UnlockAchievement(const FString& Key, FArcaneError& OutError)
{
	if (!IsNativeLoaded()) { OutError = MakePluginMissingError(); return false; }
	ANSICHAR ErrBuf[1024] = {0};
	if (FArcanePoweredModule::Get().ArcaneAchievementUnlock(TCHAR_TO_UTF8(*Key), ErrBuf, sizeof(ErrBuf)) == ArcaneOk)
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	OutError = ReadLastNativeError();
	return false;
}

bool UArcaneSubsystem::IsAchievementUnlocked(const FString& Key) const
{
	if (!IsInitialized()) return false;
	return FArcanePoweredModule::Get().ArcaneAchievementIsUnlocked(TCHAR_TO_UTF8(*Key)) == 1;
}

// ── Cloud Saves ─────────────────────────────────────────────────────────────

bool UArcaneSubsystem::ListSaves(TArray<FArcaneSaveSlot>& OutSlots, FArcaneError& OutError)
{
	OutSlots.Reset();
	if (!IsNativeLoaded()) { OutError = MakePluginMissingError(); return false; }

	FString JsonStr;
	if (!ReadNativeJsonString(FArcanePoweredModule::Get().ArcaneSavesListJson, JsonStr, OutError))
	{
		OutError = ReadLastNativeError();
		return false;
	}

	TSharedPtr<FJsonObject> Root;
	const TArray<TSharedPtr<FJsonValue>>* Items = nullptr;
	if (!ParseJsonObject(JsonStr, Root) || !Root->TryGetArrayField(TEXT("slots"), Items))
	{
		return false;
	}

	for (const TSharedPtr<FJsonValue>& Val : *Items)
	{
		const TSharedPtr<FJsonObject> Obj = Val->AsObject();
		if (!Obj.IsValid()) continue;
		FArcaneSaveSlot Entry;
		Obj->TryGetStringField(TEXT("slot"), Entry.Slot);
		double SizeBytes = 0.0;
		if (Obj->TryGetNumberField(TEXT("size_bytes"), SizeBytes))
		{
			Entry.SizeBytes = static_cast<int64>(SizeBytes);
		}
		Obj->TryGetStringField(TEXT("updated_at"), Entry.UpdatedAt);
		OutSlots.Add(MoveTemp(Entry));
	}
	OutError = FArcaneError::Ok();
	return true;
}

bool UArcaneSubsystem::ReadSave(const FString& Slot, TArray<uint8>& OutData, bool& bOutFound, FArcaneError& OutError)
{
	OutData.Reset();
	bOutFound = false;
	if (!IsNativeLoaded()) { OutError = MakePluginMissingError(); return false; }

	FTCHARToUTF8 SlotUtf8(*Slot);
	TArray<uint8> Buffer;
	Buffer.SetNumUninitialized(64 * 1024);
	size_t Required = 0;

	int32 Rc = FArcanePoweredModule::Get().ArcaneSavesRead(SlotUtf8.Get(), Buffer.GetData(), Buffer.Num(), &Required);
	if (Rc == ArcaneErrBufferTooSmall && Required > 0)
	{
		Buffer.SetNumUninitialized(static_cast<int32>(Required));
		Rc = FArcanePoweredModule::Get().ArcaneSavesRead(SlotUtf8.Get(), Buffer.GetData(), Buffer.Num(), &Required);
	}

	if (Rc >= 0)
	{
		Buffer.SetNum(Rc, false);
		OutData = MoveTemp(Buffer);
		bOutFound = true;
		OutError = FArcaneError::Ok();
		return true;
	}

	if (Rc == ArcaneErrNotFound)
	{
		bOutFound = false;
		OutError = FArcaneError::Ok();
		return true;
	}

	OutError = ReadLastNativeError();
	if (!OutError.IsError())
	{
		OutError.Code = EArcaneErrorCode::Unknown;
		OutError.CodeName = TEXT("unknown");
		OutError.Message = FString::Printf(TEXT("Reading save slot '%s' failed (code %d)."), *Slot, Rc);
	}
	return false;
}

bool UArcaneSubsystem::ReadSaveString(const FString& Slot, FString& OutText, bool& bOutFound, FArcaneError& OutError)
{
	OutText.Reset();
	TArray<uint8> Bytes;
	if (!ReadSave(Slot, Bytes, bOutFound, OutError))
	{
		return false;
	}
	if (bOutFound && Bytes.Num() > 0)
	{
		Bytes.Add(0);
		OutText = UTF8_TO_TCHAR(reinterpret_cast<const ANSICHAR*>(Bytes.GetData()));
	}
	return true;
}

bool UArcaneSubsystem::WriteSave(const FString& Slot, const TArray<uint8>& Data, FArcaneError& OutError)
{
	if (!IsNativeLoaded()) { OutError = MakePluginMissingError(); return false; }
	ANSICHAR ErrBuf[1024] = {0};
	const int32 Rc = FArcanePoweredModule::Get().ArcaneSavesWrite(
		TCHAR_TO_UTF8(*Slot),
		Data.Num() > 0 ? Data.GetData() : nullptr,
		static_cast<size_t>(Data.Num()),
		ErrBuf,
		sizeof(ErrBuf));
	if (Rc == ArcaneOk)
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	OutError = ReadLastNativeError();
	return false;
}

bool UArcaneSubsystem::WriteSaveString(const FString& Slot, const FString& Text, FArcaneError& OutError)
{
	FTCHARToUTF8 Utf8(*Text);
	TArray<uint8> Bytes;
	if (Utf8.Length() > 0)
	{
		Bytes.Append(reinterpret_cast<const uint8*>(Utf8.Get()), Utf8.Length());
	}
	return WriteSave(Slot, Bytes, OutError);
}

bool UArcaneSubsystem::DeleteSave(const FString& Slot, FArcaneError& OutError)
{
	if (!IsNativeLoaded()) { OutError = MakePluginMissingError(); return false; }
	ANSICHAR ErrBuf[1024] = {0};
	if (FArcanePoweredModule::Get().ArcaneSavesDelete(TCHAR_TO_UTF8(*Slot), ErrBuf, sizeof(ErrBuf)) == ArcaneOk)
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	OutError = ReadLastNativeError();
	return false;
}

bool UArcaneSubsystem::GetSaveStatus(FArcaneSaveStatus& OutStatus, FArcaneError& OutError)
{
	OutStatus = FArcaneSaveStatus();
	if (!IsNativeLoaded()) { OutError = MakePluginMissingError(); return false; }

	FString JsonStr;
	if (!ReadNativeJsonString(FArcanePoweredModule::Get().ArcaneSavesStatusJson, JsonStr, OutError))
	{
		OutError = ReadLastNativeError();
		return false;
	}

	TSharedPtr<FJsonObject> Root;
	if (!ParseJsonObject(JsonStr, Root))
	{
		return false;
	}

	FString StatusRaw;
	Root->TryGetStringField(TEXT("status"), StatusRaw);
	if (StatusRaw == TEXT("syncing")) OutStatus.State = EArcaneSaveSyncState::Syncing;
	else if (StatusRaw == TEXT("conflict")) OutStatus.State = EArcaneSaveSyncState::Conflict;
	else if (StatusRaw == TEXT("offline")) OutStatus.State = EArcaneSaveSyncState::Offline;
	else if (StatusRaw == TEXT("quota")) OutStatus.State = EArcaneSaveSyncState::Quota;
	else OutStatus.State = EArcaneSaveSyncState::Synced;

	Root->TryGetBoolField(TEXT("cloud_enabled"), OutStatus.bCloudEnabled);
	Root->TryGetStringField(TEXT("message"), OutStatus.Message);
	OutError = FArcaneError::Ok();
	return true;
}

bool UArcaneSubsystem::FlushSaves(FArcaneError& OutError)
{
	if (!IsNativeLoaded()) { OutError = MakePluginMissingError(); return false; }
	ANSICHAR ErrBuf[1024] = {0};
	if (FArcanePoweredModule::Get().ArcaneSavesFlush(ErrBuf, sizeof(ErrBuf)) == ArcaneOk)
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	OutError = ReadLastNativeError();
	return false;
}

// ── Friends ─────────────────────────────────────────────────────────────────

bool UArcaneSubsystem::ListFriends(TArray<FArcaneFriend>& OutFriends, FArcaneError& OutError)
{
	OutFriends.Reset();
	if (!IsNativeLoaded()) { OutError = MakePluginMissingError(); return false; }

	FString JsonStr;
	if (!ReadNativeJsonString(FArcanePoweredModule::Get().ArcaneFriendsJson, JsonStr, OutError))
	{
		OutError = ReadLastNativeError();
		return false;
	}

	TSharedPtr<FJsonObject> Root;
	const TArray<TSharedPtr<FJsonValue>>* Items = nullptr;
	if (!ParseJsonObject(JsonStr, Root) || !Root->TryGetArrayField(TEXT("friends"), Items))
	{
		return false;
	}

	for (const TSharedPtr<FJsonValue>& Val : *Items)
	{
		const TSharedPtr<FJsonObject> Obj = Val->AsObject();
		if (!Obj.IsValid()) continue;
		FArcaneFriend Friend;
		Obj->TryGetStringField(TEXT("user_id"), Friend.UserId);
		Obj->TryGetStringField(TEXT("pseudo"), Friend.Pseudo);
		Obj->TryGetBoolField(TEXT("online"), Friend.bOnline);
		Obj->TryGetBoolField(TEXT("in_game"), Friend.bInGame);
		Obj->TryGetBoolField(TEXT("joinable"), Friend.bJoinable);
		Obj->TryGetStringField(TEXT("lobby_id"), Friend.LobbyId);
		OutFriends.Add(MoveTemp(Friend));
	}
	OutError = FArcaneError::Ok();
	return true;
}

bool UArcaneSubsystem::SendFriendRequest(const FString& UserId, FArcaneError& OutError)
{
	if (!IsNativeLoaded()) { OutError = MakePluginMissingError(); return false; }
	ANSICHAR ErrBuf[1024] = {0};
	if (FArcanePoweredModule::Get().ArcaneFriendRequest(TCHAR_TO_UTF8(*UserId), ErrBuf, sizeof(ErrBuf)) == ArcaneOk)
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	OutError = ReadLastNativeError();
	return false;
}

// ── P2P Lobbies ─────────────────────────────────────────────────────────────

bool UArcaneSubsystem::ParseLobbyJson(const FString& JsonStr, FArcaneLobby& OutLobby)
{
	TSharedPtr<FJsonObject> Root;
	if (!ParseJsonObject(JsonStr, Root)) return false;

	OutLobby = FArcaneLobby();
	Root->TryGetStringField(TEXT("lobby_id"), OutLobby.LobbyId);
	Root->TryGetStringField(TEXT("join_code"), OutLobby.JoinCode);
	Root->TryGetStringField(TEXT("host_user_id"), OutLobby.HostUserId);
	Root->TryGetStringField(TEXT("host_payload"), OutLobby.HostPayloadBase64);
	double MaxPlayers = 0.0;
	if (Root->TryGetNumberField(TEXT("max_players"), MaxPlayers))
	{
		OutLobby.MaxPlayers = static_cast<int32>(MaxPlayers);
	}
	FString HostLeave;
	Root->TryGetStringField(TEXT("host_leave"), HostLeave);
	OutLobby.HostLeave = HostLeave == TEXT("transfer") ? EArcaneHostLeave::Transfer : EArcaneHostLeave::Close;
	const TArray<TSharedPtr<FJsonValue>>* Members = nullptr;
	if (Root->TryGetArrayField(TEXT("members"), Members))
	{
		for (const TSharedPtr<FJsonValue>& Val : *Members)
		{
			const TSharedPtr<FJsonObject> Obj = Val->AsObject();
			if (!Obj.IsValid()) continue;
			FArcaneLobbyMember M;
			Obj->TryGetStringField(TEXT("user_id"), M.UserId);
			Obj->TryGetStringField(TEXT("pseudo"), M.Pseudo);
			Obj->TryGetStringField(TEXT("payload"), M.PayloadBase64);
			OutLobby.Members.Add(MoveTemp(M));
		}
	}
	return true;
}

bool UArcaneSubsystem::CreateLobby(int32 MaxPlayers, EArcaneLobbyVisibility Visibility, const FString& PayloadBase64, FArcaneLobby& OutLobby, FArcaneError& OutError)
{
	if (!IsNativeLoaded()) { OutError = MakePluginMissingError(); return false; }
	TArray<ANSICHAR> Buf;
	Buf.SetNumZeroed(16384);
	FTCHARToUTF8 PayloadUtf8(*PayloadBase64);
	const char* PayloadPtr = PayloadBase64.IsEmpty() ? nullptr : PayloadUtf8.Get();
	const int32 Rc = FArcanePoweredModule::Get().ArcaneLobbyCreate(
		static_cast<uint8>(FMath::Clamp(MaxPlayers, 2, 255)),
		static_cast<int32>(Visibility),
		PayloadPtr,
		Buf.GetData(),
		static_cast<size_t>(Buf.Num()));
	if (Rc >= 0 && ParseLobbyJson(UTF8_TO_TCHAR(Buf.GetData()), OutLobby))
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	OutError = ReadLastNativeError();
	return false;
}

bool UArcaneSubsystem::CreateLobbyWithHostLeave(int32 MaxPlayers, EArcaneLobbyVisibility Visibility, EArcaneHostLeave HostLeave, const FString& PayloadBase64, FArcaneLobby& OutLobby, FArcaneError& OutError)
{
	if (!IsNativeLoaded()) { OutError = MakePluginMissingError(); return false; }
	static const TCHAR* VisibilityNames[] = { TEXT("friends"), TEXT("code"), TEXT("friends_and_code"), TEXT("public") };
	TSharedRef<FJsonObject> Options = MakeShared<FJsonObject>();
	Options->SetNumberField(TEXT("max_players"), FMath::Clamp(MaxPlayers, 2, 64));
	Options->SetStringField(TEXT("visibility"), VisibilityNames[FMath::Clamp(static_cast<int32>(Visibility), 0, 3)]);
	if (!PayloadBase64.IsEmpty())
	{
		Options->SetStringField(TEXT("payload"), PayloadBase64);
	}
	Options->SetStringField(TEXT("host_leave"), HostLeave == EArcaneHostLeave::Transfer ? TEXT("transfer") : TEXT("close"));
	FString OptionsJson;
	TSharedRef<TJsonWriter<>> Writer = TJsonWriterFactory<>::Create(&OptionsJson);
	FJsonSerializer::Serialize(Options, Writer);

	TArray<ANSICHAR> Buf;
	Buf.SetNumZeroed(16384);
	const int32 Rc = FArcanePoweredModule::Get().ArcaneLobbyCreateJson(
		TCHAR_TO_UTF8(*OptionsJson),
		Buf.GetData(),
		static_cast<size_t>(Buf.Num()));
	if (Rc >= 0 && ParseLobbyJson(UTF8_TO_TCHAR(Buf.GetData()), OutLobby))
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	OutError = ReadLastNativeError();
	return false;
}

bool UArcaneSubsystem::JoinLobbyByCode(const FString& JoinCode, const FString& PayloadBase64, FArcaneLobby& OutLobby, FArcaneError& OutError)
{
	if (!IsNativeLoaded()) { OutError = MakePluginMissingError(); return false; }
	TArray<ANSICHAR> Buf;
	Buf.SetNumZeroed(16384);
	FTCHARToUTF8 PayloadUtf8(*PayloadBase64);
	const char* PayloadPtr = PayloadBase64.IsEmpty() ? nullptr : PayloadUtf8.Get();
	const int32 Rc = FArcanePoweredModule::Get().ArcaneLobbyJoinCode(
		TCHAR_TO_UTF8(*JoinCode),
		PayloadPtr,
		Buf.GetData(),
		static_cast<size_t>(Buf.Num()));
	if (Rc >= 0 && ParseLobbyJson(UTF8_TO_TCHAR(Buf.GetData()), OutLobby))
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	OutError = ReadLastNativeError();
	return false;
}

bool UArcaneSubsystem::JoinLobby(const FString& LobbyId, const FString& PayloadBase64, FArcaneLobby& OutLobby, FArcaneError& OutError)
{
	if (!IsNativeLoaded()) { OutError = MakePluginMissingError(); return false; }
	TArray<ANSICHAR> Buf;
	Buf.SetNumZeroed(16384);
	FTCHARToUTF8 PayloadUtf8(*PayloadBase64);
	const char* PayloadPtr = PayloadBase64.IsEmpty() ? nullptr : PayloadUtf8.Get();
	const int32 Rc = FArcanePoweredModule::Get().ArcaneLobbyJoin(
		TCHAR_TO_UTF8(*LobbyId),
		PayloadPtr,
		Buf.GetData(),
		static_cast<size_t>(Buf.Num()));
	if (Rc >= 0 && ParseLobbyJson(UTF8_TO_TCHAR(Buf.GetData()), OutLobby))
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	OutError = ReadLastNativeError();
	return false;
}

bool UArcaneSubsystem::GetLobby(const FString& LobbyId, FArcaneLobby& OutLobby, FArcaneError& OutError)
{
	if (!IsNativeLoaded()) { OutError = MakePluginMissingError(); return false; }
	TArray<ANSICHAR> Buf;
	Buf.SetNumZeroed(16384);
	const int32 Rc = FArcanePoweredModule::Get().ArcaneLobbyGet(
		TCHAR_TO_UTF8(*LobbyId),
		Buf.GetData(),
		static_cast<size_t>(Buf.Num()));
	if (Rc >= 0 && ParseLobbyJson(UTF8_TO_TCHAR(Buf.GetData()), OutLobby))
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	OutError = ReadLastNativeError();
	return false;
}

bool UArcaneSubsystem::InviteToLobby(const FString& LobbyId, const FString& UserId, FArcaneError& OutError)
{
	if (!IsNativeLoaded()) { OutError = MakePluginMissingError(); return false; }
	ANSICHAR ErrBuf[1024] = {0};
	if (FArcanePoweredModule::Get().ArcaneLobbyInvite(TCHAR_TO_UTF8(*LobbyId), TCHAR_TO_UTF8(*UserId), ErrBuf, sizeof(ErrBuf)) == ArcaneOk)
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	OutError = ReadLastNativeError();
	return false;
}

bool UArcaneSubsystem::LeaveLobby(const FString& LobbyId, FArcaneError& OutError)
{
	if (!IsNativeLoaded()) { OutError = MakePluginMissingError(); return false; }
	ANSICHAR ErrBuf[1024] = {0};
	if (FArcanePoweredModule::Get().ArcaneLobbyLeave(TCHAR_TO_UTF8(*LobbyId), ErrBuf, sizeof(ErrBuf)) == ArcaneOk)
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	OutError = ReadLastNativeError();
	return false;
}

bool UArcaneSubsystem::CloseLobby(const FString& LobbyId, FArcaneError& OutError)
{
	if (!IsNativeLoaded()) { OutError = MakePluginMissingError(); return false; }
	ANSICHAR ErrBuf[1024] = {0};
	if (FArcanePoweredModule::Get().ArcaneLobbyClose(TCHAR_TO_UTF8(*LobbyId), ErrBuf, sizeof(ErrBuf)) == ArcaneOk)
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	OutError = ReadLastNativeError();
	return false;
}

FString UArcaneSubsystem::GetLaunchJoinCode() const
{
	if (!IsInitialized()) return FString();
	ANSICHAR Buf[32] = {0};
	return FArcanePoweredModule::Get().ArcaneLaunchJoinCode(Buf, sizeof(Buf)) >= 0 ? UTF8_TO_TCHAR(Buf) : FString();
}

void UArcaneSubsystem::PumpLobbyEvents()
{
	if (!OnLobbyEvent.IsBound()) return;

	FString JsonStr;
	FArcaneError Err;
	if (!ReadNativeJsonString(FArcanePoweredModule::Get().ArcaneLobbyEventsJson, JsonStr, Err))
	{
		return;
	}

	TSharedPtr<FJsonObject> Root;
	const TArray<TSharedPtr<FJsonValue>>* Events = nullptr;
	if (!ParseJsonObject(JsonStr, Root) || !Root->TryGetArrayField(TEXT("events"), Events))
	{
		return;
	}

	for (const TSharedPtr<FJsonValue>& Val : *Events)
	{
		const TSharedPtr<FJsonObject> Obj = Val->AsObject();
		if (!Obj.IsValid()) continue;
		FArcaneLobbyEvent Ev;
		FString TypeStr;
		Obj->TryGetStringField(TEXT("type"), TypeStr);
		if (TypeStr == TEXT("invite")) Ev.Type = EArcaneLobbyEventType::Invite;
		else if (TypeStr == TEXT("member_joined")) Ev.Type = EArcaneLobbyEventType::MemberJoined;
		else if (TypeStr == TEXT("member_left")) Ev.Type = EArcaneLobbyEventType::MemberLeft;
		else if (TypeStr == TEXT("lobby_closed")) Ev.Type = EArcaneLobbyEventType::LobbyClosed;
		else if (TypeStr == TEXT("lobby_updated")) Ev.Type = EArcaneLobbyEventType::LobbyUpdated;
		else if (TypeStr == TEXT("host_changed")) Ev.Type = EArcaneLobbyEventType::HostChanged;
		else if (TypeStr == TEXT("resync")) Ev.Type = EArcaneLobbyEventType::Resync;

		Obj->TryGetStringField(TEXT("lobby_id"), Ev.LobbyId);
		Obj->TryGetStringField(TEXT("user_id"), Ev.UserId);
		if (Ev.UserId.IsEmpty())
		{
			Obj->TryGetStringField(TEXT("from_user_id"), Ev.UserId);
		}
		Obj->TryGetStringField(TEXT("pseudo"), Ev.Pseudo);
		Obj->TryGetStringField(TEXT("join_code"), Ev.JoinCode);
		Obj->TryGetStringField(TEXT("payload"), Ev.PayloadBase64);
		OnLobbyEvent.Broadcast(Ev);
	}
}

// ── Coop Network ────────────────────────────────────────────────────────────

bool UArcaneSubsystem::OpenNet(const FString& LobbyId, bool bAllowRelay, FArcaneError& OutError)
{
	if (!IsNativeLoaded()) { OutError = MakePluginMissingError(); return false; }
	ANSICHAR ErrBuf[1024] = {0};
	if (FArcanePoweredModule::Get().ArcaneNetOpen(TCHAR_TO_UTF8(*LobbyId), bAllowRelay ? 1 : 0, ErrBuf, sizeof(ErrBuf)) == ArcaneOk)
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	OutError = ReadLastNativeError();
	return false;
}

bool UArcaneSubsystem::SendNetMessage(int32 Peer, EArcaneNetChannel Channel, const TArray<uint8>& Data, FArcaneError& OutError)
{
	if (!IsNativeLoaded()) { OutError = MakePluginMissingError(); return false; }
	ANSICHAR ErrBuf[1024] = {0};
	const int32 Rc = FArcanePoweredModule::Get().ArcaneNetSend(
		static_cast<uint16>(Peer),
		static_cast<int32>(Channel),
		Data.Num() > 0 ? Data.GetData() : nullptr,
		static_cast<size_t>(Data.Num()),
		ErrBuf,
		sizeof(ErrBuf));
	if (Rc == ArcaneOk)
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	OutError = ReadLastNativeError();
	return false;
}

void UArcaneSubsystem::CloseNet()
{
	if (IsNativeLoaded())
	{
		FArcanePoweredModule::Get().ArcaneNetClose();
	}
}

bool UArcaneSubsystem::IsNetOpen() const
{
	return IsInitialized() && FArcanePoweredModule::Get().ArcaneNetIsOpen() == 1;
}

void UArcaneSubsystem::PumpNetMessages()
{
	if (!OnNetMessage.IsBound() || !IsNetOpen()) return;

	TArray<uint8> Buf;
	Buf.SetNumUninitialized(65536);
	for (int32 Count = 0; Count < 64; ++Count)
	{
		uint16 Peer = 0;
		int32 Channel = 0;
		const int32 Len = FArcanePoweredModule::Get().ArcaneNetReceive(&Peer, &Channel, Buf.GetData(), static_cast<size_t>(Buf.Num()));
		if (Len <= 0)
		{
			break;
		}
		FArcaneNetMessage Msg;
		Msg.Peer = static_cast<int32>(Peer);
		Msg.Channel = Channel == 1 ? EArcaneNetChannel::Unreliable : EArcaneNetChannel::Reliable;
		Msg.Data.Append(Buf.GetData(), Len);
		OnNetMessage.Broadcast(Msg);
	}
}
