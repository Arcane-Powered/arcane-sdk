// SPDX-License-Identifier: MIT OR Apache-2.0
#include "ArcaneSubsystem.h"
#include <atomic>
#include "ArcanePoweredModule.h"

#include "Dom/JsonObject.h"
#include "Serialization/JsonReader.h"
#include "Serialization/JsonSerializer.h"
#include "Serialization/JsonWriter.h"

namespace
{
	std::atomic<bool> bDrmFreeDeclared{false};

	constexpr int32 ArcaneOk = 0;
	constexpr int32 ArcaneErrNotInitialized = -1;
	constexpr int32 ArcaneErrBufferTooSmall = -3;
	constexpr int32 ArcaneErrUnavailable = -4;
	constexpr int32 ArcaneErrNotFound = -5;
	constexpr size_t MaxSaveSlotBytes = 32 * 1024 * 1024;
	constexpr int32 LobbySingleShotBufferSize = 512 * 1024;
	constexpr int32 LobbyGetInitialBufferSize = 16384;
	constexpr int32 MaxDynamicBufferSize = 4 * 1024 * 1024;

	FString Utf8BytesToFString(const ANSICHAR* Data, int32 Len)
	{
		if (Data == nullptr || Len <= 0)
		{
			return FString();
		}
		FUTF8ToTCHAR Conv(Data, Len);
		return FString(Conv.Length(), Conv.Get());
	}

	bool ReadNativeJsonStringLocked(FArcanePoweredModule::FnGetStr Fn, FString& OutJson, FArcaneError& OutError, int32* OutRc = nullptr)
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
		while (Rc == ArcaneErrBufferTooSmall && Buffer.Num() < MaxDynamicBufferSize)
		{
			Buffer.SetNumZeroed(FMath::Min(Buffer.Num() * 2, MaxDynamicBufferSize));
			Rc = Fn(Buffer.GetData(), static_cast<size_t>(Buffer.Num()));
		}

		if (OutRc != nullptr)
		{
			*OutRc = Rc;
		}

		if (Rc >= 0)
		{
			OutJson = Utf8BytesToFString(Buffer.GetData(), FMath::Min(Rc, Buffer.Num()));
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

	FArcaneError ParseErrorObject(const TSharedPtr<FJsonObject>& Obj)
	{
		FArcaneError Err;
		Obj->TryGetStringField(TEXT("code"), Err.CodeName);
		Err.Code = FArcaneError::ParseCode(Err.CodeName);
		Obj->TryGetStringField(TEXT("message"), Err.Message);
		Obj->TryGetStringField(TEXT("hint"), Err.Hint);
		Obj->TryGetBoolField(TEXT("retryable"), Err.bRetryable);
		return Err;
	}

	FArcaneError ReadLastNativeErrorLocked(const FArcanePoweredModule& Mod)
	{
		FString RawJson;
		FArcaneError Dummy;
		if (!ReadNativeJsonStringLocked(Mod.ArcaneLastErrorJson, RawJson, Dummy))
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

		return ParseErrorObject(Obj);
	}

	FArcaneError MakeInvalidArgumentError(const FString& Message)
	{
		FArcaneError Err;
		Err.Code = EArcaneErrorCode::InvalidArgument;
		Err.CodeName = TEXT("invalid_argument");
		Err.Message = Message;
		return Err;
	}

	bool ReadSaveBytesInternal(const FString& Slot, TArray<uint8>& OutData, bool& bOutFound, FArcaneError& OutError)
	{
		OutData.Reset();
		bOutFound = false;
		if (!FArcanePoweredModule::IsAvailable())
		{
			OutError.Code = EArcaneErrorCode::PluginMissing;
			OutError.CodeName = TEXT("plugin_missing");
			OutError.Message = TEXT("Arcane SDK native library is not loaded.");
			return false;
		}

		bool bOk = false;
		const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
		{
			FTCHARToUTF8 SlotUtf8(*Slot);
			TArray<uint8> Buffer;
			Buffer.SetNumUninitialized(64 * 1024);
			size_t Required = 0;

			int32 Rc = Mod.ArcaneSavesRead(SlotUtf8.Get(), Buffer.GetData(), static_cast<size_t>(Buffer.Num()), &Required);
			if (Rc == ArcaneErrBufferTooSmall)
			{
				if (Required == 0 || Required > MaxSaveSlotBytes)
				{
					OutError.Code = EArcaneErrorCode::SlotTooLarge;
					OutError.CodeName = TEXT("slot_too_large");
					OutError.Message = FString::Printf(TEXT("Save slot '%s' reported an invalid size (%llu bytes)."), *Slot, static_cast<unsigned long long>(Required));
					return;
				}
				Buffer.SetNumUninitialized(static_cast<int32>(Required));
				Rc = Mod.ArcaneSavesRead(SlotUtf8.Get(), Buffer.GetData(), static_cast<size_t>(Buffer.Num()), &Required);
			}

			if (Rc >= 0 && Rc <= Buffer.Num())
			{
				Buffer.SetNum(Rc, false);
				OutData = MoveTemp(Buffer);
				bOutFound = true;
				OutError = FArcaneError::Ok();
				bOk = true;
				return;
			}

			if (Rc == ArcaneErrNotFound)
			{
				bOutFound = false;
				OutError = FArcaneError::Ok();
				bOk = true;
				return;
			}

			OutError = ReadLastNativeErrorLocked(Mod);
			if (!OutError.IsError())
			{
				OutError.Code = EArcaneErrorCode::Unknown;
				OutError.CodeName = TEXT("unknown");
				OutError.Message = FString::Printf(TEXT("Reading save slot '%s' failed (code %d)."), *Slot, Rc);
			}
		});
		if (!bRan)
		{
			OutError.Code = EArcaneErrorCode::PluginMissing;
			OutError.CodeName = TEXT("plugin_missing");
			OutError.Message = TEXT("Arcane SDK native library is not loaded.");
			return false;
		}
		return bOk;
	}

