// SPDX-License-Identifier: MIT OR Apache-2.0
using System.IO;
using UnrealBuildTool;

public class ArcanePowered : ModuleRules
{
	public ArcanePowered(ReadOnlyTargetRules Target) : base(Target)
	{
		PCHUsage = PCHUsageMode.UseExplicitOrSharedPCHs;

		PublicDependencyModuleNames.AddRange(new string[]
		{
			"Core",
			"CoreUObject",
			"Engine",
			"Json",
			"JsonUtilities"
		});

		PrivateDependencyModuleNames.AddRange(new string[]
		{
			"Projects"
		});

		string ThirdPartyRoot = Path.Combine(ModuleDirectory, "..", "ThirdParty", "ArcaneSDK");
		string IncludePath = Path.Combine(ThirdPartyRoot, "Include");
		if (Directory.Exists(IncludePath))
		{
			PublicIncludePaths.Add(IncludePath);
		}

		// Stage the platform native library when present so packaged builds always ship it.
		// The plugin loads it dynamically via FPlatformProcess::GetDllHandle (C ABI), so it
		// stays decoupled from engine version and CRT toolchain differences.
		string BinariesRoot = Path.Combine(ThirdPartyRoot, "Binaries");
		if (Target.Platform == UnrealTargetPlatform.Win64)
		{
			string DllPath = Path.Combine(BinariesRoot, "Win64", "arcane_sdk.dll");
			if (File.Exists(DllPath))
			{
				RuntimeDependencies.Add("$(BinaryOutputDir)/arcane_sdk.dll", DllPath);
				PublicDelayLoadDLLs.Add("arcane_sdk.dll");
			}
		}
		else if (Target.Platform == UnrealTargetPlatform.Mac)
		{
			string DylibPath = Path.Combine(BinariesRoot, "Mac", "libarcane_sdk.dylib");
			if (File.Exists(DylibPath))
			{
				RuntimeDependencies.Add("$(BinaryOutputDir)/libarcane_sdk.dylib", DylibPath);
			}
		}
		else if (Target.Platform == UnrealTargetPlatform.Linux)
		{
			string SoPath = Path.Combine(BinariesRoot, "Linux", "libarcane_sdk.so");
			if (File.Exists(SoPath))
			{
				RuntimeDependencies.Add("$(BinaryOutputDir)/libarcane_sdk.so", SoPath);
			}
		}
	}
}
