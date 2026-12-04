// SPDX-License-Identifier: MIT OR Apache-2.0
using UnrealBuildTool;

public class ArcaneSampleEditorTarget : TargetRules
{
	public ArcaneSampleEditorTarget(TargetInfo Target) : base(Target)
	{
		Type = TargetType.Editor;
		DefaultBuildSettings = BuildSettingsVersion.V2;
		ExtraModuleNames.Add("ArcaneSample");
	}
}
