// SPDX-License-Identifier: MIT OR Apache-2.0
#pragma once

#include "CoreMinimal.h"
#include "Subsystems/GameInstanceSubsystem.h"
#include "Runtime/Launch/Resources/Version.h"
#include "Containers/Ticker.h"
#include "ArcaneTypes.h"
#include "ArcaneSubsystem.generated.h"

DECLARE_DYNAMIC_MULTICAST_DELEGATE_OneParam(FArcaneLobbyEventDelegate, const FArcaneLobbyEvent&, Event);
DECLARE_DYNAMIC_MULTICAST_DELEGATE_OneParam(FArcaneNetMessageDelegate, const FArcaneNetMessage&, Message);

/**
 * GameInstance subsystem wrapping the Arcane Powered native SDK.
 *
 * Initializes the SDK on game startup, counts frames and pumps lobby/net
 * events on tick, and shuts down cleanly on quit / PIE exit.
 *
 * Blocking loopback calls have async Blueprint twins in ArcaneAsyncActions.h
 * so Blueprints never stall the game thread.
 */
UCLASS()
class ARCANEPOWERED_API UArcaneSubsystem : public UGameInstanceSubsystem
{
	GENERATED_BODY()

public:
	virtual void Initialize(FSubsystemCollectionBase& Collection) override;
	virtual void Deinitialize() override;

	// ── Delegates ───────────────────────────────────────────────────────────

	UPROPERTY(BlueprintAssignable, Category = "Arcane|Lobbies")
	FArcaneLobbyEventDelegate OnLobbyEvent;

	UPROPERTY(BlueprintAssignable, Category = "Arcane|Net")
	FArcaneNetMessageDelegate OnNetMessage;

	// ── Lifecycle & Ownership ───────────────────────────────────────────────

	UFUNCTION(BlueprintCallable, Category = "Arcane")
	bool TryInitialize(FArcaneError& OutError);

	/**
	 * Only for a title whose DRM is off in the Arcane portal: a game that calls
	 * this runs for anyone, owner or not. With Arcane there it behaves as
	 * TryInitialize; without it the client is disconnected, GetDisconnectedReason
	 * says why. Refreshing ownership, every achievement, friend, lobby and save
	 * call, and opening the coop network fail with ArcaneUnavailable. A coop
	 * network send answers lobby_closed, the launch join code is empty, and
	 * malformed arguments keep their own error. Returns false only when the native library is missing
	 * or the SDK itself failed.
	 */
	UFUNCTION(BlueprintCallable, Category = "Arcane")
	bool TryInitializeDrmFree(FArcaneError& OutError);

	/**
	 * Declare that this title is sold without DRM, so the subsystem starts with
	 * TryInitializeDrmFree. Call it from C++ before the game instance initializes
	 * its subsystems, for example in UGameInstance::Init before Super::Init().
	 * It is code and not a config value, so no file can turn DRM off.
	 */
	static void DeclareDrmFree();

	/** Why the client is disconnected, or no error when it is connected. */
	UFUNCTION(BlueprintPure, Category = "Arcane")
	FArcaneError GetDisconnectedReason() const;

	UFUNCTION(BlueprintPure, Category = "Arcane")
	bool IsNativeLoaded() const;

	UFUNCTION(BlueprintPure, Category = "Arcane")
	bool IsInitialized() const;

	UFUNCTION(BlueprintPure, Category = "Arcane")
	bool IsOwned() const;

	UFUNCTION(BlueprintPure, Category = "Arcane")
	EArcaneOwnershipStatus GetOwnershipStatus() const;

	UFUNCTION(BlueprintPure, Category = "Arcane")
	FString GetUserId() const;

	UFUNCTION(BlueprintPure, Category = "Arcane")
	FString GetGameId() const;

	UFUNCTION(BlueprintPure, Category = "Arcane")
	FArcaneError GetLastError() const;

	UFUNCTION(BlueprintCallable, Category = "Arcane")
	void SetGraphics(const FString& Resolution, const FString& Preset);

	// ── Achievements ────────────────────────────────────────────────────────

