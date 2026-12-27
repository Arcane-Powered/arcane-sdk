// SPDX-License-Identifier: MIT OR Apache-2.0
#include "ArcaneSampleGameMode.h"
#include "ArcaneSubsystem.h"

#include "Engine/Engine.h"
#include "Engine/GameInstance.h"

namespace
{
	const FString Placeholder = TEXT("your-game-id");
	const FString SampleGameId = Placeholder;
}

void AArcaneSampleGameMode::BeginPlay()
{
	Super::BeginPlay();

	if (UArcaneSubsystem* Arcane = GetGameInstance()->GetSubsystem<UArcaneSubsystem>())
	{
		Arcane->OnLobbyEvent.AddDynamic(this, &AArcaneSampleGameMode::HandleLobbyEvent);
		Arcane->OnNetMessage.AddDynamic(this, &AArcaneSampleGameMode::HandleNetMessage);

		FArcaneError Err;
		if (SampleGameId != Placeholder && !Arcane->IsInitialized() && !Arcane->TryInitialize(SampleGameId, Err))
		{
			LogScreen(FString::Printf(TEXT("Init failed: [%s] %s"), *Err.CodeName, *Err.Message), FColor::Red);
		}
	}

	ArcaneStatus();
}

void AArcaneSampleGameMode::LogScreen(const FString& Msg, FColor Color) const
{
	UE_LOG(LogTemp, Log, TEXT("[ArcaneSample] %s"), *Msg);
	if (GEngine != nullptr)
	{
		GEngine->AddOnScreenDebugMessage(-1, 8.0f, Color, FString::Printf(TEXT("[Arcane] %s"), *Msg));
	}
}

void AArcaneSampleGameMode::ArcaneStatus()
{
	UArcaneSubsystem* Arcane = GetGameInstance()->GetSubsystem<UArcaneSubsystem>();
	if (!Arcane || !Arcane->IsNativeLoaded())
	{
		LogScreen(TEXT("Native library not loaded. Build or copy binaries first."), FColor::Red);
		return;
	}
	if (!Arcane->IsInitialized())
	{
		const FArcaneError Err = Arcane->GetLastError();
		LogScreen(FString::Printf(TEXT("Not initialized: [%s] %s"), *Err.CodeName, *Err.Message), FColor::Orange);
		return;
	}

	LogScreen(FString::Printf(
		TEXT("Initialized! Game=%s User=%s Owned=%s LaunchJoinCode=%s"),
		*Arcane->GetGameId(),
		*Arcane->GetUserId(),
		Arcane->IsOwned() ? TEXT("true") : TEXT("false"),
		*Arcane->GetLaunchJoinCode()));
}

void AArcaneSampleGameMode::ArcaneUnlock(const FString& Key)
{
	UArcaneSubsystem* Arcane = GetGameInstance()->GetSubsystem<UArcaneSubsystem>();
	FArcaneError Err;
	if (Arcane && Arcane->UnlockAchievement(Key, Err))
	{
		LogScreen(FString::Printf(TEXT("Unlocked achievement '%s'"), *Key));
	}
	else
	{
		LogScreen(FString::Printf(TEXT("Unlock failed: [%s] %s"), *Err.CodeName, *Err.Message), FColor::Red);
	}
}

void AArcaneSampleGameMode::ArcaneSave(const FString& Slot, const FString& Text)
{
	UArcaneSubsystem* Arcane = GetGameInstance()->GetSubsystem<UArcaneSubsystem>();
	FArcaneError Err;
	if (Arcane && Arcane->WriteSaveString(Slot, Text, Err))
	{
		LogScreen(FString::Printf(TEXT("Saved slot '%s' (%d chars)"), *Slot, Text.Len()));
	}
	else
	{
		LogScreen(FString::Printf(TEXT("Save failed: [%s] %s"), *Err.CodeName, *Err.Message), FColor::Red);
	}
}

void AArcaneSampleGameMode::ArcaneLoad(const FString& Slot)
{
	UArcaneSubsystem* Arcane = GetGameInstance()->GetSubsystem<UArcaneSubsystem>();
	FString Text;
	bool bFound = false;
	FArcaneError Err;
	if (Arcane && Arcane->ReadSaveString(Slot, Text, bFound, Err))
	{
		if (bFound)
		{
			LogScreen(FString::Printf(TEXT("Loaded slot '%s': %s"), *Slot, *Text));
		}
		else
		{
			LogScreen(FString::Printf(TEXT("Slot '%s' does not exist yet."), *Slot), FColor::Yellow);
		}
	}
	else
	{
		LogScreen(FString::Printf(TEXT("Load failed: [%s] %s"), *Err.CodeName, *Err.Message), FColor::Red);
	}
}

