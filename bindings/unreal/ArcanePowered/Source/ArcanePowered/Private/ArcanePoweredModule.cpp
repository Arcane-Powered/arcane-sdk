// SPDX-License-Identifier: MIT OR Apache-2.0
#include "ArcanePoweredModule.h"

#include "HAL/PlatformProcess.h"
#include "Interfaces/IPluginManager.h"
#include "Misc/Paths.h"

DEFINE_LOG_CATEGORY(LogArcanePowered);

#define ARCANE_LOAD_SYMBOL(Field, Name)                                                 \
	do                                                                                  \
	{                                                                                   \
		Field = reinterpret_cast<decltype(Field)>(                                      \
			FPlatformProcess::GetDllExport(NativeDllHandle, TEXT(Name)));               \
		if (Field == nullptr)                                                           \
		{                                                                               \
			UE_LOG(LogArcanePowered, Error, TEXT("Missing Arcane SDK export: %s"), TEXT(Name)); \
			return false;                                                               \
		}                                                                               \
	} while (0)

void FArcanePoweredModule::StartupModule()
{
	bShuttingDown.Store(false);
	const FString LibraryPath = ResolveNativeLibraryPath();
	if (LibraryPath.IsEmpty() || !FPaths::FileExists(LibraryPath))
	{
		UE_LOG(
			LogArcanePowered,
			Warning,
			TEXT("Arcane SDK native library not found at '%s'. Run bindings/unreal/build-plugins.sh or download a release archive."),
			*LibraryPath);
		return;
	}

	FRWScopeLock Lock(NativeLock, SLT_Write);
	NativeDllHandle = FPlatformProcess::GetDllHandle(*LibraryPath);
	if (NativeDllHandle == nullptr)
	{
		UE_LOG(LogArcanePowered, Error, TEXT("Failed to load Arcane SDK native library from '%s'."), *LibraryPath);
		return;
	}

	bSymbolsLoaded = LoadSymbols();
	if (!bSymbolsLoaded)
	{
		ClearSymbols();
		FPlatformProcess::FreeDllHandle(NativeDllHandle);
		NativeDllHandle = nullptr;
		return;
	}

	UE_LOG(LogArcanePowered, Log, TEXT("Loaded Arcane SDK native library from '%s'."), *LibraryPath);
}

void FArcanePoweredModule::ShutdownModule()
{
	bShuttingDown.Store(true);
	FRWScopeLock Lock(NativeLock, SLT_Write);
	if (NativeDllHandle != nullptr)
	{
		if (bSymbolsLoaded && ArcaneIsInitialized != nullptr && ArcaneIsInitialized() == 1 && ArcaneShutdown != nullptr)
		{
			ArcaneShutdown();
		}
		ClearSymbols();
		FPlatformProcess::FreeDllHandle(NativeDllHandle);
		NativeDllHandle = nullptr;
		bSymbolsLoaded = false;
	}
}

