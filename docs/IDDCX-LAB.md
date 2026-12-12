# Single-display IddCx lab

TASK-011 evaluates Microsoft's single-monitor indirect display sample in isolation.
The Rust host, Android receiver and production driver design stay independent of
this experiment. The sample enumerates a single monitor and exercises display
callbacks. It discards frames and serves to validate Windows topology first.
[Microsoft sample overview](https://learn.microsoft.com/en-us/samples/microsoft/windows-driver-samples/indirect-display-driver-sample/)

## Verify the Windows topology

Run the following in the interactive Windows session before adding the test
display, while it is active, and again after removing it:

```powershell
powershell -NoProfile -File windows/tools/Get-DisplayTopology.ps1
```

The report uses Windows active display paths. `ActivePathCount` counts routes to
targets. `IndependentSourceCount` counts distinct desktop sources, so adding a
mirrored target alone does not satisfy the acceptance test. Source and target IDs
are suitable for comparing snapshots of the current session. They are not product
device identifiers. The `IsIndirectVirtual` flag matches Windows output technology
17. The sample or another indirect implementation can report a different
connector type. Use the independent source count and successful window movement
to verify an extension. [QueryDisplayConfig](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-querydisplayconfig)
· [Output technology](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/ne-wingdi-displayconfig_video_output_technology)

The starting PC reported one active path, one independent source and no indirect
virtual path. Windows reported the source mode as 1920 × 1080 at coordinate
`(0, 0)`. The existing inventory's 1536 × 864 figure came from the desktop bounds
visible to the .NET process. Use the native report to compare source modes.

## Lab acceptance

1. Build the official sample with the SDK and WDK versions pinned by its checkout.
   Record the toolchain and the exact build result separately from any deployment.
2. Use an approved isolated Windows target for driver installation. Record the
   package identity, signing policy and the rollback route before installation.
3. Compare the baseline with the sample active. Choose **Extend** in Windows,
   confirm a new independent source, and move a benign test window onto it.
4. Remove the test display and confirm that the active topology returns to its
   baseline and the original screen remains usable. Record the observed results.

The probe is read-only. No OS configuration change is needed to take a snapshot.

Save all three reports from the same interactive Windows session. Use a temporary
folder for the files and substitute each output path at the corresponding stage:

```powershell
powershell -NoProfile -File windows/tools/Get-DisplayTopology.ps1 | Set-Content before.json
# Repeat while extended into extended.json and after removal into restored.json.
powershell -NoProfile -File windows/tools/Test-DisplayExtension.ps1 -Baseline before.json -Extended extended.json -Restored restored.json
```

The comparison requires one new source and target with separate desktop bounds,
preserves the original routes while extended, and checks their exact bounds after
removal. It passed with the native single-display snapshot plus a simulated
extension and rejected simulated cloning, overlapping bounds and failed removal.
Move an actual window onto the new display and verify the receiver still shows
it. Snapshot validation does not establish capture or rendering by itself.

## Reproduce the x64 Release build

- Checked out Microsoft's `video/IndirectDisplay` sample at revision
  `bc620750290b6bd463a8168ade5e54255ab9cac7` in a temporary directory. Its WIL
  submodule was checked out at `3c00e7f1d8cf9930bbb8e5be3ef0df65c84e8928`.
- Restore the SDK base, SDK x64 and WDK x64 NuGet packages pinned to
  `10.0.28000.3231` under the sample checkout's `packages` directory. Use the
  matching WDK Visual Studio integration, x64 C++ tools and Spectre libraries.
- On the development PC, the VS 2026 WDK MSBuild integration and Spectre
  libraries were staged outside the VS installation. This used the official VS
  Installer catalog payloads for `Microsoft.VisualStudio.WindowsDriverKit.Build`
  (`18.8.11829.241`) and the `Microsoft.VC.14.51.CRT.x64` Desktop and OneCore
  `spectre.base` packages (`14.51.36247`), verified against their catalog hashes.
  The overlay contains a copy of VS's `MSBuild\Microsoft\VC\v180` combined
  with the integration payload's `PlatformToolsets` in their corresponding
  architecture directories. The Spectre directories are the extracted
  `lib\spectre\x64` and `lib\spectre\onecore\x64` for the installed
  MSVC `14.51.36231` toolset.

```powershell
powershell -NoProfile -File windows/tools/Build-IddCxSample.ps1 -SampleRoot $sample
# With the temporary toolset and library directories instead of installed components:
powershell -NoProfile -File windows/tools/Build-IddCxSample.ps1 -SampleRoot $sample -TargetsOverlay $overlay -DesktopSpectreLibraries $desktopSpectre -OneCoreSpectreLibraries $oneCoreSpectre
```

The clean build passed with the temporary overlay and generated
`IddSampleDriver.dll`, `IddSampleDriver.inf` and `iddsampledriver.cat` under
`video/IndirectDisplay/IddSampleDriver/x64/Release/IddSampleDriver/`.
Inf2Cat reported zero errors and warnings. MSBuild warned that temporary output
paths can affect incremental builds. The artifacts are unsigned. The lab still
requires an approved isolated Windows target for signing, deployment and actual
topology validation.
[Pinned sample](https://github.com/microsoft/Windows-driver-samples/tree/bc620750290b6bd463a8168ade5e54255ab9cac7/video/IndirectDisplay)
· [WDK NuGet installation](https://learn.microsoft.com/en-us/windows-hardware/drivers/install-the-wdk-using-nuget)