	bool WriteSaveBytesInternal(const FString& Slot, const TArray<uint8>& Data, FArcaneError& OutError)
	{
		if (!FArcanePoweredModule::IsAvailable())
		{
			OutError.Code = EArcaneErrorCode::PluginMissing;
			OutError.CodeName = TEXT("plugin_missing");
			OutError.Message = TEXT("Arcane SDK native library is not loaded.");
			return false;
		}

		bool bOk = false;
		const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
		{
			ANSICHAR ErrBuf[1024] = {0};
			const int32 Rc = Mod.ArcaneSavesWrite(
				TCHAR_TO_UTF8(*Slot),
				Data.Num() > 0 ? Data.GetData() : nullptr,
				static_cast<size_t>(Data.Num()),
				ErrBuf,
				sizeof(ErrBuf));
			if (Rc == ArcaneOk)
			{
				OutError = FArcaneError::Ok();
				bOk = true;
				return;
			}
			OutError = ReadLastNativeErrorLocked(Mod);
		});
		if (!bRan)
		{
			OutError.Code = EArcaneErrorCode::PluginMissing;
			OutError.CodeName = TEXT("plugin_missing");
			OutError.Message = TEXT("Arcane SDK native library is not loaded.");
			return false;
		}
		return bOk;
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
	const bool bStarted = bDrmFreeDeclared.load() ? TryInitializeDrmFree(InitError) : TryInitialize(InitError);
	if (!bStarted)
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
		FArcanePoweredModule::Get().WithNativeReadLock([](const FArcanePoweredModule& Mod)
		{
			if (Mod.ArcaneIsInitialized != nullptr && Mod.ArcaneIsInitialized() == 1 && Mod.ArcaneShutdown != nullptr)
			{
				Mod.ArcaneShutdown();
			}
		});
	}

	Super::Deinitialize();
}

bool UArcaneSubsystem::HandleTick(float DeltaTime)
{
	if (!FArcanePoweredModule::IsAvailable())
	{
		return true;
	}

	bool bReady = false;
	FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		if (Mod.ArcaneIsInitialized != nullptr && Mod.ArcaneIsInitialized() == 1)
		{
			Mod.ArcaneFrame();
			bReady = true;
		}
	});
	if (!bReady)
	{
		return true;
	}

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
	if (!FArcanePoweredModule::IsAvailable())
	{
		return MakePluginMissingError();
	}

	FArcaneError Err;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		Err = ReadLastNativeErrorLocked(Mod);
	});
	return bRan ? Err : MakePluginMissingError();
}

bool UArcaneSubsystem::TryInitialize(FArcaneError& OutError)
{
	if (!FArcanePoweredModule::IsAvailable())
	{
		OutError = MakePluginMissingError();
		return false;
	}

	bool bOk = false;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		ANSICHAR ErrBuf[1024] = {0};
		const int32 Rc = Mod.ArcaneInit(ErrBuf, sizeof(ErrBuf));
		if (Rc == ArcaneOk)
		{
			OutError = FArcaneError::Ok();
			bOk = true;
			return;
		}
		OutError = ReadLastNativeErrorLocked(Mod);
	});
	if (!bRan)
	{
		OutError = MakePluginMissingError();
		return false;
	}
	return bOk;
}

bool UArcaneSubsystem::TryInitializeDrmFree(FArcaneError& OutError)
{
	if (!FArcanePoweredModule::IsAvailable())
	{
		OutError = MakePluginMissingError();
		return false;
	}

	bool bOk = false;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		ANSICHAR ErrBuf[1024] = {0};
		const int32 Rc = Mod.ArcaneInitDrmFree(ErrBuf, sizeof(ErrBuf));
		if (Rc == ArcaneOk)
		{
			OutError = FArcaneError::Ok();
			bOk = true;
			return;
		}
		OutError = ReadLastNativeErrorLocked(Mod);
	});
	if (!bRan)
	{
		OutError = MakePluginMissingError();
		return false;
	}
	return bOk;
}

