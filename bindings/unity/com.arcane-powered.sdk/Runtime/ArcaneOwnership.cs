// SPDX-License-Identifier: MIT OR Apache-2.0
namespace ArcanePowered
{
    /// <summary>No "not owned" value: <see cref="Arcane.Init(string)"/> fails with <see cref="ArcaneErrorCode.NotOwned"/> instead.</summary>
    public enum ArcaneOwnership
    {
        NotInitialized = -1,

        Owned = 0,

        DrmDisabled = 1,
    }
}
