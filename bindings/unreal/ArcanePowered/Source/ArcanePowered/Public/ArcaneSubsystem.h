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

/** Blocking calls stall the game thread; ArcaneAsyncActions.h has async nodes for some of them. */
UCLASS()
class ARCANEPOWERED_API UArcaneSubsystem : public UGameInstanceSubsystem
{
	GENERATED_BODY()

public:
	virtual void Initialize(FSubsystemCollectionBase& Collection) override;
	virtual void Deinitialize() override;

	UPROPERTY(BlueprintAssignable, Category = "Arcane|Lobbies")
	FArcaneLobbyEventDelegate OnLobbyEvent;

	UPROPERTY(BlueprintAssignable, Category = "Arcane|Net")
	FArcaneNetMessageDelegate OnNetMessage;

	UFUNCTION(BlueprintCallable, Category = "Arcane")
	bool TryInitialize(FArcaneError& OutError);

	/**
	 * Anyone can run a game that calls this: only for titles with DRM off in the portal.
	 * Without Arcane: succeeds; achievement, friend, lobby, save calls and OpenNet fail (ArcaneUnavailable).
	 */
	UFUNCTION(BlueprintCallable, Category = "Arcane")
	bool TryInitializeDrmFree(FArcaneError& OutError);

	/** Makes startup use TryInitializeDrmFree (same warning). Call before Super::Init() in UGameInstance::Init. */
	static void DeclareDrmFree();

	/** No error when connected. */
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

	UFUNCTION(BlueprintCallable, Category = "Arcane|Achievements")
	bool ListAchievements(TArray<FArcaneAchievement>& OutAchievements, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Achievements")
	bool UnlockAchievement(const FString& Key, FArcaneError& OutError);

	UFUNCTION(BlueprintPure, Category = "Arcane|Achievements")
	bool IsAchievementUnlocked(const FString& Key) const;

	UFUNCTION(BlueprintCallable, Category = "Arcane|Saves")
	bool ListSaves(TArray<FArcaneSaveSlot>& OutSlots, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Saves")
	bool ReadSave(const FString& Slot, TArray<uint8>& OutData, bool& bOutFound, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Saves")
	bool ReadSaveString(const FString& Slot, FString& OutText, bool& bOutFound, FArcaneError& OutError);

	/** 32 MiB per slot, 8 slots. */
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

	UFUNCTION(BlueprintCallable, Category = "Arcane|Friends")
	bool ListFriends(TArray<FArcaneFriend>& OutFriends, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Friends")
	bool SendFriendRequest(const FString& UserId, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Lobbies")
	bool CreateLobby(int32 MaxPlayers, EArcaneLobbyVisibility Visibility, const FString& PayloadBase64, FArcaneLobby& OutLobby, FArcaneError& OutError);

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

	UFUNCTION(BlueprintCallable, Category = "Arcane|Net")
	bool OpenNet(const FString& LobbyId, bool bAllowRelay, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Net")
	bool SendNetMessage(int32 Peer, EArcaneNetChannel Channel, const TArray<uint8>& Data, FArcaneError& OutError);

	UFUNCTION(BlueprintCallable, Category = "Arcane|Net")
	void CloseNet();

	UFUNCTION(BlueprintPure, Category = "Arcane|Net")
	bool IsNetOpen() const;

	// Callable from any thread: no UObject access.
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