void UArcaneSubsystem::DeclareDrmFree()
{
	bDrmFreeDeclared.store(true);
}

FArcaneError UArcaneSubsystem::GetDisconnectedReason() const
{
	if (!FArcanePoweredModule::IsAvailable())
	{
		return MakePluginMissingError();
	}
	FArcaneError Err = FArcaneError::Ok();
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		const auto SetNotInitialized = [&Err]()
		{
			Err.Code = EArcaneErrorCode::NotInitialized;
			Err.CodeName = TEXT("not_initialized");
			Err.Message = TEXT("The Arcane SDK client is not initialised.");
		};
		if (Mod.ArcaneIsInitialized() != 1)
		{
			SetNotInitialized();
			return;
		}
		FString RawJson;
		FArcaneError Ignored;
		int32 Rc = ArcaneOk;
		if (ReadNativeJsonStringLocked(Mod.ArcaneDisconnectedReasonJson, RawJson, Ignored, &Rc))
		{
			TSharedPtr<FJsonObject> Obj;
			if (ParseJsonObject(RawJson, Obj))
			{
				Err = ParseErrorObject(Obj);
				return;
			}
			Err.Code = EArcaneErrorCode::Unknown;
			Err.CodeName = TEXT("unknown");
			Err.Message = RawJson;
		}
		else if (Rc == ArcaneErrNotInitialized)
		{
			SetNotInitialized();
		}
		else if (Rc != ArcaneErrUnavailable)
		{
			Err.Code = EArcaneErrorCode::Unknown;
			Err.CodeName = TEXT("unknown");
			Err.Message = FString::Printf(TEXT("Reading the disconnected reason failed (code %d)."), Rc);
		}
	});
	return bRan ? Err : MakePluginMissingError();
}

bool UArcaneSubsystem::IsNativeLoaded() const
{
	return FArcanePoweredModule::IsAvailable() && FArcanePoweredModule::Get().IsNativeLibraryLoaded();
}

bool UArcaneSubsystem::IsInitialized() const
{
	if (!FArcanePoweredModule::IsAvailable())
	{
		return false;
	}
	bool bInit = false;
	FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		bInit = Mod.ArcaneIsInitialized != nullptr && Mod.ArcaneIsInitialized() == 1;
	});
	return bInit;
}

bool UArcaneSubsystem::IsOwned() const
{
	return GetOwnershipStatus() == EArcaneOwnershipStatus::Owned;
}

EArcaneOwnershipStatus UArcaneSubsystem::GetOwnershipStatus() const
{
	if (!FArcanePoweredModule::IsAvailable())
	{
		return EArcaneOwnershipStatus::Unknown;
	}
	int32 Rc = -1;
	FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		if (Mod.ArcaneIsInitialized != nullptr && Mod.ArcaneIsInitialized() == 1)
		{
			Rc = Mod.ArcaneOwnership();
		}
	});
	if (Rc == 0) return EArcaneOwnershipStatus::Owned;
	if (Rc == 1) return EArcaneOwnershipStatus::DrmDisabled;
	return EArcaneOwnershipStatus::Unknown;
}

FString UArcaneSubsystem::GetUserId() const
{
	if (!FArcanePoweredModule::IsAvailable()) return FString();
	FString Result;
	FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		if (Mod.ArcaneIsInitialized != nullptr && Mod.ArcaneIsInitialized() == 1)
		{
			ANSICHAR Buf[257] = {0};
			const int32 Len = Mod.ArcaneUserId(Buf, sizeof(Buf));
			if (Len >= 0)
			{
				Result = Utf8BytesToFString(Buf, FMath::Min(Len, static_cast<int32>(sizeof(Buf))));
			}
		}
	});
	return Result;
}

FString UArcaneSubsystem::GetGameId() const
{
	if (!FArcanePoweredModule::IsAvailable()) return FString();
	FString Result;
	FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		if (Mod.ArcaneIsInitialized != nullptr && Mod.ArcaneIsInitialized() == 1)
		{
			ANSICHAR Buf[257] = {0};
			const int32 Len = Mod.ArcaneGameId(Buf, sizeof(Buf));
			if (Len >= 0)
			{
				Result = Utf8BytesToFString(Buf, FMath::Min(Len, static_cast<int32>(sizeof(Buf))));
			}
		}
	});
	return Result;
}

FArcaneError UArcaneSubsystem::GetLastError() const
{
	return ReadLastNativeError();
}

