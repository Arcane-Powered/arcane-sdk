# Arcane Powered — Unreal Engine Plugin

Native C++ and Blueprint plugin for Unreal Engine (**UE 4.27 → UE 5.x**) on **Windows (Win64)**, **macOS (Universal x64 + arm64)**, and **Linux (x86_64 / Steam Deck)**.

## What is included

- `ArcanePowered/` — Runtime plugin (`UArcaneSubsystem`, Blueprint structs/enums, non-blocking `UBlueprintAsyncActionBase` nodes, dynamic C ABI loader with zero CRT/engine coupling).
- `Samples/ArcaneSample/` — Ready-to-open Unreal sample project exercising ownership, achievements, cloud saves (32 MiB / 8 slots), friends, P2P lobbies, and coop net via Blueprint and console commands (`ArcaneStatus`, `ArcaneSave`, `ArcaneLoad`, `ArcaneUnlock`, `ArcaneCreateLobby`, …).
- `build-plugins.sh` — Builds the Rust native library (`x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`, universal macOS) and stages it inside `ArcanePowered/Source/ThirdParty/ArcaneSDK/Binaries/`.

## Quick install

1. Download `arcane-sdk-unreal-plugin.zip` from the latest GitHub Release (or copy `bindings/unreal/ArcanePowered/` and run `bindings/unreal/build-plugins.sh`).
2. Extract `ArcanePowered/` into `<YourProject>/Plugins/ArcanePowered/`.
3. Enable **Arcane Powered SDK** in *Edit → Plugins* and restart the editor.
4. Access `UArcaneSubsystem` from C++ (`GetGameInstance()->GetSubsystem<UArcaneSubsystem>()`) or Blueprint (**Get ArcaneSubsystem** / **Arcane** async nodes).

## Starting the SDK

Declare your game id in code, before `Super::Init()` in your game instance:

```cpp
UArcaneSubsystem::DeclareGame(TEXT("your-game-id"));
```

A Blueprint-only project calls `TryInitialize` with the id instead.

Then block the game on any failure. A disconnected DRM-free client is initialised, so it plays.

```cpp
UArcaneSubsystem* Arcane = GetGameInstance()->GetSubsystem<UArcaneSubsystem>();
if (!Arcane || !Arcane->IsInitialized())
{
    ShowBlocked();
    return;
}
```

## Titles sold without DRM

There is nothing to do: Arcane adds a proof file to the install folder. Without
Arcane the game still runs, `GetDisconnectedReason` says why, and online calls
and saves fail. Keep your own local save. A copy sold outside Arcane has no
proof file.

## Fab packaging

`ArcanePowered/` includes `Config/FilterPlugin.ini` and `Resources/Icon128.png` and follows Epic Fab's plugin layout. To build a Fab-ready archive:

```bash
bindings/unreal/build-plugins.sh --package-fab "$(pwd)/ArcanePowered-Fab.zip"
```

Full guide: [documentation/engines/unreal.mdx](../../documentation/engines/unreal.mdx).
