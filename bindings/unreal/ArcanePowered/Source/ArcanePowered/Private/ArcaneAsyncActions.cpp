// SPDX-License-Identifier: MIT OR Apache-2.0
#include "ArcaneAsyncActions.h"
#include "ArcaneSubsystem.h"

#include "Async/Async.h"
#include "Engine/Engine.h"
#include "Engine/GameInstance.h"
#include "Engine/World.h"

namespace
{
	UArcaneSubsystem* ResolveSubsystem(UObject* WorldContextObject)
	{
		if (WorldContextObject == nullptr || GEngine == nullptr)
		{
			return nullptr;
		}
		UWorld* World = GEngine->GetWorldFromContextObject(WorldContextObject, EGetWorldErrorMode::ReturnNull);
		if (World == nullptr)
		{
			return nullptr;
		}
		UGameInstance* GI = World->GetGameInstance();
		return GI != nullptr ? GI->GetSubsystem<UArcaneSubsystem>() : nullptr;
	}

	FArcaneError MakeNotReadyError()
	{
		FArcaneError Err;
		Err.Code = EArcaneErrorCode::NotInitialized;
		Err.CodeName = TEXT("not_initialized");
		Err.Message = TEXT("Arcane subsystem is not available in this world.");
		return Err;
	}
}

// ── UnlockAchievementAsync ──────────────────────────────────────────────────

UArcaneUnlockAchievementAsync* UArcaneUnlockAchievementAsync::UnlockAchievementAsync(UObject* WorldContextObject, const FString& Key)
{
	UArcaneUnlockAchievementAsync* Node = NewObject<UArcaneUnlockAchievementAsync>();
	Node->WorldContext = WorldContextObject;
	Node->AchievementKey = Key;
	Node->RegisterWithGameInstance(WorldContextObject);
	return Node;
}

void UArcaneUnlockAchievementAsync::Activate()
{
	TWeakObjectPtr<UArcaneSubsystem> Sub = ResolveSubsystem(WorldContext.Get());
	if (!Sub.IsValid())
	{
		OnFailure.Broadcast(MakeNotReadyError());
		SetReadyToDestroy();
		return;
	}

	FString KeyCopy = AchievementKey;
	TWeakObjectPtr<UArcaneUnlockAchievementAsync> Self(this);
	AsyncTask(ENamedThreads::AnyBackgroundThreadNormalTask, [Self, Sub, KeyCopy]()
	{
		FArcaneError Err;
		const bool bOk = Sub.IsValid() && Sub->UnlockAchievement(KeyCopy, Err);
		AsyncTask(ENamedThreads::GameThread, [Self, bOk, Err]()
		{
			if (!Self.IsValid()) return;
			if (bOk) Self->OnSuccess.Broadcast(Err);
			else Self->OnFailure.Broadcast(Err);
			Self->SetReadyToDestroy();
		});
	});
}

// ── ListAchievementsAsync ───────────────────────────────────────────────────

UArcaneListAchievementsAsync* UArcaneListAchievementsAsync::ListAchievementsAsync(UObject* WorldContextObject)
{
	UArcaneListAchievementsAsync* Node = NewObject<UArcaneListAchievementsAsync>();
	Node->WorldContext = WorldContextObject;
	Node->RegisterWithGameInstance(WorldContextObject);
	return Node;
}

void UArcaneListAchievementsAsync::Activate()
{
	TWeakObjectPtr<UArcaneSubsystem> Sub = ResolveSubsystem(WorldContext.Get());
	if (!Sub.IsValid())
	{
		OnFailure.Broadcast(TArray<FArcaneAchievement>(), MakeNotReadyError());
		SetReadyToDestroy();
		return;
	}

	TWeakObjectPtr<UArcaneListAchievementsAsync> Self(this);
	AsyncTask(ENamedThreads::AnyBackgroundThreadNormalTask, [Self, Sub]()
	{
		TArray<FArcaneAchievement> List;
		FArcaneError Err;
		const bool bOk = Sub.IsValid() && Sub->ListAchievements(List, Err);
		AsyncTask(ENamedThreads::GameThread, [Self, bOk, List = MoveTemp(List), Err]()
		{
			if (!Self.IsValid()) return;
			if (bOk) Self->OnSuccess.Broadcast(List, Err);
			else Self->OnFailure.Broadcast(List, Err);
			Self->SetReadyToDestroy();
		});
	});
}

// ── WriteSaveStringAsync ────────────────────────────────────────────────────

UArcaneWriteSaveAsync* UArcaneWriteSaveAsync::WriteSaveStringAsync(UObject* WorldContextObject, const FString& Slot, const FString& Text)
{
	UArcaneWriteSaveAsync* Node = NewObject<UArcaneWriteSaveAsync>();
	Node->WorldContext = WorldContextObject;
	Node->SlotName = Slot;
	Node->PayloadText = Text;
	Node->RegisterWithGameInstance(WorldContextObject);
	return Node;
}