void UArcaneSubsystem::SetGraphics(const FString& Resolution, const FString& Preset)
{
	if (!FArcanePoweredModule::IsAvailable()) return;
	FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		if (Mod.ArcaneIsInitialized != nullptr && Mod.ArcaneIsInitialized() == 1)
		{
			Mod.ArcaneSetGraphics(TCHAR_TO_UTF8(*Resolution), TCHAR_TO_UTF8(*Preset));
		}
	});
}

bool UArcaneSubsystem::ListAchievementsNative(TArray<FArcaneAchievement>& OutAchievements, FArcaneError& OutError)
{
	OutAchievements.Reset();
	if (!FArcanePoweredModule::IsAvailable()) { OutError = MakePluginMissingError(); return false; }

	FString JsonStr;
	bool bGot = false;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		if (!ReadNativeJsonStringLocked(Mod.ArcaneAchievementsJson, JsonStr, OutError))
		{
			OutError = ReadLastNativeErrorLocked(Mod);
			return;
		}
		bGot = true;
	});
	if (!bRan) { OutError = MakePluginMissingError(); return false; }
	if (!bGot) return false;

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

bool UArcaneSubsystem::ListAchievements(TArray<FArcaneAchievement>& OutAchievements, FArcaneError& OutError)
{
	return ListAchievementsNative(OutAchievements, OutError);
}

bool UArcaneSubsystem::UnlockAchievementNative(const FString& Key, FArcaneError& OutError)
{
	if (!FArcanePoweredModule::IsAvailable()) { OutError = MakePluginMissingError(); return false; }

	bool bOk = false;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		ANSICHAR ErrBuf[1024] = {0};
		if (Mod.ArcaneAchievementUnlock(TCHAR_TO_UTF8(*Key), ErrBuf, sizeof(ErrBuf)) == ArcaneOk)
		{
			OutError = FArcaneError::Ok();
			bOk = true;
			return;
		}
		OutError = ReadLastNativeErrorLocked(Mod);
	});
	if (!bRan) { OutError = MakePluginMissingError(); return false; }
	return bOk;
}

bool UArcaneSubsystem::UnlockAchievement(const FString& Key, FArcaneError& OutError)
{
	return UnlockAchievementNative(Key, OutError);
}

bool UArcaneSubsystem::IsAchievementUnlocked(const FString& Key) const
{
	if (!FArcanePoweredModule::IsAvailable()) return false;
	bool bUnlocked = false;
	FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		if (Mod.ArcaneIsInitialized != nullptr && Mod.ArcaneIsInitialized() == 1)
		{
			bUnlocked = Mod.ArcaneAchievementIsUnlocked(TCHAR_TO_UTF8(*Key)) == 1;
		}
	});
	return bUnlocked;
}

bool UArcaneSubsystem::ListSavesNative(TArray<FArcaneSaveSlot>& OutSlots, FArcaneError& OutError)
{
	OutSlots.Reset();
	if (!FArcanePoweredModule::IsAvailable()) { OutError = MakePluginMissingError(); return false; }

	FString JsonStr;
	bool bGot = false;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		if (!ReadNativeJsonStringLocked(Mod.ArcaneSavesListJson, JsonStr, OutError))
		{
			OutError = ReadLastNativeErrorLocked(Mod);
			return;
		}
		bGot = true;
	});
	if (!bRan) { OutError = MakePluginMissingError(); return false; }
	if (!bGot) return false;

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

bool UArcaneSubsystem::ListSaves(TArray<FArcaneSaveSlot>& OutSlots, FArcaneError& OutError)
{
	return ListSavesNative(OutSlots, OutError);
}

bool UArcaneSubsystem::ReadSave(const FString& Slot, TArray<uint8>& OutData, bool& bOutFound, FArcaneError& OutError)
{
	return ReadSaveBytesInternal(Slot, OutData, bOutFound, OutError);
}

bool UArcaneSubsystem::ReadSaveStringNative(const FString& Slot, FString& OutText, bool& bOutFound, FArcaneError& OutError)
{
	OutText.Reset();
	TArray<uint8> Bytes;
	if (!ReadSaveBytesInternal(Slot, Bytes, bOutFound, OutError))
	{
		return false;
	}
	if (bOutFound && Bytes.Num() > 0)
	{
		FUTF8ToTCHAR Conv(reinterpret_cast<const ANSICHAR*>(Bytes.GetData()), Bytes.Num());
		OutText = FString(Conv.Length(), Conv.Get());
	}
	return true;
}

bool UArcaneSubsystem::ReadSaveString(const FString& Slot, FString& OutText, bool& bOutFound, FArcaneError& OutError)
{
	return ReadSaveStringNative(Slot, OutText, bOutFound, OutError);
}

bool UArcaneSubsystem::WriteSave(const FString& Slot, const TArray<uint8>& Data, FArcaneError& OutError)
{
	return WriteSaveBytesInternal(Slot, Data, OutError);
}

