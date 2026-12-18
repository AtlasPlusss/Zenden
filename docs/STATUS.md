# Project status — 2026-12-11

## Verified initial state

- Repository/root: C:/Users/benja/Desktop/ATLAS/zendenProject/Zenden.
- OS: Windows 11 Home, version 10.0.26300, 64-bit; PowerShell session.
- Initial files: .git only; no source, Cargo.toml/Cargo.lock, toolchain file, tests or CI.
- Initial Git: unborn main, no commits, no pending files, one primary worktree.
- Remote: origin at https://github.com/AtlasPlusss/Zenden.git. Read-only ls-remote
  succeeded and returned no advertised refs. Nothing was fetched, pushed or published.
- Git 2.55.0.windows.2; Rust 1.97.0 (2d8144b78 2026-07-07);
  Cargo 1.97.0 (c980f4866 2026-06-30).
- Active/default toolchain: stable-x86_64-pc-windows-msvc; installed target: same.
- Installed components: cargo, rustc, rust-std, rust-docs, rustfmt, clippy.
- Git identity exists; no credentials or identity configuration was changed.
- git/rustc/cargo/rustup/code/codex found. cl/link/cmake/ffmpeg were not resolved on
  the current PATH; that alone does not prove they are uninstalled.
- vswhere located a Visual Studio 18 Community installation with x64/x86 C++ tools.
- A temporary standalone Rust executable compiled and ran successfully using rustc.
  It printed "zenden toolchain probe". This verifies a basic native compile/link/run,
  not Zenden, media SDKs, GPU support, capture permissions or application functionality.
- Probe artifacts remain outside the repository in the session temp directory.
- Official collaboration tools support real subagents; four concurrent slots including
  Master are available. Filesystem/network access is enabled. No external publication
  authorization follows from tool access. No Orca worker was launched.

## Foundation work

Created central instructions and root discovery reference, README, minimal target/debug
artifact ignores, architecture/MVP proposal, roadmap, task register, validation strategy
and worktree registry. No app or dependency has been introduced. Critical technology
choices are deliberately still proposals, as required by the owner mandate.

Foundation work is COMPLETED. Initial documentation baseline: 3cec855. main remains
at that baseline; develop contains the owner-approved MVP scope (fb3ddd7), verified
Gitflow corrections and independent QA report (cdafb31), integrated with --no-ff
merges 3d134c4 and 602e6fb. main/develop initialization was not a software release.
No later main integration, push or tag occurred. The QA worktree and both merged
temporary branches were safely removed after clean-state/ancestry verification.
This closeout is recorded on docs/task-001-foundation-closeout and merged to develop;
resolve the final closeout commit with Git rather than a self-referential hash.

Owner decision, 2026-12-11: Windows x64 with Rust sender and a desktop diagnostic
receiver is approved before mobile development. Capture/codec/UI/transport choices
remain open. Scope approval does not approve critical dependencies or select a stack.

## Foundation validation snapshot

| Check | Result | Evidence/limit |
| --- | --- | --- |
| Initial Git/remote/toolchain audit | PASSED | Commands described above |
| Standalone MSVC Rust compile/link/run | PASSED | Temporary executable ran successfully |
| Documentation links/whitespace | PASSED | Local file links and git diff --check; rechecked after integration |
| Independent foundation review | PASSED | /root/foundation_qa report cdafb31; two P2 rule omissions corrected and verified |
| Git integration and cleanup | PASSED | --no-ff merges, ancestry and clean QA worktree checks; no forced operations |
| Zenden fmt/check/clippy/tests/release | NOT_EXECUTED | No Cargo project exists |
| Capture, codecs, rendering, streaming, security runtime, performance | NOT_EXECUTED | No implementation; no capture was initiated |

## Risks and next steps

