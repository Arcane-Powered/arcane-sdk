// SPDX-License-Identifier: MIT OR Apache-2.0
#pragma once

#include "CoreMinimal.h"
#include "GameFramework/GameModeBase.h"
#include "ArcaneTypes.h"
#include "ArcaneSampleGameMode.generated.h"

/** Run the Arcane* commands from the console (~), starting with ArcaneStatus. */
UCLASS()
class ARCANESAMPLE_API AArcaneSampleGameMode : public AGameModeBase
{
	GENERATED_BODY()

public:
	virtual void BeginPlay() override;

	UFUNCTION(Exec, BlueprintCallable, Category = "Arcane|Sample")
	void ArcaneStatus();

	UFUNCTION(Exec, BlueprintCallable, Category = "Arcane|Sample")
	void ArcaneUnlock(const FString& Key);

	UFUNCTION(Exec, BlueprintCallable, Category = "Arcane|Sample")
	void ArcaneSave(const FString& Slot, const FString& Text);

	UFUNCTION(Exec, BlueprintCallable, Category = "Arcane|Sample")
	void ArcaneLoad(const FString& Slot);

	UFUNCTION(Exec, BlueprintCallable, Category = "Arcane|Sample")
	void ArcaneListSaves();

	UFUNCTION(Exec, BlueprintCallable, Category = "Arcane|Sample")
	void ArcaneFlushSaves();

	UFUNCTION(Exec, BlueprintCallable, Category = "Arcane|Sample")
	void ArcaneFriends();

	UFUNCTION(Exec, BlueprintCallable, Category = "Arcane|Sample")
	void ArcaneCreateLobby(int32 MaxPlayers = 4);

	UFUNCTION(Exec, BlueprintCallable, Category = "Arcane|Sample")
	void ArcaneJoinLobby(const FString& JoinCode);

private:
	UFUNCTION()
	void HandleLobbyEvent(const FArcaneLobbyEvent& Event);

	UFUNCTION()
	void HandleNetMessage(const FArcaneNetMessage& Message);

	void LogScreen(const FString& Msg, FColor Color = FColor::Emerald) const;
};
