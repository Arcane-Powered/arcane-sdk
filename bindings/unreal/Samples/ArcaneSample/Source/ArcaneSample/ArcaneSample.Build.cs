// SPDX-License-Identifier: MIT OR Apache-2.0
using UnrealBuildTool;

public class ArcaneSample : ModuleRules
{
	public ArcaneSample(ReadOnlyTargetRules Target) : base(Target)
	{
		PCHUsage = PCHUsageMode.UseExplicitOrSharedPCHs;

		PublicDependencyModuleNames.AddRange(new string[]
		{
			"Core",
			"CoreUObject",
			"Engine",
			"ArcanePowered"
		});
	}
}