bool UArcaneSubsystem::WriteSaveStringNative(const FString& Slot, const FString& Text, FArcaneError& OutError)
{
	FTCHARToUTF8 Utf8(*Text);
	TArray<uint8> Bytes;
	if (Utf8.Length() > 0)
	{
		Bytes.Append(reinterpret_cast<const uint8*>(Utf8.Get()), Utf8.Length());
	}
	return WriteSaveBytesInternal(Slot, Bytes, OutError);
}

bool UArcaneSubsystem::WriteSaveString(const FString& Slot, const FString& Text, FArcaneError& OutError)
{
	return WriteSaveStringNative(Slot, Text, OutError);
}

bool UArcaneSubsystem::DeleteSave(const FString& Slot, FArcaneError& OutError)
{
	if (!FArcanePoweredModule::IsAvailable()) { OutError = MakePluginMissingError(); return false; }
	bool bOk = false;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		ANSICHAR ErrBuf[1024] = {0};
		if (Mod.ArcaneSavesDelete(TCHAR_TO_UTF8(*Slot), ErrBuf, sizeof(ErrBuf)) == ArcaneOk)
		{
			OutError = FArcaneError::Ok();
			bOk = true;
			return;
		}
		OutError = ReadLastNativeErrorLocked(Mod);
	});
	if (!bRan) { OutError = MakePluginMissingError(); return false; }
	return bOk;
}

bool UArcaneSubsystem::GetSaveStatus(FArcaneSaveStatus& OutStatus, FArcaneError& OutError)
{
	OutStatus = FArcaneSaveStatus();
	if (!FArcanePoweredModule::IsAvailable()) { OutError = MakePluginMissingError(); return false; }

	FString JsonStr;
	bool bGot = false;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		if (!ReadNativeJsonStringLocked(Mod.ArcaneSavesStatusJson, JsonStr, OutError))
		{
			OutError = ReadLastNativeErrorLocked(Mod);
			return;
		}
		bGot = true;
	});
	if (!bRan) { OutError = MakePluginMissingError(); return false; }
	if (!bGot) return false;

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
	if (!FArcanePoweredModule::IsAvailable()) { OutError = MakePluginMissingError(); return false; }
	bool bOk = false;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		ANSICHAR ErrBuf[1024] = {0};
		if (Mod.ArcaneSavesFlush(ErrBuf, sizeof(ErrBuf)) == ArcaneOk)
		{
			OutError = FArcaneError::Ok();
			bOk = true;
			return;
		}
		OutError = ReadLastNativeErrorLocked(Mod);
	});
	if (!bRan) { OutError = MakePluginMissingError(); return false; }
	return bOk;
}

bool UArcaneSubsystem::ListFriendsNative(TArray<FArcaneFriend>& OutFriends, FArcaneError& OutError)
{
	OutFriends.Reset();
	if (!FArcanePoweredModule::IsAvailable()) { OutError = MakePluginMissingError(); return false; }

	FString JsonStr;
	bool bGot = false;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		if (!ReadNativeJsonStringLocked(Mod.ArcaneFriendsJson, JsonStr, OutError))
		{
			OutError = ReadLastNativeErrorLocked(Mod);
			return;
		}
		bGot = true;
	});
	if (!bRan) { OutError = MakePluginMissingError(); return false; }
	if (!bGot) return false;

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

bool UArcaneSubsystem::ListFriends(TArray<FArcaneFriend>& OutFriends, FArcaneError& OutError)
{
	return ListFriendsNative(OutFriends, OutError);
}

bool UArcaneSubsystem::SendFriendRequest(const FString& UserId, FArcaneError& OutError)
{
	if (!FArcanePoweredModule::IsAvailable()) { OutError = MakePluginMissingError(); return false; }
	bool bOk = false;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		ANSICHAR ErrBuf[1024] = {0};
		if (Mod.ArcaneFriendRequest(TCHAR_TO_UTF8(*UserId), ErrBuf, sizeof(ErrBuf)) == ArcaneOk)
		{
			OutError = FArcaneError::Ok();
			bOk = true;
			return;
		}
		OutError = ReadLastNativeErrorLocked(Mod);
	});
	if (!bRan) { OutError = MakePluginMissingError(); return false; }
	return bOk;
}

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