	UFUNCTION(BlueprintCallable, Category = "Arcane|Achievements")
	bool ListAchievements(TArray<FArcaneAchievement>& OutAchievements, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Achievements")
	bool UnlockAchievement(const FString& Key, FArcaneError& OutError);

	UFUNCTION(BlueprintPure, Category = "Arcane|Achievements")
	bool IsAchievementUnlocked(const FString& Key) const;

	// ── Cloud Saves (32 MiB max / 8 slots max) ──────────────────────────────

	UFUNCTION(BlueprintCallable, Category = "Arcane|Saves")
	bool ListSaves(TArray<FArcaneSaveSlot>& OutSlots, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Saves")
	bool ReadSave(const FString& Slot, TArray<uint8>& OutData, bool& bOutFound, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Saves")
	bool ReadSaveString(const FString& Slot, FString& OutText, bool& bOutFound, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Saves")
	bool WriteSave(const FString& Slot, const TArray<uint8>& Data, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Saves")
	bool WriteSaveString(const FString& Slot, const FString& Text, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Saves")
	bool DeleteSave(const FString& Slot, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Saves")
	bool GetSaveStatus(FArcaneSaveStatus& OutStatus, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Saves")
	bool FlushSaves(FArcaneError& OutError);

	// ── Friends ─────────────────────────────────────────────────────────────

	UFUNCTION(BlueprintCallable, Category = "Arcane|Friends")
	bool ListFriends(TArray<FArcaneFriend>& OutFriends, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Friends")
	bool SendFriendRequest(const FString& UserId, FArcaneError& OutError);

	// ── P2P Lobbies ─────────────────────────────────────────────────────────

	UFUNCTION(BlueprintCallable, Category = "Arcane|Lobbies")
	bool CreateLobby(int32 MaxPlayers, EArcaneLobbyVisibility Visibility, const FString& PayloadBase64, FArcaneLobby& OutLobby, FArcaneError& OutError);

	/** Like CreateLobby, and says what happens when the host leaves. */
	UFUNCTION(BlueprintCallable, Category = "Arcane|Lobbies")
	bool CreateLobbyWithHostLeave(int32 MaxPlayers, EArcaneLobbyVisibility Visibility, EArcaneHostLeave HostLeave, const FString& PayloadBase64, FArcaneLobby& OutLobby, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Lobbies")
	bool JoinLobbyByCode(const FString& JoinCode, const FString& PayloadBase64, FArcaneLobby& OutLobby, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Lobbies")
	bool JoinLobby(const FString& LobbyId, const FString& PayloadBase64, FArcaneLobby& OutLobby, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Lobbies")
	bool GetLobby(const FString& LobbyId, FArcaneLobby& OutLobby, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Lobbies")
	bool InviteToLobby(const FString& LobbyId, const FString& UserId, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Lobbies")
	bool LeaveLobby(const FString& LobbyId, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Lobbies")
	bool CloseLobby(const FString& LobbyId, FArcaneError& OutError);

	UFUNCTION(BlueprintPure, Category = "Arcane|Lobbies")
	FString GetLaunchJoinCode() const;

	// ── Coop Network ────────────────────────────────────────────────────────

	UFUNCTION(BlueprintCallable, Category = "Arcane|Net")
	bool OpenNet(const FString& LobbyId, bool bAllowRelay, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Net")
	bool SendNetMessage(int32 Peer, EArcaneNetChannel Channel, const TArray<uint8>& Data, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Net")
	void CloseNet();

	UFUNCTION(BlueprintPure, Category = "Arcane|Net")
	bool IsNetOpen() const;

	// Thread-safe static entry points for background async actions (no UObject access).
	static bool UnlockAchievementNative(const FString& Key, FArcaneError& OutError);
	static bool ListAchievementsNative(TArray<FArcaneAchievement>& OutAchievements, FArcaneError& OutError);
	static bool WriteSaveStringNative(const FString& Slot, const FString& Text, FArcaneError& OutError);
	static bool ReadSaveStringNative(const FString& Slot, FString& OutText, bool& bOutFound, FArcaneError& OutError);
	static bool ListSavesNative(TArray<FArcaneSaveSlot>& OutSlots, FArcaneError& OutError);
	static bool ListFriendsNative(TArray<FArcaneFriend>& OutFriends, FArcaneError& OutError);
	static bool CreateLobbyNative(int32 MaxPlayers, EArcaneLobbyVisibility Visibility, const FString& PayloadBase64, FArcaneLobby& OutLobby, FArcaneError& OutError);
	static bool JoinLobbyByCodeNative(const FString& JoinCode, const FString& PayloadBase64, FArcaneLobby& OutLobby, FArcaneError& OutError);

private:
#if ENGINE_MAJOR_VERSION >= 5
	FTSTicker::FDelegateHandle TickerHandle;
#else
	FDelegateHandle TickerHandle;
#endif

	bool HandleTick(float DeltaTime);
	void PumpLobbyEvents();
	void PumpNetMessages();
	static FArcaneError ReadLastNativeError();
	static FArcaneError MakePluginMissingError();
	static bool ParseLobbyJson(const FString& JsonStr, FArcaneLobby& OutLobby);
};
