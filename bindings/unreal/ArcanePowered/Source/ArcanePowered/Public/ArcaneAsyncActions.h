// SPDX-License-Identifier: MIT OR Apache-2.0
#pragma once

#include "CoreMinimal.h"
#include "Kismet/BlueprintAsyncActionBase.h"
#include "ArcaneTypes.h"
#include "ArcaneAsyncActions.generated.h"

class UArcaneSubsystem;

DECLARE_DYNAMIC_MULTICAST_DELEGATE_OneParam(FArcaneAsyncSimplePin, const FArcaneError&, Error);
DECLARE_DYNAMIC_MULTICAST_DELEGATE_TwoParams(FArcaneAsyncAchievementsPin, const TArray<FArcaneAchievement>&, Achievements, const FArcaneError&, Error);
DECLARE_DYNAMIC_MULTICAST_DELEGATE_TwoParams(FArcaneAsyncSaveListPin, const TArray<FArcaneSaveSlot>&, Slots, const FArcaneError&, Error);
DECLARE_DYNAMIC_MULTICAST_DELEGATE_ThreeParams(FArcaneAsyncSaveReadPin, const FString&, Text, bool, bFound, const FArcaneError&, Error);
DECLARE_DYNAMIC_MULTICAST_DELEGATE_TwoParams(FArcaneAsyncFriendsPin, const TArray<FArcaneFriend>&, Friends, const FArcaneError&, Error);
DECLARE_DYNAMIC_MULTICAST_DELEGATE_TwoParams(FArcaneAsyncLobbyPin, const FArcaneLobby&, Lobby, const FArcaneError&, Error);

UCLASS()
class ARCANEPOWERED_API UArcaneUnlockAchievementAsync : public UBlueprintAsyncActionBase
{
	GENERATED_BODY()
public:
	UPROPERTY(BlueprintAssignable) FArcaneAsyncSimplePin OnSuccess;
	UPROPERTY(BlueprintAssignable) FArcaneAsyncSimplePin OnFailure;

	UFUNCTION(BlueprintCallable, meta = (BlueprintInternalUseOnly = "true", WorldContext = "WorldContextObject"), Category = "Arcane|Achievements")
	static UArcaneUnlockAchievementAsync* UnlockAchievementAsync(UObject* WorldContextObject, const FString& Key);

	virtual void Activate() override;
private:
	TWeakObjectPtr<UObject> WorldContext;
	FString AchievementKey;
};

UCLASS()
class ARCANEPOWERED_API UArcaneListAchievementsAsync : public UBlueprintAsyncActionBase
{
	GENERATED_BODY()
public:
	UPROPERTY(BlueprintAssignable) FArcaneAsyncAchievementsPin OnSuccess;
	UPROPERTY(BlueprintAssignable) FArcaneAsyncAchievementsPin OnFailure;

	UFUNCTION(BlueprintCallable, meta = (BlueprintInternalUseOnly = "true", WorldContext = "WorldContextObject"), Category = "Arcane|Achievements")
	static UArcaneListAchievementsAsync* ListAchievementsAsync(UObject* WorldContextObject);

	virtual void Activate() override;
private:
	TWeakObjectPtr<UObject> WorldContext;
};

UCLASS()
class ARCANEPOWERED_API UArcaneWriteSaveAsync : public UBlueprintAsyncActionBase
{
	GENERATED_BODY()
public:
	UPROPERTY(BlueprintAssignable) FArcaneAsyncSimplePin OnSuccess;
	UPROPERTY(BlueprintAssignable) FArcaneAsyncSimplePin OnFailure;

	UFUNCTION(BlueprintCallable, meta = (BlueprintInternalUseOnly = "true", WorldContext = "WorldContextObject"), Category = "Arcane|Saves")
	static UArcaneWriteSaveAsync* WriteSaveStringAsync(UObject* WorldContextObject, const FString& Slot, const FString& Text);

	virtual void Activate() override;
private:
	TWeakObjectPtr<UObject> WorldContext;
	FString SlotName;
	FString PayloadText;
};