bool UArcaneSubsystem::CreateLobbyNative(int32 MaxPlayers, EArcaneLobbyVisibility Visibility, const FString& PayloadBase64, FArcaneLobby& OutLobby, FArcaneError& OutError)
{
	if (!FArcanePoweredModule::IsAvailable()) { OutError = MakePluginMissingError(); return false; }

	FString JsonStr;
	bool bGot = false;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		TArray<ANSICHAR> Buf;
		Buf.SetNumZeroed(LobbySingleShotBufferSize);
		FTCHARToUTF8 PayloadUtf8(*PayloadBase64);
		const char* PayloadPtr = PayloadBase64.IsEmpty() ? nullptr : PayloadUtf8.Get();
		const int32 Rc = Mod.ArcaneLobbyCreate(
			static_cast<uint8>(FMath::Clamp(MaxPlayers, 2, 255)),
			static_cast<int32>(Visibility),
			PayloadPtr,
			Buf.GetData(),
			static_cast<size_t>(Buf.Num()));
		if (Rc >= 0)
		{
			JsonStr = Utf8BytesToFString(Buf.GetData(), FMath::Min(Rc, Buf.Num()));
			bGot = true;
			return;
		}
		OutError = ReadLastNativeErrorLocked(Mod);
	});
	if (!bRan) { OutError = MakePluginMissingError(); return false; }
	if (bGot && ParseLobbyJson(JsonStr, OutLobby))
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	return false;
}

bool UArcaneSubsystem::CreateLobby(int32 MaxPlayers, EArcaneLobbyVisibility Visibility, const FString& PayloadBase64, FArcaneLobby& OutLobby, FArcaneError& OutError)
{
	return CreateLobbyNative(MaxPlayers, Visibility, PayloadBase64, OutLobby, OutError);
}

bool UArcaneSubsystem::CreateLobbyWithHostLeave(int32 MaxPlayers, EArcaneLobbyVisibility Visibility, EArcaneHostLeave HostLeave, const FString& PayloadBase64, FArcaneLobby& OutLobby, FArcaneError& OutError)
{
	if (!FArcanePoweredModule::IsAvailable()) { OutError = MakePluginMissingError(); return false; }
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

	FString JsonStr;
	bool bGot = false;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		TArray<ANSICHAR> Buf;
		Buf.SetNumZeroed(LobbySingleShotBufferSize);
		const int32 Rc = Mod.ArcaneLobbyCreateJson(
			TCHAR_TO_UTF8(*OptionsJson),
			Buf.GetData(),
			static_cast<size_t>(Buf.Num()));
		if (Rc >= 0)
		{
			JsonStr = Utf8BytesToFString(Buf.GetData(), FMath::Min(Rc, Buf.Num()));
			bGot = true;
			return;
		}
		OutError = ReadLastNativeErrorLocked(Mod);
	});
	if (!bRan) { OutError = MakePluginMissingError(); return false; }
	if (bGot && ParseLobbyJson(JsonStr, OutLobby))
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	return false;
}

bool UArcaneSubsystem::JoinLobbyByCodeNative(const FString& JoinCode, const FString& PayloadBase64, FArcaneLobby& OutLobby, FArcaneError& OutError)
{
	if (!FArcanePoweredModule::IsAvailable()) { OutError = MakePluginMissingError(); return false; }

	FString JsonStr;
	bool bGot = false;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		TArray<ANSICHAR> Buf;
		Buf.SetNumZeroed(LobbySingleShotBufferSize);
		FTCHARToUTF8 PayloadUtf8(*PayloadBase64);
		const char* PayloadPtr = PayloadBase64.IsEmpty() ? nullptr : PayloadUtf8.Get();
		const int32 Rc = Mod.ArcaneLobbyJoinCode(
			TCHAR_TO_UTF8(*JoinCode),
			PayloadPtr,
			Buf.GetData(),
			static_cast<size_t>(Buf.Num()));
		if (Rc >= 0)
		{
			JsonStr = Utf8BytesToFString(Buf.GetData(), FMath::Min(Rc, Buf.Num()));
			bGot = true;
			return;
		}
		OutError = ReadLastNativeErrorLocked(Mod);
	});
	if (!bRan) { OutError = MakePluginMissingError(); return false; }
	if (bGot && ParseLobbyJson(JsonStr, OutLobby))
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	return false;
}

bool UArcaneSubsystem::JoinLobbyByCode(const FString& JoinCode, const FString& PayloadBase64, FArcaneLobby& OutLobby, FArcaneError& OutError)
{
	return JoinLobbyByCodeNative(JoinCode, PayloadBase64, OutLobby, OutError);
}

bool UArcaneSubsystem::JoinLobby(const FString& LobbyId, const FString& PayloadBase64, FArcaneLobby& OutLobby, FArcaneError& OutError)
{
	if (!FArcanePoweredModule::IsAvailable()) { OutError = MakePluginMissingError(); return false; }

	FString JsonStr;
	bool bGot = false;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		TArray<ANSICHAR> Buf;
		Buf.SetNumZeroed(LobbySingleShotBufferSize);
		FTCHARToUTF8 PayloadUtf8(*PayloadBase64);
		const char* PayloadPtr = PayloadBase64.IsEmpty() ? nullptr : PayloadUtf8.Get();
		const int32 Rc = Mod.ArcaneLobbyJoin(
			TCHAR_TO_UTF8(*LobbyId),
			PayloadPtr,
			Buf.GetData(),
			static_cast<size_t>(Buf.Num()));
		if (Rc >= 0)
		{
			JsonStr = Utf8BytesToFString(Buf.GetData(), FMath::Min(Rc, Buf.Num()));
			bGot = true;
			return;
		}
		OutError = ReadLastNativeErrorLocked(Mod);
	});
	if (!bRan) { OutError = MakePluginMissingError(); return false; }
	if (bGot && ParseLobbyJson(JsonStr, OutLobby))
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	return false;
}

