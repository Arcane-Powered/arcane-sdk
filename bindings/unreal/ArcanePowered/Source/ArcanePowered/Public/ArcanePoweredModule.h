// SPDX-License-Identifier: MIT OR Apache-2.0
#pragma once

#include "CoreMinimal.h"
#include "HAL/CriticalSection.h"
#include "Misc/ScopeRWLock.h"
#include "Modules/ModuleManager.h"
#include "Templates/Atomic.h"

DECLARE_LOG_CATEGORY_EXTERN(LogArcanePowered, Log, All);

/**
 * Runtime module that dynamically loads the native Arcane SDK shared library
 * (arcane_sdk.dll / libarcane_sdk.dylib / libarcane_sdk.so) via
 * FPlatformProcess::GetDllHandle and resolves its C ABI exports.
 */
class ARCANEPOWERED_API FArcanePoweredModule : public IModuleInterface
{
public:
	virtual void StartupModule() override;
	virtual void ShutdownModule() override;

	static FArcanePoweredModule& Get();
	static bool IsAvailable();

	/** True when the native shared library was found and all required exports resolved. */
	bool IsNativeLibraryLoaded() const { return !bShuttingDown.Load() && NativeDllHandle != nullptr && bSymbolsLoaded; }

	/**
	 * Run Fn under a shared read lock while the native library is loaded and
	 * not shutting down, so background async tasks cannot race ShutdownModule().
	 */
	template <typename FnType>
	bool WithNativeReadLock(FnType&& Fn) const
	{
		if (bShuttingDown.Load())
		{
			return false;
		}
		FRWScopeLock Lock(NativeLock, SLT_ReadOnly);
		if (bShuttingDown.Load() || NativeDllHandle == nullptr || !bSymbolsLoaded)
		{
			return false;
		}
		Fn(*this);
		return true;
	}

	// ── Resolved C ABI function pointers ────────────────────────────────────
	using FnInit = int (*)(char*, size_t);
	using FnIsInitialized = int (*)();
	using FnShutdown = void (*)();
	using FnRefresh = int (*)(char*, size_t);
	using FnFrame = void (*)();
	using FnSetGraphics = int (*)(const char*, const char*);
	using FnOwnership = int (*)();
	using FnGetStr = int (*)(char*, size_t);
	using FnAchievementUnlock = int (*)(const char*, char*, size_t);
	using FnAchievementIsUnlocked = int (*)(const char*);
	using FnFriendRequest = int (*)(const char*, char*, size_t);
	using FnSavesRead = int (*)(const char*, uint8*, size_t, size_t*);
	using FnSavesWrite = int (*)(const char*, const uint8*, size_t, char*, size_t);
	using FnSavesDelete = int (*)(const char*, char*, size_t);
	using FnSavesFlush = int (*)(char*, size_t);
	using FnLobbyCreate = int (*)(uint8, int, const char*, char*, size_t);
	using FnLobbyCreateJson = int (*)(const char*, char*, size_t);
	using FnLobbyJoinCode = int (*)(const char*, const char*, char*, size_t);
	using FnLobbyJoin = int (*)(const char*, const char*, char*, size_t);
	using FnLobbyGet = int (*)(const char*, char*, size_t);
	using FnLobbyInvite = int (*)(const char*, const char*, char*, size_t);
	using FnLobbyLeave = int (*)(const char*, char*, size_t);
	using FnLobbyClose = int (*)(const char*, char*, size_t);
	using FnNetOpen = int (*)(const char*, int, char*, size_t);
	using FnNetSend = int (*)(uint16, int, const uint8*, size_t, char*, size_t);
	using FnNetReceive = int (*)(uint16*, int*, uint8*, size_t);
	using FnNetClose = void (*)();
	using FnNetIsOpen = int (*)();

	FnInit ArcaneInit = nullptr;
	FnInit ArcaneInitDrmFree = nullptr;
	FnGetStr ArcaneDisconnectedReasonJson = nullptr;
	FnIsInitialized ArcaneIsInitialized = nullptr;
	FnShutdown ArcaneShutdown = nullptr;
	FnRefresh ArcaneRefresh = nullptr;
	FnFrame ArcaneFrame = nullptr;
	FnSetGraphics ArcaneSetGraphics = nullptr;
	FnOwnership ArcaneOwnership = nullptr;
	FnGetStr ArcaneUserId = nullptr;
	FnGetStr ArcaneGameId = nullptr;
	FnGetStr ArcaneDeviceHash = nullptr;
	FnGetStr ArcaneSessionJson = nullptr;
	FnGetStr ArcaneLastErrorJson = nullptr;
	FnGetStr ArcaneAchievementsJson = nullptr;
	FnAchievementUnlock ArcaneAchievementUnlock = nullptr;
	FnAchievementIsUnlocked ArcaneAchievementIsUnlocked = nullptr;
	FnGetStr ArcaneFriendsJson = nullptr;
	FnFriendRequest ArcaneFriendRequest = nullptr;
	FnGetStr ArcaneSavesListJson = nullptr;
	FnSavesRead ArcaneSavesRead = nullptr;
	FnSavesWrite ArcaneSavesWrite = nullptr;
	FnSavesDelete ArcaneSavesDelete = nullptr;
	FnGetStr ArcaneSavesStatusJson = nullptr;
	FnSavesFlush ArcaneSavesFlush = nullptr;
	FnLobbyCreate ArcaneLobbyCreate = nullptr;
	FnLobbyCreateJson ArcaneLobbyCreateJson = nullptr;
	FnLobbyJoinCode ArcaneLobbyJoinCode = nullptr;
	FnLobbyJoin ArcaneLobbyJoin = nullptr;
	FnLobbyGet ArcaneLobbyGet = nullptr;
	FnLobbyInvite ArcaneLobbyInvite = nullptr;
	FnLobbyLeave ArcaneLobbyLeave = nullptr;
	FnLobbyClose ArcaneLobbyClose = nullptr;
	FnGetStr ArcaneLaunchJoinCode = nullptr;
	FnGetStr ArcaneLobbyEventsJson = nullptr;
	FnNetOpen ArcaneNetOpen = nullptr;
	FnNetSend ArcaneNetSend = nullptr;
	FnNetReceive ArcaneNetReceive = nullptr;
	FnGetStr ArcaneNetEventsJson = nullptr;
	FnNetClose ArcaneNetClose = nullptr;
	FnNetIsOpen ArcaneNetIsOpen = nullptr;

private:
	mutable FRWLock NativeLock;
	TAtomic<bool> bShuttingDown{false};
	void* NativeDllHandle = nullptr;
	bool bSymbolsLoaded = false;

	FString ResolveNativeLibraryPath() const;
	bool LoadSymbols();
	void ClearSymbols();
};