Detailed product requirements, numeric performance targets, codec, transport,
receiver UI and peer trust contracts remain open.
Windows x64 and the sender/diagnostic-receiver scope are approved. TASK-002 compared
capture, codec, transport and UI options and verified the local Windows prerequisites.
`GraphicsCaptureSession.IsSupported()` returned `True` without starting a capture.
See the [evaluation](DESKTOP-EVALUATION.md) for the SDK, GPU and validation evidence.
The owner approved the [capture dependency and design](decisions/ADR-001-windows-capture.md).
TASK-003 implemented the Windows capture diagnostic with an explicit picker, Stop
control and a bounded metadata queue. `cargo fmt`, `cargo check`, strict Clippy,
two unit tests, the release build and an idle startup/shutdown smoke check passed.
The owner reported that the capture diagnostic works. Individual interactive
scenarios such as resize and teardown were not reported separately.
TASK-004 verified 30 synthetic 320 × 180 BGRA8 frames over loopback, totaling
6,912,000 payload bytes in a 20.6 ms release run. Five automated tests and strict
Clippy passed. The timing covers generation, local TCP and verification, without
live capture, a codec or rendering. See the [loopback contract](PROTOCOL.md).
TASK-005 tested the owner-approved Media Foundation H.264 candidate on 2026-12-12.
The release run decoded all 30 synthetic 720p frames and verified timestamps,
geometry and color. See [results and limitations](TESTING.md#native-codec-experiment).
The product codec and the live receiver integration remain open.
TASK-006 adds a local preview of the selected capture source. It uses the existing
Windows bindings and limits the readback cadence and preview dimensions. The
release build, Clippy, all nine automated tests and preview control startup
and shutdown passed. The owner then confirmed live capture.
TASK-007 connects the captured image to the experimental H.264 encoder and
decoder inside the process. A single-image worker test verifies that decoding
produces output without waiting for another capture. Ten tests, strict Clippy,
the release build, idle window startup/shutdown and the separate 720p and TCP
diagnostics passed. Live paint timing and Stop behavior still need a
user-selected source to verify on screen.
TASK-008 split the synthetic H.264 sender and receiver across two processes. A
Windows smoke test terminated the first sender during transfer, saw the receiver
return to listening, and verified all 24 frames from a new sender. The receiver
listens only on IPv4 loopback. See the [independent receiver checks](TESTING.md#independent-synthetic-receiver).
TASK-009 adds an explicit private local receiver for live capture. The parent
sends H.264 over an inherited anonymous pipe and stops capture when the child
closes. The synthetic loopback diagnostic remains a separate mode. See the
[private receiver check](TESTING.md#private-live-receiver).
Strict Clippy, 14 tests and the release build passed. The separate release
receiver decoded a synthetic frame from inherited standard input and exited
on EOF. Live source selection and closing either window remain interactive checks.
TASK-014 separates the Windows Rust project and the Android Kotlin project. Android
debug build and lint passed. The emulator decoded all 24 synthetic H.264 frames from
the Windows sender over ADB, displayed the color pattern, recovered after a short
disconnect and responded to Stop. All 14 Rust tests, strict Clippy and the release
build passed from `windows/`. The mobile test validates decoding while virtual
display creation remains a Windows milestone.
TASK-011 restored the pinned Windows SDK and WDK and built the Microsoft IddCx
sample as x64 Release using a temporary toolset overlay. The unsigned driver and
catalog were generated successfully. The topology comparison passed with the
native baseline and simulated extension and rejected cloning, overlap and failed
restoration fixtures. The pinned sample announces three monitors by default.
The one-monitor lab variant built successfully, and the package helper signed
its DLL and catalog and exported the public test certificate. Installation and
real extension remain pending in an isolated Windows target. See [the lab](IDDCX-LAB.md).
An opt-in Windows test captured its own live window and matched the H.264 color
painted by the separate private receiver on the development PC. Closing the
receiver, starting another session, releasing it from the sender and closing
the source all passed. See [live capture testing](TESTING.md#private-live-receiver).

The owner prioritized building the Windows and Android preview and will run
interactive acceptance. TASK-015 adds handle-owned Windows test displays in two
slots and an Android receiver for authenticated live USB video. Windows Release and
Android Debug built. See the [USB setup](../android/README.md#use-one-android-device-as-a-windows-display-over-usb).
The Windows EXE now provides USB device detection and pairing in its own
window. Sharing an existing source uses the Windows picker. Extended mode
prompts for elevation and supports staging an embedded test driver when
Windows accepts its signature. The owner reported that the preview works.
Virtual display creation, removal and simultaneous two-device use still need
scenario-specific results.
TASK-016 adds automatic USB discovery, ephemeral pairing through the Android
debug app and a refreshed Windows interface. The Android receiver starts on
open, enters immersive video playback and reveals controls on double-tap.
The combined builds are ready for owner validation.
TASK-017 adds a negotiated USB profile with a 1280 by 720 canvas and a nominal
15 fps cadence. The Windows USB workspace places the display map in the center
and the Android connection status and actions on the right. The violet workspace
contains the source list, USB settings and cancellation controls. Windows
elevation applies to a windowless driver and virtual-display helper. A native
smoke check with simulated ADB verified discovery, inline settings, repeated
source selection and cancellation on the same window handle. The synthetic 720p
H.264 round-trip and Android debug build passed. Physical-phone playback and
the elevated virtual-device flow on the lab target remain pending.
TASK-018 verifies both USB media directions against an Android emulator over ADB.
The phone's screen was rendered in the Windows workspace after MediaProjection
consent, then Windows video rendered in the Android receiver after stopping and
changing directions. Windows tests and both builds passed. Physical USB
latency, sustained FPS and extended-driver activation need a lab run.
TASK-019 inspected the Windows SetupAPI log for the reported extension failure.
Windows rejected the embedded IddCx lab catalog with CERT_E_UNTRUSTEDROOT
(0x800B0109); the lab root was absent from the machine trust store. Driver
verification now runs before requesting elevation. Normal-PC acceptance needs
a trusted driver package. Host trust and boot settings were left untouched.
TASK-020 verified in the Android emulator that Windows playback survives two
rotations and the phone share updates 720 × 1280 → 1280 × 720 → 720 × 1280
on the same ADB forward. The Windows source list was checked with no choice
and with an explicitly selected capture window. The host SetupAPI log still
reports 0x800B0109 and no trusted Zenden IddCx package is installed.

TASK-021 adds optional 540p and 720p profiles targeting 60 fps and keeps 720p30
as the default. With an animated Windows window and a local TCP receiver,
two-second samples were 58.3–60.1 fps at 540p and 34.5–60.1 fps at 720p.
Both profiles played in the Android emulator during development. The emulator
submitted 7–17 frames per second to its surface. Hardware playback and
sustained FPS over a physical USB connection remain to be measured.

TASK-022 validated the Windows release helper with installed MttVDD 26.12.3.103
after the owner removed permanent publisher trust. GDI returned the generic
MttVDD hardware ID. Matching the active adapter path instead yielded a 1280 × 720
GraphicsCaptureItem for slot 1. After closing the helper only the original
1920 × 1080 display remained. No phone video was sent by this probe.
Rust fmt, check, strict Clippy, release build and 19 tests passed (one ignored).
Android debug APK built with JDK 21 and verified against the prior signing
certificate. No Android unit tests were present. Physical extended playback,
hot unplug and simultaneous independent displays remain pending.

TASK-023 replaces the two-instance workflow with one graph. Testing separate
MttVDD adapters led to an IddCx host failure. The new shared adapter produced
three distinct 1280 × 720 capture targets alongside one physical screen.
The helper removed its temporary C:\VirtualDisplayDriver\option.txt and directory
on normal exit. The original display remained. Existing configuration directories
are not overwritten. A forced helper termination may leave the file behind.
The group is sized to authorized devices at startup (one-byte count). Its
unused outputs remain part of the desktop until the last extension stops.
Discovery, selection, paging and slot stability were tested with fixtures.
Multi-phone playback, disconnect recovery and sustainable throughput remain
unverified on physical hardware. No change to the TASK-022 APK is required.

TASK-024 verified on Windows that one elevated helper can provision a group
with one output, release it, then provision three independent 1280 × 720
capture targets and restore the original display. The temporary options file
was removed. Automated tests verified live 720p → 540p → 720p over one socket,
input validation and helper lifecycle. Windows release and Android debug builds
passed. Simultaneous playback, touch and group expansion with the new APK on
physical phones remain to be verified.

TASK-025 adds Wi-Fi playback and phone sharing through a TLS connection
pinned to the Android certificate supplied in the pairing code. Windows fmt,
strict Clippy, 28 tests and the release build passed. One interactive test was
ignored. The Android debug APK built and its signing certificate verified.
The Windows TLS probe rejected an incorrect fingerprint and exchanged data
with the pinned certificate. Android emulator displayed the three new menu
actions and generated a Wi-Fi pairing offer. Physical LAN testing is pending.

TASK-026 adds LAN discovery and explicit Android approval. The isolated TLS
fixture checked both endpoints show the same confirmation text, that rejection
never returns a key, and that approval returns the expected key. The active
Windows desktop and its displays were left untouched. Two physical devices
on the same LAN remain necessary to validate discovery and streaming together.

TASK-027 filters the Windows map by the selected transport and refreshes
USB or Wi-Fi discovery every ten seconds when the map can accept updates.
Wi-Fi requests run from the device node. Switching the filter leaves active
streams alone. Physical Wi-Fi discovery and media remain to be verified.

TASK-028 reproduced the Wi-Fi failure with a physical Samsung SM-A366E.
Windows discovered it, but Android Keystore rejected Conscrypt TLS signing
with INCOMPATIBLE_DIGEST because NONEwithECDSA was outside the original key
authorizations. The app uses a new Android Keystore alias authorizing raw ECDSA
for the hashed TLS transcript and SHA-256 for certificate signing. Upgrading the
APK in place resolved discovery, TLS, confirmation, and forward playback. A
Windows probe using the app transport sent 45 synthetic 720p AVC frames and
Android reported rendering Windows video. The display topology was untouched.

TASK-029 verified with the Samsung SM-A366E and a Windows transport probe that
one Wi-Fi approval supports three consecutive 720p streams. The second was
cut mid-record and the third rendered video. Switching the phone from Wi-Fi to
USB then played a fourth stream. Exiting through the Android double-tap menu
also closed the current video socket and a new stream used the same approval.
A Windows window fixture verifies that stopping a Wi-Fi preview clears its
selection credentials and restores the USB switch during discovery. A loopback
test verifies that cancellation releases a blocked Windows Wi-Fi read.
Physical reverse playback and virtual-display teardown were not exercised.

TASK-030 observed 24–30 fps submitted to the SM-T500 surface on the existing
USB 60 fps profile. The virtual monitor was already at 1280 × 720 and 60 Hz.
An independent 60 Hz pattern measured 46–51 Windows capture fps with the default
16 ms capture floor and 57–60 fps after removing it. Zenden keeps its own copy
cadence based on presentation timestamps and skips an intermediate image copy at
matching resolutions. Android requests a real-time decoder operating rate of 60
for the fast profiles. On the physical SM-T500 across five two-second samples,
the final 720p USB test submitted 58–59 fps to the Android surface while Windows
sent 56–61 fps. Switching to 540p in the same session submitted 59–60 fps across
another five samples. The pattern averaged 60.2–60.3 fps. These are short
synthetic runs through the real extended desktop, sender, USB, and receiver.

TASK-031 and TASK-032 add the expandable Android viewer, a reverse quality
request over USB and encrypted Wi-Fi, and two explicit USB input modes for
assigned extended outputs. In an Android emulator over the ADB transport the
portrait viewer expanded from 528 × 456 to 1920 × 1051, changed its stream from
720 × 1280 to 528 × 960, and returned to the map on Stop. On a physical SM-T500
over USB, a Windows fixture received mouse-button drag events, a native tap,
and two independent touch contacts during a pinch. The touch injector now
restores a mouse cursor jump only when it matches an injected contact. In a
concurrent movement test the cursor retained all 26 sampled positions while
the injected contacts reached the fixture. Physical phone sharing, reverse
quality over Wi-Fi, and simultaneous gestures from multiple tablets remain
unverified.

Android playback uses a double tap to open its controls in every input mode.
The initial press stays local until Android recognizes a single tap, a drag,
or a second contact. In the Windows phone viewer the first click on the
semicircle expands the video over the workspace side panels. In the expanded
view the same control opens the session options. A physical SM-T500 played an
authenticated USB test pattern and opened the controls on a double tap without
sending a click. A subsequent single tap emitted one down and one up. An Android
emulator confirmed the Windows viewer expanded on the first click and restored
its side panels from the menu while playback continued.

TASK-033 replaces the input popup with a direct gesture toggle. The phone
viewer has a visible Solo vídeo button in the device panel. Its compact
mode uses the same HWND, removes the caption and workspace frame, keeps the
video aspect ratio, and restores the prior window rectangle when leaving it.
The desktop controls are hidden while the compact view is active. The video
reflows during the Windows resize loop and the edges maintain the stream's
aspect ratio, including in portrait.

TASK-035 traced an extra monitor with one USB tablet to a leftover Zenden-format
driver options file requesting two outputs. The desktop process refreshes that
format only after the previous adapter has closed. Tests cover two to one, one
to three, and preserving a custom file. The elevated helper can reuse a matching
file and still creates its temporary configuration for a fresh multi-screen setup.

TASK-036 adds opt-in mouse actions on a USB extension. A quick two-finger tap
becomes a secondary click only after both contacts lift within the tap window.
One finger held in place presses the primary button until lift or cancellation.
Native pinch and the Android double-tap menu keep their existing paths. The
Windows host injects the mouse actions on the assigned display and releases a
held button when input is disabled or the session ends. These mouse actions
can activate the target window. Physical end-to-end validation is pending.
