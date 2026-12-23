# Arcane Powered SDK

Ownership, playtime, achievements, friends and lobbies from
[Arcane Powered](https://arcane-powered.com), as a static C# API over the native
SDK.

```csharp
using ArcanePowered;

void Start()
{
    // The ownership check already ran, before this scene loaded.
    if (!Arcane.IsInitialized)
    {
        ShowBlocked(ArcaneRuntime.InitializationError);
        return;
    }

    Arcane.Achievements.Unlock("first-blood");   // idempotent
}
```

## Setup

1. **Build the native plugin** into this project — the package is C# only:

   ```bash
   bindings/unity/build-plugins.sh /path/to/this/project
   ```

   from a clone of [arcane-sdk](https://github.com/Arcane-Powered/arcane-sdk).
   Then restart the Editor: a native library is loaded once per session.

2. **Declare your game id** in code, from the Arcane portal:

   ```csharp
   [RuntimeInitializeOnLoadMethod(RuntimeInitializeLoadType.SubsystemRegistration)]
   private static void DeclareArcaneGame() => Arcane.DeclareGame("your-game-id");
   ```

3. Run the **Arcane Powered desktop app**, signed in to an account that owns the
   title.

## What runs by itself

`ArcaneRuntime` initialises before the first scene, counts frames, reports the
resolution and quality preset, pumps lobby events onto the main thread, and ends
the play session on quit — and when you leave play mode, which the Editor
otherwise treats as a game that never stopped. Each automatic job except the
ownership check is a checkbox in Project Settings. To run the check yourself, do
not declare a game.

## Titles sold without DRM

There is nothing to do: Arcane adds a proof file to the install folder. Without
Arcane the game still runs, `Arcane.DisconnectedReason` says why, and online
calls and saves fail. Keep your own local save. A copy sold outside Arcane has
no proof file.

## Where to look next

- **Samples** — *Quick start* and *Lobbies*, importable from the Package Manager.
- **Full documentation** — [docs.arcane-powered.com/sdk](https://docs.arcane-powered.com/sdk).
- **Diagnostics** — **Tools ▸ Arcane Powered ▸ Log diagnostics**.