void FArcanePoweredModule::ClearSymbols()
{
	ArcaneInit = nullptr;
	ArcaneInitDrmFree = nullptr;
	ArcaneDisconnectedReasonJson = nullptr;
	ArcaneIsInitialized = nullptr;
	ArcaneShutdown = nullptr;
	ArcaneRefresh = nullptr;
	ArcaneFrame = nullptr;
	ArcaneSetGraphics = nullptr;
	ArcaneOwnership = nullptr;
	ArcaneUserId = nullptr;
	ArcaneGameId = nullptr;
	ArcaneDeviceHash = nullptr;
	ArcaneSessionJson = nullptr;
	ArcaneLastErrorJson = nullptr;
	ArcaneAchievementsJson = nullptr;
	ArcaneAchievementUnlock = nullptr;
	ArcaneAchievementIsUnlocked = nullptr;
	ArcaneFriendsJson = nullptr;
	ArcaneFriendRequest = nullptr;
	ArcaneSavesListJson = nullptr;
	ArcaneSavesRead = nullptr;
	ArcaneSavesWrite = nullptr;
	ArcaneSavesDelete = nullptr;
	ArcaneSavesStatusJson = nullptr;
	ArcaneSavesFlush = nullptr;
	ArcaneLobbyCreate = nullptr;
	ArcaneLobbyCreateJson = nullptr;
	ArcaneLobbyJoinCode = nullptr;
	ArcaneLobbyJoin = nullptr;
	ArcaneLobbyGet = nullptr;
	ArcaneLobbyInvite = nullptr;
	ArcaneLobbyLeave = nullptr;
	ArcaneLobbyClose = nullptr;
	ArcaneLaunchJoinCode = nullptr;
	ArcaneLobbyEventsJson = nullptr;
	ArcaneNetOpen = nullptr;
	ArcaneNetSend = nullptr;
	ArcaneNetReceive = nullptr;
	ArcaneNetEventsJson = nullptr;
	ArcaneNetClose = nullptr;
	ArcaneNetIsOpen = nullptr;
}

FArcanePoweredModule& FArcanePoweredModule::Get()
{
	return FModuleManager::LoadModuleChecked<FArcanePoweredModule>(TEXT("ArcanePowered"));
}

bool FArcanePoweredModule::IsAvailable()
{
	return FModuleManager::Get().IsModuleLoaded(TEXT("ArcanePowered"));
}

FString FArcanePoweredModule::ResolveNativeLibraryPath() const
{
#if PLATFORM_WINDOWS
	const FString PlatformDir = TEXT("Win64");
	const FString FileName = TEXT("arcane_sdk.dll");
#elif PLATFORM_MAC
	const FString PlatformDir = TEXT("Mac");
	const FString FileName = TEXT("libarcane_sdk.dylib");
#elif PLATFORM_LINUX
	const FString PlatformDir = TEXT("Linux");
	const FString FileName = TEXT("libarcane_sdk.so");
#else
	return FString();
#endif

	// 1. Staged next to the packaged game executable.
	const FString NextToBinary = FPaths::Combine(FPlatformProcess::BaseDir(), FileName);
	if (FPaths::FileExists(NextToBinary))
	{
		return NextToBinary;
	}

	// 2. Inside the plugin's ThirdParty binaries folder (Editor / source builds).
	if (const TSharedPtr<IPlugin> Plugin = IPluginManager::Get().FindPlugin(TEXT("ArcanePowered")))
	{
		return FPaths::Combine(
			Plugin->GetBaseDir(),
			TEXT("Source"),
			TEXT("ThirdParty"),
			TEXT("ArcaneSDK"),
			TEXT("Binaries"),
			PlatformDir,
			FileName);
	}

	return NextToBinary;
}

