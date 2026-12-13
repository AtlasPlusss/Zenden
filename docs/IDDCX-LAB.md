# Single-display IddCx lab

TASK-011 evaluates Microsoft's indirect display sample in isolation. The pinned
upstream sample announces three monitors. The lab patch reduces that count to one
so the experiment targets a single additional display. The sample discards frames.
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
Move an actual window onto the new display and verify the receiver shows it.

## Reproduce the x64 Release build

- Checked out Microsoft's `video/IndirectDisplay` sample at revision
  `bc620750290b6bd463a8168ade5e54255ab9cac7` in a temporary directory. Its WIL
  submodule was checked out at `3c00e7f1d8cf9930bbb8e5be3ef0df65c84e8928`.
- In a dedicated checkout at that revision, apply the lab patch before building.
  The patch changes the count in both the adapter capability and monitor arrival
  loop through the sample's shared constant.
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
$patch = (Resolve-Path windows/tools/iddcx-one-monitor.patch).Path
git -C $sample apply --check --unidiff-zero $patch
git -C $sample apply --unidiff-zero $patch
powershell -NoProfile -File windows/tools/Build-IddCxSample.ps1 -SampleRoot $sample
# With the temporary toolset and library directories instead of installed components:
powershell -NoProfile -File windows/tools/Build-IddCxSample.ps1 -SampleRoot $sample -TargetsOverlay $overlay -DesktopSpectreLibraries $desktopSpectre -OneCoreSpectreLibraries $oneCoreSpectre
```

The clean build passed with the temporary overlay and generated
`IddSampleDriver.dll`, `IddSampleDriver.inf` and `iddsampledriver.cat` under
`video/IndirectDisplay/IddSampleDriver/x64/Release/IddSampleDriver/`.
Inf2Cat reported zero errors and warnings. MSBuild warned that temporary output
paths can affect incremental builds. The next section produces a signed package
from these build outputs for the isolated Windows target.
[Pinned sample](https://github.com/microsoft/Windows-driver-samples/tree/bc620750290b6bd463a8168ade5e54255ab9cac7/video/IndirectDisplay)
· [WDK NuGet installation](https://learn.microsoft.com/en-us/windows-hardware/drivers/install-the-wdk-using-nuget)

## Prepare a signed test package

Run the package helper on the build machine after the x64 Release build. Choose a
new output directory outside the repository.

```powershell
powershell -NoProfile -File windows/tools/New-IddCxLabPackage.ps1 -SampleRoot $sample -WdkPackages "$sample/packages" -OutputDirectory $package
```

The helper creates a 30-day code-signing certificate in the current user's
personal store, signs the DLL, regenerates the catalog and signs that catalog.
It exports the public certificate with the signed package, prints SHA-256 hashes
and removes the temporary certificate and key from the signing store. The output
directory contains the four files to transfer to the isolated target. Verify their
hashes after transfer. [Microsoft test-signing guide](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/test-signing)

## Package a driver for a regular PC

The lab package uses a self-signed certificate. Windows reports 0x800B0109
when the package chains to a root it does not trust. Zenden checks the embedded
INF and catalog with SetupAPI before asking for administrator consent. The
check does not import certificates or alter Windows security settings.

To build a handoff for a regular PC, use a Microsoft-signed package of the
same IddCx driver and hardware ID. Set `ZENDEN_DISPLAY_DRIVER` to the folder
containing the signed INF, DLL, catalog and license before building Zenden.
The original `ZENDEN_TEST_DRIVER` option is still available for the isolated
guest. The signing certificate is handled through the guest setup below. See
[Microsoft driver signing options](https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/driver-signing-offerings).

## Exercise the package in the Windows guest

1. Take a VM checkpoint before preparing the guest. From an elevated prompt
   **inside the guest**, import the public certificate in the local computer's
   Trusted Root Certification Authorities and Trusted Publishers stores and
   configure test signing. Restart the guest. Then run the topology probe for
   the baseline from the interactive desktop.
   [Microsoft deployment and guest preparation](https://learn.microsoft.com/en-us/windows-hardware/drivers/develop/test-a-driver-package-manual-deployment)
2. Stage the signed INF using `pnputil /add-driver IddSampleDriver.inf` from the
   package directory. Save the published `oem*.inf` name printed by PnPUtil.
   Use the guest's WDK DevGen to create one temporary device:
   `devgen /add /bus SWD /instanceid ZendenIddCxLab /hardwareid "Root\IddSampleDriver"`.
   Record the instance ID printed by DevGen. Confirm that it is started and
   bound to the staged INF using `pnputil /enum-devices /instanceid <id> /drivers`.
   [DevGen syntax](https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/devgen-command-syntax)
   · [PnPUtil syntax](https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/pnputil-command-syntax)
3. Select **Extend** in Windows, save the extended topology, then move a benign
   window to the additional display. Use Zenden's [private receiver check](TESTING.md#private-live-receiver)
   and explicitly pick the added display. Verify that the moved window is visible
   in the receiver, then press **Stop** and check that reception ends.
4. Remove the exact device with `devgen /remove <id>`, then run
   `pnputil /delete-driver <published-inf>`. Save the restored topology and
   compare all three reports. Restore the guest checkpoint to undo the remaining
   test-signing and certificate configuration.

Receiver stop and test device removal are separate actions in this lab. Product
acceptance requires Stop to remove the session's display as well.