void AArcaneSampleGameMode::ArcaneListSaves()
{
	UArcaneSubsystem* Arcane = GetGameInstance()->GetSubsystem<UArcaneSubsystem>();
	TArray<FArcaneSaveSlot> Slots;
	FArcaneError Err;
	if (Arcane && Arcane->ListSaves(Slots, Err))
	{
		LogScreen(FString::Printf(TEXT("Found %d save slot(s):"), Slots.Num()));
		for (const FArcaneSaveSlot& S : Slots)
		{
			LogScreen(FString::Printf(TEXT("  - %s (%lld bytes, updated %s)"), *S.Slot, S.SizeBytes, *S.UpdatedAt));
		}
	}
	else
	{
		LogScreen(FString::Printf(TEXT("ListSaves failed: [%s] %s"), *Err.CodeName, *Err.Message), FColor::Red);
	}
}

void AArcaneSampleGameMode::ArcaneFlushSaves()
{
	UArcaneSubsystem* Arcane = GetGameInstance()->GetSubsystem<UArcaneSubsystem>();
	FArcaneError Err;
	if (Arcane && Arcane->FlushSaves(Err))
	{
		LogScreen(TEXT("Cloud save flush queued."));
	}
	else
	{
		LogScreen(FString::Printf(TEXT("Flush failed: [%s] %s"), *Err.CodeName, *Err.Message), FColor::Red);
	}
}

void AArcaneSampleGameMode::ArcaneFriends()
{
	UArcaneSubsystem* Arcane = GetGameInstance()->GetSubsystem<UArcaneSubsystem>();
	TArray<FArcaneFriend> Friends;
	FArcaneError Err;
	if (Arcane && Arcane->ListFriends(Friends, Err))
	{
		LogScreen(FString::Printf(TEXT("Found %d friend(s):"), Friends.Num()));
		for (const FArcaneFriend& F : Friends)
		{
			LogScreen(FString::Printf(TEXT("  - %s (online=%s, inGame=%s)"), *F.Pseudo, F.bOnline ? TEXT("yes") : TEXT("no"), F.bInGame ? TEXT("yes") : TEXT("no")));
		}
	}
	else
	{
		LogScreen(FString::Printf(TEXT("ListFriends failed: [%s] %s"), *Err.CodeName, *Err.Message), FColor::Red);
	}
}

void AArcaneSampleGameMode::ArcaneCreateLobby(int32 MaxPlayers)
{
	UArcaneSubsystem* Arcane = GetGameInstance()->GetSubsystem<UArcaneSubsystem>();
	FArcaneLobby Lobby;
	FArcaneError Err;
	if (Arcane && Arcane->CreateLobby(MaxPlayers, EArcaneLobbyVisibility::FriendsAndCode, TEXT(""), Lobby, Err))
	{
		LogScreen(FString::Printf(TEXT("Created lobby %s (join code: %s)"), *Lobby.LobbyId, *Lobby.JoinCode));
	}
	else
	{
		LogScreen(FString::Printf(TEXT("CreateLobby failed: [%s] %s"), *Err.CodeName, *Err.Message), FColor::Red);
	}
}

void AArcaneSampleGameMode::ArcaneJoinLobby(const FString& JoinCode)
{
	UArcaneSubsystem* Arcane = GetGameInstance()->GetSubsystem<UArcaneSubsystem>();
	FArcaneLobby Lobby;
	FArcaneError Err;
	if (Arcane && Arcane->JoinLobbyByCode(JoinCode, TEXT(""), Lobby, Err))
	{
		LogScreen(FString::Printf(TEXT("Joined lobby %s (%d member(s))"), *Lobby.LobbyId, Lobby.Members.Num()));
	}
	else
	{
		LogScreen(FString::Printf(TEXT("JoinLobby failed: [%s] %s"), *Err.CodeName, *Err.Message), FColor::Red);
	}
}

void AArcaneSampleGameMode::HandleLobbyEvent(const FArcaneLobbyEvent& Event)
{
	LogScreen(FString::Printf(TEXT("Lobby event: lobby=%s user=%s pseudo=%s"), *Event.LobbyId, *Event.UserId, *Event.Pseudo), FColor::Cyan);
}

void AArcaneSampleGameMode::HandleNetMessage(const FArcaneNetMessage& Message)
{
	LogScreen(FString::Printf(TEXT("Net message from peer %d (%d bytes)"), Message.Peer, Message.Data.Num()), FColor::Cyan);
}