void UArcaneWriteSaveAsync::Activate()
{
	TWeakObjectPtr<UArcaneSubsystem> Sub = ResolveSubsystem(WorldContext.Get());
	if (!Sub.IsValid())
	{
		OnFailure.Broadcast(MakeNotReadyError());
		SetReadyToDestroy();
		return;
	}

	FString SlotCopy = SlotName;
	FString TextCopy = PayloadText;
	TWeakObjectPtr<UArcaneWriteSaveAsync> Self(this);
	AsyncTask(ENamedThreads::AnyBackgroundThreadNormalTask, [Self, Sub, SlotCopy, TextCopy]()
	{
		FArcaneError Err;
		const bool bOk = Sub.IsValid() && Sub->WriteSaveString(SlotCopy, TextCopy, Err);
		AsyncTask(ENamedThreads::GameThread, [Self, bOk, Err]()
		{
			if (!Self.IsValid()) return;
			if (bOk) Self->OnSuccess.Broadcast(Err);
			else Self->OnFailure.Broadcast(Err);
			Self->SetReadyToDestroy();
		});
	});
}

// ── ReadSaveStringAsync ─────────────────────────────────────────────────────

UArcaneReadSaveAsync* UArcaneReadSaveAsync::ReadSaveStringAsync(UObject* WorldContextObject, const FString& Slot)
{
	UArcaneReadSaveAsync* Node = NewObject<UArcaneReadSaveAsync>();
	Node->WorldContext = WorldContextObject;
	Node->SlotName = Slot;
	Node->RegisterWithGameInstance(WorldContextObject);
	return Node;
}

void UArcaneReadSaveAsync::Activate()
{
	TWeakObjectPtr<UArcaneSubsystem> Sub = ResolveSubsystem(WorldContext.Get());
	if (!Sub.IsValid())
	{
		OnFailure.Broadcast(FString(), false, MakeNotReadyError());
		SetReadyToDestroy();
		return;
	}

	FString SlotCopy = SlotName;
	TWeakObjectPtr<UArcaneReadSaveAsync> Self(this);
	AsyncTask(ENamedThreads::AnyBackgroundThreadNormalTask, [Self, Sub, SlotCopy]()
	{
		FString Text;
		bool bFound = false;
		FArcaneError Err;
		const bool bOk = Sub.IsValid() && Sub->ReadSaveString(SlotCopy, Text, bFound, Err);
		AsyncTask(ENamedThreads::GameThread, [Self, bOk, Text = MoveTemp(Text), bFound, Err]()
		{
			if (!Self.IsValid()) return;
			if (bOk) Self->OnSuccess.Broadcast(Text, bFound, Err);
			else Self->OnFailure.Broadcast(Text, bFound, Err);
			Self->SetReadyToDestroy();
		});
	});
}

// ── ListSavesAsync ──────────────────────────────────────────────────────────

UArcaneListSavesAsync* UArcaneListSavesAsync::ListSavesAsync(UObject* WorldContextObject)
{
	UArcaneListSavesAsync* Node = NewObject<UArcaneListSavesAsync>();
	Node->WorldContext = WorldContextObject;
	Node->RegisterWithGameInstance(WorldContextObject);
	return Node;
}

void UArcaneListSavesAsync::Activate()
{
	TWeakObjectPtr<UArcaneSubsystem> Sub = ResolveSubsystem(WorldContext.Get());
	if (!Sub.IsValid())
	{
		OnFailure.Broadcast(TArray<FArcaneSaveSlot>(), MakeNotReadyError());
		SetReadyToDestroy();
		return;
	}

	TWeakObjectPtr<UArcaneListSavesAsync> Self(this);
	AsyncTask(ENamedThreads::AnyBackgroundThreadNormalTask, [Self, Sub]()
	{
		TArray<FArcaneSaveSlot> Slots;
		FArcaneError Err;
		const bool bOk = Sub.IsValid() && Sub->ListSaves(Slots, Err);
		AsyncTask(ENamedThreads::GameThread, [Self, bOk, Slots = MoveTemp(Slots), Err]()
		{
			if (!Self.IsValid()) return;
			if (bOk) Self->OnSuccess.Broadcast(Slots, Err);
			else Self->OnFailure.Broadcast(Slots, Err);
			Self->SetReadyToDestroy();
		});
	});
}

// ── ListFriendsAsync ────────────────────────────────────────────────────────

UArcaneListFriendsAsync* UArcaneListFriendsAsync::ListFriendsAsync(UObject* WorldContextObject)
{
	UArcaneListFriendsAsync* Node = NewObject<UArcaneListFriendsAsync>();
	Node->WorldContext = WorldContextObject;
	Node->RegisterWithGameInstance(WorldContextObject);
	return Node;
}