bool UArcaneSubsystem::GetLobby(const FString& LobbyId, FArcaneLobby& OutLobby, FArcaneError& OutError)
{
	if (!FArcanePoweredModule::IsAvailable()) { OutError = MakePluginMissingError(); return false; }

	FString JsonStr;
	bool bGot = false;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		FTCHARToUTF8 LobbyIdUtf8(*LobbyId);
		TArray<ANSICHAR> Buf;
		Buf.SetNumZeroed(LobbyGetInitialBufferSize);
		int32 Rc = Mod.ArcaneLobbyGet(
			LobbyIdUtf8.Get(),
			Buf.GetData(),
			static_cast<size_t>(Buf.Num()));
		while (Rc == ArcaneErrBufferTooSmall && Buf.Num() < MaxDynamicBufferSize)
		{
			Buf.SetNumZeroed(FMath::Min(Buf.Num() * 2, MaxDynamicBufferSize));
			Rc = Mod.ArcaneLobbyGet(
				LobbyIdUtf8.Get(),
				Buf.GetData(),
				static_cast<size_t>(Buf.Num()));
		}
		if (Rc >= 0)
		{
			JsonStr = Utf8BytesToFString(Buf.GetData(), FMath::Min(Rc, Buf.Num()));
			bGot = true;
			return;
		}
		OutError = ReadLastNativeErrorLocked(Mod);
	});
	if (!bRan) { OutError = MakePluginMissingError(); return false; }
	if (bGot && ParseLobbyJson(JsonStr, OutLobby))
	{
		OutError = FArcaneError::Ok();
		return true;
	}
	return false;
}

bool UArcaneSubsystem::InviteToLobby(const FString& LobbyId, const FString& UserId, FArcaneError& OutError)
{
	if (!FArcanePoweredModule::IsAvailable()) { OutError = MakePluginMissingError(); return false; }
	bool bOk = false;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		ANSICHAR ErrBuf[1024] = {0};
		if (Mod.ArcaneLobbyInvite(TCHAR_TO_UTF8(*LobbyId), TCHAR_TO_UTF8(*UserId), ErrBuf, sizeof(ErrBuf)) == ArcaneOk)
		{
			OutError = FArcaneError::Ok();
			bOk = true;
			return;
		}
		OutError = ReadLastNativeErrorLocked(Mod);
	});
	if (!bRan) { OutError = MakePluginMissingError(); return false; }
	return bOk;
}

bool UArcaneSubsystem::LeaveLobby(const FString& LobbyId, FArcaneError& OutError)
{
	if (!FArcanePoweredModule::IsAvailable()) { OutError = MakePluginMissingError(); return false; }
	bool bOk = false;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		ANSICHAR ErrBuf[1024] = {0};
		if (Mod.ArcaneLobbyLeave(TCHAR_TO_UTF8(*LobbyId), ErrBuf, sizeof(ErrBuf)) == ArcaneOk)
		{
			OutError = FArcaneError::Ok();
			bOk = true;
			return;
		}
		OutError = ReadLastNativeErrorLocked(Mod);
	});
	if (!bRan) { OutError = MakePluginMissingError(); return false; }
	return bOk;
}

bool UArcaneSubsystem::CloseLobby(const FString& LobbyId, FArcaneError& OutError)
{
	if (!FArcanePoweredModule::IsAvailable()) { OutError = MakePluginMissingError(); return false; }
	bool bOk = false;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		ANSICHAR ErrBuf[1024] = {0};
		if (Mod.ArcaneLobbyClose(TCHAR_TO_UTF8(*LobbyId), ErrBuf, sizeof(ErrBuf)) == ArcaneOk)
		{
			OutError = FArcaneError::Ok();
			bOk = true;
			return;
		}
		OutError = ReadLastNativeErrorLocked(Mod);
	});
	if (!bRan) { OutError = MakePluginMissingError(); return false; }
	return bOk;
}

FString UArcaneSubsystem::GetLaunchJoinCode() const
{
	if (!FArcanePoweredModule::IsAvailable()) return FString();
	FString Result;
	FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		if (Mod.ArcaneIsInitialized != nullptr && Mod.ArcaneIsInitialized() == 1)
		{
			ANSICHAR Buf[32] = {0};
			const int32 Len = Mod.ArcaneLaunchJoinCode(Buf, sizeof(Buf));
			if (Len >= 0)
			{
				Result = Utf8BytesToFString(Buf, FMath::Min(Len, static_cast<int32>(sizeof(Buf))));
			}
		}
	});
	return Result;
}

