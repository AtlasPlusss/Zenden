# Initial architecture assessment

## Zenden 2.0 target (approved 2026-12-28)

See [REDESIGN.md](REDESIGN.md) and [ADR-002](decisions/ADR-002-hardware-video-engine.md).
The extension pipeline becomes: MttVDD virtual monitor → Windows Graphics Capture
(D3D11 texture) → GPU BGRA→NV12 conversion → Media Foundation hardware encoder →
USB (adb forward) or Wi-Fi (UDP, TCP fallback) → Android `MediaCodec` low-latency
decode to a `SurfaceView`. The virtual monitor outlives transport drops for a
configurable grace period. The Rust engine is a library; Tauri 2 provides the desktop
and Android UIs. The sections below describe the original assessment.

The [product goal](PRODUCT.md) is Windows desktop extension onto up to two mobile
displays. The desktop streaming diagnostics described below validate the video path.

## Extended display boundary

Windows must discover, arrange and remove an independent display for each connected
receiver. Keep display lifecycle separate from capture, encoding and delivery. The
sender must maintain an explicit mapping from each Windows display to its receiver
so two devices can show different content and one can disconnect independently.
The [indirect display driver model](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/indirect-display-driver-model-overview)
is a candidate to evaluate. The chosen driver and frame acquisition design are open.

The owner approved the Windows x64 MVP and the native capture diagnostic.
The current implementation covers local capture metadata and preview, a separate synthetic
sender-to-receiver test and a same-process native H.264 experiment. See the
[loopback contract](PROTOCOL.md) and [codec results](TESTING.md#native-codec-experiment).
Codec, transport and receiver technology choices remain open.

## Approved desktop MVP scope

The owner approved a Rust desktop sender and a diagnostic desktop receiver on Windows
x64 before mobile development on 2026-12-11. Local controlled
testing comes before authenticated LAN operation. No Internet exposure or discovery
service is needed for the first experiment.

An explicit user action selects a capture source, starts a visible session, and permits
stop. A bounded pipeline carries timestamped frames through processing/encoding and
transport to a diagnostic decoder/renderer. Disconnect and stop release resources;
slow consumers cannot grow queues indefinitely. Start with modules in one crate if
adequate; split crates only when isolation or dependencies justify it. The engine must
be testable without the GUI. Scope approval does not select the critical technologies;
present their trade-offs and obtain required dependency/architecture approval first.

## Contracts required before implementation

- Frame: dimensions, stride, pixel format, timestamp clock, ownership and maximum size.
- Capture: source enumeration/selection, consent, start/stop, failures and release rules.
- Pipeline: capacity, stale-frame policy, cancellation and stage error propagation.
- Session: idle/starting/active/stopping/failed transitions, peer trust and shutdown.
- Wire: version, lengths, byte order, message limits, timeouts, framing and authentication.
- Metrics: stage durations and drops, including hardware and test-condition metadata.

## Technology decisions still open

| Area | Evaluation required | Gate |
| --- | --- | --- |
| Extended display | Evaluate IddCx, Windows display lifecycle, frame acquisition, signing and rollback | Prove one independent display, then two |
| Capture | Native Windows APIs versus maintained Rust adapters; consent, GPU, copy costs | Confirm first target and present trade-offs |
| Media | Hardware/software codec and format options; latency, license, receiver support | Present benchmark plan and license implications |
| Transport | Established TCP/UDP/QUIC/WebRTC approaches; trust, encryption, complexity | Define trust model and local test limits |
| Desktop UI | Native/Rust UI choices; lifecycle integration, accessibility, distribution | Demonstrate engine boundary first |
| Packaging | Toolchain/native prerequisites and distribution requirements | Only after a runnable slice exists |

The [desktop evaluation](DESKTOP-EVALUATION.md) compares the current candidates and
records prerequisite checks. [ADR-001](decisions/ADR-001-windows-capture.md) defines
the first capture dependency and defines frame ownership, cancellation and the
diagnostic acceptance checks. `windows/src/capture.rs` owns the Direct3D device, frame pool,
session and bounded metadata slot. `windows/src/preview.rs` owns a throttled staging copy
and produces small, owned BGRA images. `windows/src/desktop.rs` owns the picker, controls
and preview painting. The live worker consumes the newest reduced image, shares
the native H.264 transform code with the synthetic diagnostic and returns an owned
decoded image. The two handoff slots each keep at most one pending image. The
encoder, decoder and their COM runtime stay on the worker thread. Resizing
invalidates old outputs using a generation check. Stop cancels the queue and
retires the worker before another capture session can start. The experiment runs
within the process.

The [Kotlin diagnostic receiver](../android/README.md) consumes the same synthetic
H.264 access units on the Android emulator through an ADB loopback forward. It
validates decoder interoperability while virtual display creation stays on Windows.
The [USB preview](../android/README.md#use-one-android-device-as-a-windows-display-over-usb)
uses the same encoder and Kotlin decoder for live content. Each outgoing session owns a capture, codec worker, ADB
forward and target. An ADB serial identifies the device independently of graph order.
Extensions share one reference-counted adapter. Its output count is fixed at startup
using a temporary option.txt for groups. Each stream reserves a different GDI name.
The adapter is released with the last extension. The elevated helper starts
with Windows app consent and can create subsequent groups until the app exits.
When capacity grows, streams retain their authenticated sockets as capture
rebinds to new virtual outputs. Windows may rearrange application windows. Manual sharing requires an explicit selection.
Default builds use the separately installed VirtualDrivers x64 26.12.3 package.
Extended mode checks the installed DLL digest and launches a windowless elevated
helper to hold the software-device handle. Only opt-in sample builds stage a driver.
Automatic capture matches the active adapter path to Zenden and excludes both
baseline displays and outputs already assigned to other sessions. A temporary 720p mode is preferred at 59–60 Hz. The helper
watches the parent process and the session stop event. The Android screen-sharing service uses explicit
MediaProjection consent and a foreground notification. Windows decodes the phone's
AVC frames into a latest-only preview using the same authenticated ADB transport.
The Android receiver keeps its Activity and video surface during rotation. The
phone-sharing service can replace its encoder surface on the existing virtual
display and notify Windows of a geometry change without replacing the USB session.
The separate diagnostics use the Windows picker. This preview is built for owner acceptance on Windows
and Android.

## Acceptance proposal

Demonstrate one explicitly selected source reaching a diagnostic receiver, user stop,
visible state, bounded memory behavior, disconnect recovery and documented measurements.
Set numerical latency/FPS/quality goals only after baseline measurement on named hardware.
LAN use requires an accepted trust/authentication design; a phone is not required.

Local Wi-Fi uses Android Keystore for the TLS server identity and Windows
Schannel for the client. Explicit approval on Android binds the peer fingerprint to a short-lived
session key. Users compare the session confirmation text on both screens.
The transport reuses the device graph and video workers. Its initial profile
supports Windows sharing, extension and Android sharing with platform consent.
