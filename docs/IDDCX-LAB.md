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

## Build progress

- Checked out Microsoft's `video/IndirectDisplay` sample at revision
  `bc620750290b6bd463a8168ade5e54255ab9cac7` in a temporary directory. Its WIL
  submodule was checked out at `3c00e7f1d8cf9930bbb8e5be3ef0df65c84e8928`.
- That revision's `packages.config` and `Directory.Build.props` pin SDK and WDK
  NuGet packages to `10.0.28000.3231`. The x64 SDK architecture package restored,
  but the base SDK and x64 WDK package downloads did not complete.
- Visual Studio Community 2026 MSBuild found the sample project. The build was
  **BLOCKED** by `MSB8020: WindowsUserModeDriver10.0` with the incomplete WDK
  setup. No driver binary or catalog was verified. No driver was installed or
  loaded, and the display topology did not change.

Restore the pinned packages following the sample's build instructions. Retry the
following from the pinned upstream checkout after the matching tools are present:

```powershell
msbuild video/IndirectDisplay/IddSampleDriver/IddSampleDriver.vcxproj /t:Build /p:Configuration=Release /p:Platform=x64 /p:SignMode=Off /p:RunInf2Cat=false
```

This command checks compilation and linking. Test deployment is a separate step
with a signed package and an approved isolated Windows target.
[Pinned sample](https://github.com/microsoft/Windows-driver-samples/tree/bc620750290b6bd463a8168ade5e54255ab9cac7/video/IndirectDisplay)
· [WDK NuGet installation](https://learn.microsoft.com/en-us/windows-hardware/drivers/install-the-wdk-using-nuget)
