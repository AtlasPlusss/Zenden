# Windows host work plan

Zenden will extend the Windows x64 desktop onto one or two phones or tablets.
Develop the Windows host first and use desktop receivers as stand-ins. The first
functional milestone is a Windows display that can be arranged independently and
receive a moved window, even when the PC has just one physical display.

## Reuse from the current implementation

| Existing work | Use for the Windows host | Limits and work to revisit |
| --- | --- | --- |
| `capture.rs` and the native picker | Reuse explicit selection, session cleanup, capture state and measurement. Use the existing path to test whether Windows Graphics Capture sees the test display. | Display lifecycle is a separate Windows concern. Compare direct IddCx frames if the picker path is unavailable or too costly. |
| `codec.rs` and the Media Foundation diagnostic | Reuse BGRA/NV12 conversion, encoder/decoder wrappers, timestamp checks and the 720p experiment as a baseline. | Retest text, color and latency at actual monitor modes. H.264 remains a candidate pending longer tests and distribution review. |
| `live.rs`, `preview.rs` and tests | Keep bounded queues, stale-frame handling, cancellation and timing as design and test references. | Replace the fixed 448 × 256, eight-FPS diagnostic preview with format settings per display. Measure copies before choosing the frame path. |
| Desktop receiver and synthetic TCP loopback | Reuse decoding, size limits, reconnect and regression tests with two simulated receivers. | The synthetic framing and unauthenticated loopback are diagnostics. Define device identity, authentication and encryption before streaming desktop pixels across devices. |
| Private pipe receiver in PR #3 | Use for a local cross-process stream and lifecycle comparison if validated and merged. | The pipe is a PC test. It remains separate from the eventual phone or tablet transport. |
| Capture control window | Keep explicit consent, visible state and error handling. | Add independent display identities, receiver states and Stop controls. |

## Order of work

1. **Record the Windows baseline.** Run `powershell -NoProfile -File windows/tools/Get-DisplayBaseline.ps1`
   in the interactive Windows session. Record screen count and rectangles, GPU
   drivers and available IddCx build artifacts before a driver test.
2. **Prove one virtual display in an isolated Windows test target.** Evaluate the
   official IddCx sample with matching SDK and WDK build versions. Agree on
   installation, signing and uninstall for that target before deployment. Verify
   that Windows lists a real extension, arrange it, move a benign window onto it,
   then remove it. Compare the initial and final topology and verify the original
   monitor remains usable. Keep the driver evaluation separate from the Rust host.
   Use the [IddCx lab](IDDCX-LAB.md) to compare independent display sources before
   and after rather than using the number of visible targets alone.
3. **Feed one virtual display to a desktop receiver.** Compare Windows Graphics
   Capture with direct IddCx frame delivery using the same content. Exercise the
   existing codec and receiver, check geometry and text, and measure latency and
   shutdown behavior. Switch between the physical and virtual source explicitly.
4. **Run two virtual displays independently.** Define stable identities,
   display-to-receiver mapping and resource limits. Move different windows to each
   display, verify the two receiver outputs, then disconnect either display while
   the other continues. Compare GPU, memory, CPU and latency against the first run.
5. **Connect physical mobile receivers after host validation.** The approved
   [Kotlin emulator diagnostic](../android/README.md) can validate decoding now.
   Use an authenticated, encrypted device transport after the PC can route two
   displays safely. The Windows milestones can be tested without mobile code.

## Initial machine findings

The development machine runs 64-bit Windows 11 Home, build 26300, and reports one
screen in the current desktop session, with desktop bounds of 1536 × 864. It has
an NVIDIA GTX 1650 and Intel UHD
Graphics, Visual Studio Community 2026 and Windows SDK headers for `10.0.26100.0`.
The standard Windows Kits `Include` and `Lib` directories did not contain `IddCx.h`
or `IddCxStub.lib`. This is a read-only baseline. A virtual display has yet to be
provisioned and verified.

Prepare a matching driver build environment and a suitable test target for the
single-display experiment. See [the official indirect display sample](https://learn.microsoft.com/en-us/samples/microsoft/windows-driver-samples/indirect-display-driver-sample/),
[Windows Driver Kit](https://learn.microsoft.com/en-us/windows-hardware/drivers/download-the-wdk)
and [driver signing documentation](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/driver-signing).