UCLASS()
class ARCANEPOWERED_API UArcaneReadSaveAsync : public UBlueprintAsyncActionBase
{
	GENERATED_BODY()
public:
	UPROPERTY(BlueprintAssignable) FArcaneAsyncSaveReadPin OnSuccess;
	UPROPERTY(BlueprintAssignable) FArcaneAsyncSaveReadPin OnFailure;

	UFUNCTION(BlueprintCallable, meta = (BlueprintInternalUseOnly = "true", WorldContext = "WorldContextObject"), Category = "Arcane|Saves")
	static UArcaneReadSaveAsync* ReadSaveStringAsync(UObject* WorldContextObject, const FString& Slot);

	virtual void Activate() override;
private:
	TWeakObjectPtr<UObject> WorldContext;
	FString SlotName;
};

UCLASS()
class ARCANEPOWERED_API UArcaneListSavesAsync : public UBlueprintAsyncActionBase
{
	GENERATED_BODY()
public:
	UPROPERTY(BlueprintAssignable) FArcaneAsyncSaveListPin OnSuccess;
	UPROPERTY(BlueprintAssignable) FArcaneAsyncSaveListPin OnFailure;

	UFUNCTION(BlueprintCallable, meta = (BlueprintInternalUseOnly = "true", WorldContext = "WorldContextObject"), Category = "Arcane|Saves")
	static UArcaneListSavesAsync* ListSavesAsync(UObject* WorldContextObject);

	virtual void Activate() override;
private:
	TWeakObjectPtr<UObject> WorldContext;
};

UCLASS()
class ARCANEPOWERED_API UArcaneListFriendsAsync : public UBlueprintAsyncActionBase
{
	GENERATED_BODY()
public:
	UPROPERTY(BlueprintAssignable) FArcaneAsyncFriendsPin OnSuccess;
	UPROPERTY(BlueprintAssignable) FArcaneAsyncFriendsPin OnFailure;

	UFUNCTION(BlueprintCallable, meta = (BlueprintInternalUseOnly = "true", WorldContext = "WorldContextObject"), Category = "Arcane|Friends")
	static UArcaneListFriendsAsync* ListFriendsAsync(UObject* WorldContextObject);

	virtual void Activate() override;
private:
	TWeakObjectPtr<UObject> WorldContext;
};

UCLASS()
class ARCANEPOWERED_API UArcaneCreateLobbyAsync : public UBlueprintAsyncActionBase
{
	GENERATED_BODY()
public:
	UPROPERTY(BlueprintAssignable) FArcaneAsyncLobbyPin OnSuccess;
	UPROPERTY(BlueprintAssignable) FArcaneAsyncLobbyPin OnFailure;

	UFUNCTION(BlueprintCallable, meta = (BlueprintInternalUseOnly = "true", WorldContext = "WorldContextObject"), Category = "Arcane|Lobbies")
	static UArcaneCreateLobbyAsync* CreateLobbyAsync(UObject* WorldContextObject, int32 MaxPlayers, EArcaneLobbyVisibility Visibility, const FString& PayloadBase64);

	virtual void Activate() override;
private:
	TWeakObjectPtr<UObject> WorldContext;
	int32 MaxPlayersValue = 4;
	EArcaneLobbyVisibility VisibilityValue = EArcaneLobbyVisibility::FriendsAndCode;
	FString Payload;
};

UCLASS()
class ARCANEPOWERED_API UArcaneJoinLobbyByCodeAsync : public UBlueprintAsyncActionBase
{
	GENERATED_BODY()
public:
	UPROPERTY(BlueprintAssignable) FArcaneAsyncLobbyPin OnSuccess;
	UPROPERTY(BlueprintAssignable) FArcaneAsyncLobbyPin OnFailure;

	UFUNCTION(BlueprintCallable, meta = (BlueprintInternalUseOnly = "true", WorldContext = "WorldContextObject"), Category = "Arcane|Lobbies")
	static UArcaneJoinLobbyByCodeAsync* JoinLobbyByCodeAsync(UObject* WorldContextObject, const FString& JoinCode, const FString& PayloadBase64);

	virtual void Activate() override;
private:
	TWeakObjectPtr<UObject> WorldContext;
	FString Code;
	FString Payload;
};