void UArcaneListFriendsAsync::Activate()
{
	TWeakObjectPtr<UArcaneSubsystem> Sub = ResolveSubsystem(WorldContext.Get());
	if (!Sub.IsValid())
	{
		OnFailure.Broadcast(TArray<FArcaneFriend>(), MakeNotReadyError());
		SetReadyToDestroy();
		return;
	}

	TWeakObjectPtr<UArcaneListFriendsAsync> Self(this);
	AsyncTask(ENamedThreads::AnyBackgroundThreadNormalTask, [Self, Sub]()
	{
		TArray<FArcaneFriend> Friends;
		FArcaneError Err;
		const bool bOk = Sub.IsValid() && Sub->ListFriends(Friends, Err);
		AsyncTask(ENamedThreads::GameThread, [Self, bOk, Friends = MoveTemp(Friends), Err]()
		{
			if (!Self.IsValid()) return;
			if (bOk) Self->OnSuccess.Broadcast(Friends, Err);
			else Self->OnFailure.Broadcast(Friends, Err);
			Self->SetReadyToDestroy();
		});
	});
}

// ── CreateLobbyAsync ────────────────────────────────────────────────────────

UArcaneCreateLobbyAsync* UArcaneCreateLobbyAsync::CreateLobbyAsync(UObject* WorldContextObject, int32 MaxPlayers, EArcaneLobbyVisibility Visibility, const FString& PayloadBase64)
{
	UArcaneCreateLobbyAsync* Node = NewObject<UArcaneCreateLobbyAsync>();
	Node->WorldContext = WorldContextObject;
	Node->MaxPlayersValue = MaxPlayers;
	Node->VisibilityValue = Visibility;
	Node->Payload = PayloadBase64;
	Node->RegisterWithGameInstance(WorldContextObject);
	return Node;
}

void UArcaneCreateLobbyAsync::Activate()
{
	TWeakObjectPtr<UArcaneSubsystem> Sub = ResolveSubsystem(WorldContext.Get());
	if (!Sub.IsValid())
	{
		OnFailure.Broadcast(FArcaneLobby(), MakeNotReadyError());
		SetReadyToDestroy();
		return;
	}

	const int32 MaxP = MaxPlayersValue;
	const EArcaneLobbyVisibility Vis = VisibilityValue;
	FString PayloadCopy = Payload;
	TWeakObjectPtr<UArcaneCreateLobbyAsync> Self(this);
	AsyncTask(ENamedThreads::AnyBackgroundThreadNormalTask, [Self, Sub, MaxP, Vis, PayloadCopy]()
	{
		FArcaneLobby Lobby;
		FArcaneError Err;
		const bool bOk = Sub.IsValid() && Sub->CreateLobby(MaxP, Vis, PayloadCopy, Lobby, Err);
		AsyncTask(ENamedThreads::GameThread, [Self, bOk, Lobby = MoveTemp(Lobby), Err]()
		{
			if (!Self.IsValid()) return;
			if (bOk) Self->OnSuccess.Broadcast(Lobby, Err);
			else Self->OnFailure.Broadcast(Lobby, Err);
			Self->SetReadyToDestroy();
		});
	});
}

// ── JoinLobbyByCodeAsync ────────────────────────────────────────────────────

UArcaneJoinLobbyByCodeAsync* UArcaneJoinLobbyByCodeAsync::JoinLobbyByCodeAsync(UObject* WorldContextObject, const FString& JoinCode, const FString& PayloadBase64)
{
	UArcaneJoinLobbyByCodeAsync* Node = NewObject<UArcaneJoinLobbyByCodeAsync>();
	Node->WorldContext = WorldContextObject;
	Node->Code = JoinCode;
	Node->Payload = PayloadBase64;
	Node->RegisterWithGameInstance(WorldContextObject);
	return Node;
}

void UArcaneJoinLobbyByCodeAsync::Activate()
{
	TWeakObjectPtr<UArcaneSubsystem> Sub = ResolveSubsystem(WorldContext.Get());
	if (!Sub.IsValid())
	{
		OnFailure.Broadcast(FArcaneLobby(), MakeNotReadyError());
		SetReadyToDestroy();
		return;
	}

	FString CodeCopy = Code;
	FString PayloadCopy = Payload;
	TWeakObjectPtr<UArcaneJoinLobbyByCodeAsync> Self(this);
	AsyncTask(ENamedThreads::AnyBackgroundThreadNormalTask, [Self, Sub, CodeCopy, PayloadCopy]()
	{
		FArcaneLobby Lobby;
		FArcaneError Err;
		const bool bOk = Sub.IsValid() && Sub->JoinLobbyByCode(CodeCopy, PayloadCopy, Lobby, Err);
		AsyncTask(ENamedThreads::GameThread, [Self, bOk, Lobby = MoveTemp(Lobby), Err]()
		{
			if (!Self.IsValid()) return;
			if (bOk) Self->OnSuccess.Broadcast(Lobby, Err);
			else Self->OnFailure.Broadcast(Lobby, Err);
			Self->SetReadyToDestroy();
		});
	});
}