void UArcaneSubsystem::PumpLobbyEvents()
{
	if (!OnLobbyEvent.IsBound() || !FArcanePoweredModule::IsAvailable()) return;

	FString JsonStr;
	FArcaneError Err;
	bool bGot = false;
	FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		bGot = ReadNativeJsonStringLocked(Mod.ArcaneLobbyEventsJson, JsonStr, Err);
	});
	if (!bGot)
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

static std::atomic<uint32> GNetGeneration{0};

bool UArcaneSubsystem::OpenNet(const FString& LobbyId, bool bAllowRelay, FArcaneError& OutError)
{
	if (!FArcanePoweredModule::IsAvailable()) { OutError = MakePluginMissingError(); return false; }
	bool bOk = false;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		ANSICHAR ErrBuf[1024] = {0};
		if (Mod.ArcaneNetOpen(TCHAR_TO_UTF8(*LobbyId), bAllowRelay ? 1 : 0, ErrBuf, sizeof(ErrBuf)) == ArcaneOk)
		{
			++GNetGeneration;
			OutError = FArcaneError::Ok();
			bOk = true;
			return;
		}
		OutError = ReadLastNativeErrorLocked(Mod);
	});
	if (!bRan) { OutError = MakePluginMissingError(); return false; }
	return bOk;
}

bool UArcaneSubsystem::SendNetMessage(int32 Peer, EArcaneNetChannel Channel, const TArray<uint8>& Data, FArcaneError& OutError)
{
	if (Peer < 0 || Peer > 0xFFFF)
	{
		OutError = MakeInvalidArgumentError(TEXT("Peer id must be between 0 and 65535."));
		return false;
	}
	if (!FArcanePoweredModule::IsAvailable()) { OutError = MakePluginMissingError(); return false; }
	bool bOk = false;
	const bool bRan = FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		ANSICHAR ErrBuf[1024] = {0};
		const int32 Rc = Mod.ArcaneNetSend(
			static_cast<uint16>(Peer),
			static_cast<int32>(Channel),
			Data.Num() > 0 ? Data.GetData() : nullptr,
			static_cast<size_t>(Data.Num()),
			ErrBuf,
			sizeof(ErrBuf));
		if (Rc == ArcaneOk)
		{
			OutError = FArcaneError::Ok();
			bOk = true;
			return;
		}
		OutError = ReadLastNativeErrorLocked(Mod);
	});
	if (!bRan) { OutError = MakePluginMissingError(); return false; }
	return bOk;
}

void UArcaneSubsystem::CloseNet()
{
	if (FArcanePoweredModule::IsAvailable())
	{
		FArcanePoweredModule::Get().WithNativeReadLock([](const FArcanePoweredModule& Mod)
		{
			++GNetGeneration;
			Mod.ArcaneNetClose();
		});
	}
}

bool UArcaneSubsystem::IsNetOpen() const
{
	if (!FArcanePoweredModule::IsAvailable()) return false;
	bool bOpen = false;
	FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		bOpen = Mod.ArcaneIsInitialized != nullptr && Mod.ArcaneIsInitialized() == 1 && Mod.ArcaneNetIsOpen() == 1;
	});
	return bOpen;
}

void UArcaneSubsystem::PumpNetMessages()
{
	if (!OnNetMessage.IsBound() || !FArcanePoweredModule::IsAvailable()) return;

	TArray<FArcaneNetMessage> Messages;
	const uint32 Generation = GNetGeneration.load();
	FArcanePoweredModule::Get().WithNativeReadLock([&](const FArcanePoweredModule& Mod)
	{
		if (Mod.ArcaneIsInitialized == nullptr || Mod.ArcaneIsInitialized() != 1 || Mod.ArcaneNetIsOpen() != 1)
		{
			return;
		}

		TArray<uint8> Buf;
		Buf.SetNumUninitialized(65536);
		for (int32 Count = 0; Count < 64; ++Count)
		{
			uint16 Peer = 0;
			int32 Channel = 0;
			const int32 Len = Mod.ArcaneNetReceive(&Peer, &Channel, Buf.GetData(), static_cast<size_t>(Buf.Num()));
			if (Len < 0 || Len > Buf.Num())
			{
				break;
			}
			FArcaneNetMessage Msg;
			Msg.Peer = static_cast<int32>(Peer);
			Msg.Channel = Channel == 1 ? EArcaneNetChannel::Unreliable : EArcaneNetChannel::Reliable;
			if (Len > 0)
			{
				Msg.Data.Append(Buf.GetData(), Len);
			}
			Messages.Add(MoveTemp(Msg));
		}
	});

	for (const FArcaneNetMessage& Msg : Messages)
	{
		if (GNetGeneration.load() != Generation)
		{
			break;
		}
		OnNetMessage.Broadcast(Msg);
	}
}