bool FArcanePoweredModule::LoadSymbols()
{
	ARCANE_LOAD_SYMBOL(ArcaneInit, "arcane_sdk_init");
	ARCANE_LOAD_SYMBOL(ArcaneInitDrmFree, "arcane_sdk_init_drm_free");
	ARCANE_LOAD_SYMBOL(ArcaneDisconnectedReasonJson, "arcane_sdk_disconnected_reason_json");
	ARCANE_LOAD_SYMBOL(ArcaneIsInitialized, "arcane_sdk_is_initialized");
	ARCANE_LOAD_SYMBOL(ArcaneShutdown, "arcane_sdk_shutdown");
	ARCANE_LOAD_SYMBOL(ArcaneRefresh, "arcane_sdk_refresh");
	ARCANE_LOAD_SYMBOL(ArcaneFrame, "arcane_sdk_frame");
	ARCANE_LOAD_SYMBOL(ArcaneSetGraphics, "arcane_sdk_set_graphics");
	ARCANE_LOAD_SYMBOL(ArcaneOwnership, "arcane_sdk_ownership");
	ARCANE_LOAD_SYMBOL(ArcaneUserId, "arcane_sdk_user_id");
	ARCANE_LOAD_SYMBOL(ArcaneGameId, "arcane_sdk_game_id");
	ARCANE_LOAD_SYMBOL(ArcaneDeviceHash, "arcane_sdk_device_hash");
	ARCANE_LOAD_SYMBOL(ArcaneSessionJson, "arcane_sdk_session_json");
	ARCANE_LOAD_SYMBOL(ArcaneLastErrorJson, "arcane_sdk_last_error_json");
	ARCANE_LOAD_SYMBOL(ArcaneAchievementsJson, "arcane_sdk_achievements_json");
	ARCANE_LOAD_SYMBOL(ArcaneAchievementUnlock, "arcane_sdk_achievement_unlock");
	ARCANE_LOAD_SYMBOL(ArcaneAchievementIsUnlocked, "arcane_sdk_achievement_is_unlocked");
	ARCANE_LOAD_SYMBOL(ArcaneFriendsJson, "arcane_sdk_friends_json");
	ARCANE_LOAD_SYMBOL(ArcaneFriendRequest, "arcane_sdk_friend_request");
	ARCANE_LOAD_SYMBOL(ArcaneSavesListJson, "arcane_sdk_saves_list_json");
	ARCANE_LOAD_SYMBOL(ArcaneSavesRead, "arcane_sdk_saves_read");
	ARCANE_LOAD_SYMBOL(ArcaneSavesWrite, "arcane_sdk_saves_write");
	ARCANE_LOAD_SYMBOL(ArcaneSavesDelete, "arcane_sdk_saves_delete");
	ARCANE_LOAD_SYMBOL(ArcaneSavesStatusJson, "arcane_sdk_saves_status_json");
	ARCANE_LOAD_SYMBOL(ArcaneSavesFlush, "arcane_sdk_saves_flush");
	ARCANE_LOAD_SYMBOL(ArcaneLobbyCreate, "arcane_sdk_lobby_create");
	ARCANE_LOAD_SYMBOL(ArcaneLobbyCreateJson, "arcane_sdk_lobby_create_json");
	ARCANE_LOAD_SYMBOL(ArcaneLobbyJoinCode, "arcane_sdk_lobby_join_code");
	ARCANE_LOAD_SYMBOL(ArcaneLobbyJoin, "arcane_sdk_lobby_join");
	ARCANE_LOAD_SYMBOL(ArcaneLobbyGet, "arcane_sdk_lobby_get");
	ARCANE_LOAD_SYMBOL(ArcaneLobbyInvite, "arcane_sdk_lobby_invite");
	ARCANE_LOAD_SYMBOL(ArcaneLobbyLeave, "arcane_sdk_lobby_leave");
	ARCANE_LOAD_SYMBOL(ArcaneLobbyClose, "arcane_sdk_lobby_close");
	ARCANE_LOAD_SYMBOL(ArcaneLaunchJoinCode, "arcane_sdk_launch_join_code");
	ARCANE_LOAD_SYMBOL(ArcaneLobbyEventsJson, "arcane_sdk_lobby_events_json");
	ARCANE_LOAD_SYMBOL(ArcaneNetOpen, "arcane_sdk_net_open");
	ARCANE_LOAD_SYMBOL(ArcaneNetSend, "arcane_sdk_net_send");
	ARCANE_LOAD_SYMBOL(ArcaneNetReceive, "arcane_sdk_net_receive");
	ARCANE_LOAD_SYMBOL(ArcaneNetEventsJson, "arcane_sdk_net_events_json");
	ARCANE_LOAD_SYMBOL(ArcaneNetClose, "arcane_sdk_net_close");
	ARCANE_LOAD_SYMBOL(ArcaneNetIsOpen, "arcane_sdk_net_is_open");
	return true;
}

#undef ARCANE_LOAD_SYMBOL

IMPLEMENT_MODULE(FArcanePoweredModule, ArcanePowered)
