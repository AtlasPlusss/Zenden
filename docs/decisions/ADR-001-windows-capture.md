# ADR-001 — Windows capture diagnostic

Status **ACCEPTED**, 2026-12-11. The owner approved the Windows x64 MVP and
the native dependency for TASK-003.

This record describes the initial metadata diagnostic. TASK-006 subsequently
added a bounded, local [preview](../TESTING.md#interactive-capture-check).

## Decision

Use the [`windows` crate](https://github.com/microsoft/windows-rs) for Windows Graphics
Capture and Direct3D 11 in a single
Rust crate with a small Win32 window. Start with **Select and start**, the Windows
picker, a visible capture state and **Stop**. The diagnostic reports metadata and
timings from a selected source. Its consumer runs locally in the same process.
Use `windows` 0.62.2 with the matching `windows-future` 0.3.2 for the picker operation.
Pin the resolved dependency graph in Cargo.lock. Enable only the
WinRT, Win32 and Direct3D features required by the diagnostic. The upstream project
offers MIT and Apache-2.0 licensing. Win32/WinRT interop and resource lifetimes
belong behind the platform module boundary.

## Alternatives and trade-offs

| Option | Benefit | Cost |
| --- | --- | --- |
| [Windows Graphics Capture through `windows`](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture) | System picker for a window or display, capture indication and D3D11 surfaces | Zenden owns WinRT/Win32 interop, resize handling and resource cleanup |
| [Windows Graphics Capture through `windows-capture`](https://github.com/NiiightmareXD/windows-capture) | MIT wrapper with a higher-level API | Adds a dependency between Zenden and the platform. Picker, stop and surface ownership behavior still need verification for the chosen version |
| [DXGI Desktop Duplication](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/desktop-dup-api) | GPU-backed display updates with dirty-region data | Output-oriented capture with separate consent UI, cursor/rotation handling and recovery |

Start with Graphics Capture because the picker fits the approved consent model. Use
the Win32 window as the picker owner through `IInitializeWithWindow`. Check
`GraphicsCaptureSession::IsSupported`, handle picker cancellation separately from
failure, and keep the system capture border enabled. See the [Win32 samples](https://github.com/microsoft/Windows.UI.Composition-Win32-Samples).

## Frame and session contract

- The diagnostic supports one source at a time. `Idle → Selecting → Starting →
  Active → Stopping → Idle`. Picker cancellation returns to `Idle`. Closing the
  source, device loss and setup errors stop capture, release resources and expose
  a readable reason. A new attempt always requires explicit user action.
- Every activation gets a session identity. Stop is idempotent. Invalidate that
  identity before unregistering callbacks and closing the session and pool. The
  worker acknowledges shutdown after draining or invalidating in-flight work. The
  UI stays responsive and late callbacks cannot publish into a later session.
- Capture SDR BGRA8 for the diagnostic. Record actual content width and height in
  pixels, sequence and `SystemRelativeTime` relative to the first frame, in 100 ns
  units. Reject invalid dimensions and unsupported formats. A resize updates the
  pool and invalidates the previous geometry. Scope HDR handling to a later choice.
- Use a two-buffer capture pool and a single pending metadata slot. The latest
  sample replaces an unread sample. Count replacements separately from frames
  the platform may have dropped. Hold the D3D11 surface only during the source-frame
  lifetime. Any future pixel consumer needs an owned copy before the frame returns
  to the pool and an explicit size/stride contract. The diagnostic does no CPU
  pixel readback or recording. Bring up a 4096 × 2160 bound for the initial experiment,
  reject larger sources with a readable error and revisit it from actual needs.
- Log only dimensions, timestamps, rates, counters and sanitized errors. Keep
  source names, pixels and credentials out of traces.

## Hardware validation

On the audited Windows x64 machine, run Cargo format, check, clippy, test and build.
Use a benign test window and explicitly choose it in the picker. Verify the
cancel path, visible indicator, repeated start/stop, resize, source close and app
exit. Test the latest-sample slot with a deliberately slow consumer. Record actual
adapter, driver, frame size, sample rate, replacements, callback-to-consumer time
and start/stop behavior. Confirm that metadata stops after shutdown. Compare GPU
and process memory during repeated sessions before drawing performance conclusions.
Capture timing alone cannot establish end-to-end playback latency.
