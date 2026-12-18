// SPDX-License-Identifier: MIT OR Apache-2.0
#pragma once

#include "CoreMinimal.h"
#include "ArcaneTypes.generated.h"

UENUM(BlueprintType)
enum class EArcaneErrorCode : uint8
{
	None = 0,
	Unknown,
	PluginMissing,
	NotInitialized,
	InvalidArgument,
	MissingGameId,
	InvalidGameId,
	TicketMissing,
	TicketExpired,
	TicketInvalid,
	DeviceMismatch,
	ClockRollback,
	NotOwned,
	AccessExpired,
	NotReleased,
	DemoBuildRequired,
	NetworkRequired,
	NotAuthenticated,
	ArcaneUnavailable,
	FeatureUnavailable,
	UnknownAchievement,
	LobbyNotFound,
	LobbyFull,
	LobbyClosed,
	NotFriends,
	NotHost,
	UserNotFound,
	AlreadyFriends,
	NotInLobby,
	NoOpenSession,
	RateLimited,
	SlotInvalid,
	SlotTooLarge,
	TooManySlots,
	Offline,
	Conflict,
	Quota,
	Internal
};

/** Structured SDK failure returned as a value (matching Rust and Unity). */
USTRUCT(BlueprintType)
struct ARCANEPOWERED_API FArcaneError
{
	GENERATED_BODY()

	UPROPERTY(BlueprintReadOnly, Category = "Arcane")
	EArcaneErrorCode Code = EArcaneErrorCode::None;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane")
	FString CodeName;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane")
	FString Message;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane")
	FString Hint;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane")
	bool bRetryable = false;

	bool IsError() const { return Code != EArcaneErrorCode::None; }

	static FArcaneError Ok() { return FArcaneError(); }
	static EArcaneErrorCode ParseCode(const FString& WireCode);
};

UENUM(BlueprintType)
enum class EArcaneOwnershipStatus : uint8
{
	Unknown = 0,
	Owned,
	DrmDisabled
};

USTRUCT(BlueprintType)
struct ARCANEPOWERED_API FArcaneAchievement
{
	GENERATED_BODY()

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Achievements")
	FString Key;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Achievements")
	FString Title;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Achievements")
	FString Description;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Achievements")
	FString IconUrl;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Achievements")
	bool bHidden = false;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Achievements")
	bool bUnlocked = false;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Achievements")
	int64 UnlockedAtUnix = 0;
};

UENUM(BlueprintType)
enum class EArcaneSaveSyncState : uint8
{
	Synced = 0,
	Syncing,
	Conflict,
	Offline,
	Quota
};

USTRUCT(BlueprintType)
struct ARCANEPOWERED_API FArcaneSaveSlot
{
	GENERATED_BODY()

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Saves")
	FString Slot;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Saves")
	int64 SizeBytes = 0;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Saves")
	FString UpdatedAt;
};

USTRUCT(BlueprintType)
struct ARCANEPOWERED_API FArcaneSaveStatus
{
	GENERATED_BODY()

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Saves")
	EArcaneSaveSyncState State = EArcaneSaveSyncState::Synced;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Saves")
	bool bCloudEnabled = false;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Saves")
	FString Message;
};

USTRUCT(BlueprintType)
struct ARCANEPOWERED_API FArcaneFriend
{
	GENERATED_BODY()

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Friends")
	FString UserId;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Friends")
	FString Pseudo;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Friends")
	bool bOnline = false;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Friends")
	bool bInGame = false;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Friends")
	bool bJoinable = false;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Friends")
	FString LobbyId;
};

UENUM(BlueprintType)
enum class EArcaneLobbyVisibility : uint8
{
	Friends = 0,
	Code = 1,
	FriendsAndCode = 2,
	Public = 3
};

/** What happens to a lobby when its host leaves, or their play session ends. CloseLobby always ends it. */
UENUM(BlueprintType)
enum class EArcaneHostLeave : uint8
{
	/** The lobby ends: every member gets LobbyClosed. The default. */
	Close = 0,
	/** The longest-standing member becomes host (MemberLeft, then HostChanged); LobbyClosed when nobody is left. */
	Transfer = 1
};

USTRUCT(BlueprintType)
struct ARCANEPOWERED_API FArcaneLobbyMember
{
	GENERATED_BODY()

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Lobbies")
	FString UserId;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Lobbies")
	FString Pseudo;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Lobbies")
	FString PayloadBase64;
};

USTRUCT(BlueprintType)
struct ARCANEPOWERED_API FArcaneLobby
{
	GENERATED_BODY()

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Lobbies")
	FString LobbyId;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Lobbies")
	FString JoinCode;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Lobbies")
	FString HostUserId;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Lobbies")
	FString HostPayloadBase64;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Lobbies")
	int32 MaxPlayers = 0;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Lobbies")
	TArray<FArcaneLobbyMember> Members;

	/** Close when the desktop app does not say. */
	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Lobbies")
	EArcaneHostLeave HostLeave = EArcaneHostLeave::Close;
};

UENUM(BlueprintType)
enum class EArcaneLobbyEventType : uint8
{
	Unknown = 0,
	Invite,
	MemberJoined,
	MemberLeft,
	LobbyClosed,
	LobbyUpdated,
	Resync,
	/** The host left a Transfer lobby: UserId is the new host. The coop network closed with the reason host_changed; open it again on the same lobby. */
	HostChanged
};

USTRUCT(BlueprintType)
struct ARCANEPOWERED_API FArcaneLobbyEvent
{
	GENERATED_BODY()

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Lobbies")
	EArcaneLobbyEventType Type = EArcaneLobbyEventType::Unknown;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Lobbies")
	FString LobbyId;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Lobbies")
	FString UserId;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Lobbies")
	FString Pseudo;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Lobbies")
	FString JoinCode;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Lobbies")
	FString PayloadBase64;
};

UENUM(BlueprintType)
enum class EArcaneNetChannel : uint8
{
	Reliable = 0,
	Unreliable = 1
};

USTRUCT(BlueprintType)
struct ARCANEPOWERED_API FArcaneNetMessage
{
	GENERATED_BODY()

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Net")
	int32 Peer = 0;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Net")
	EArcaneNetChannel Channel = EArcaneNetChannel::Reliable;

	UPROPERTY(BlueprintReadOnly, Category = "Arcane|Net")
	TArray<uint8> Data;
};
