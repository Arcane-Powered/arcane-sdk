// SPDX-License-Identifier: MIT OR Apache-2.0
using UnrealBuildTool;

public class ArcaneSampleTarget : TargetRules
{
	public ArcaneSampleTarget(TargetInfo Target) : base(Target)
	{
		Type = TargetType.Game;
		DefaultBuildSettings = BuildSettingsVersion.V2;
		ExtraModuleNames.Add("ArcaneSample");
	}
}
