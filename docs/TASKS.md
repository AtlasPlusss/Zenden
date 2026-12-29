# Task register

## Current PC priorities

| Task | Status | Acceptance |
| --- | --- | --- |
| TASK-010 · Record the Windows display baseline | VALIDATED | Read-only inventory reports current screens and the availability of IddCx development artifacts. |
| TASK-011 · Prove one Windows virtual display | BLOCKED on an isolated test target | The x64 sample builds and the signed test package and topology comparison are ready. Verify extension, window movement and removal in an isolated Windows target. See [the IddCx lab](IDDCX-LAB.md). |
| TASK-012 · Send one virtual display to a desktop receiver | BLOCKED on TASK-011 | Capture and decode a window on the additional display with the existing video path or a verified IddCx frame source. Verify text, timing and Stop. |
| TASK-013 · Route two extended displays independently | BLOCKED on TASK-012 | Two displays show different applications in separate desktop receivers. Closing either receiver leaves the other active. |
| TASK-015 · Build the Windows and Android USB preview | IN_REVIEW | Create a virtual display per Android USB session, select it for capture, render it on the paired device and remove it on Stop. Two separately launched sessions use distinct display slots. Owner runs interactive acceptance. |
| TASK-016 · Simplify USB discovery and playback | IN_REVIEW | Detect the Android receiver without entering a code, keep explicit source selection on Windows and provide immersive Android playback with double-tap controls. |

## Zenden 2.0 redesign

| Task | Status | Acceptance |
| --- | --- | --- |
| TASK-037 · Phase 0: plan, scope docs and baseline | COMPLETED | Plan, scope and ADR-002 in develop. Codec and end-to-end USB baselines recorded in TESTING.md. Latency is NOT_EXECUTED: no instrument in the current build; phase 1 adds one. |
| TASK-038 · Phase 1: hardware video engine | COMPLETED (PR #35) | GPU conversion and hardware encoding run in USB extension sessions; 720p60 PASSED on the A36. 720p60 and 1080p60 PASSED on the A36. Pending: 120 Hz capture (needs phase 2). Codec choice moved to phases 3 and 4. See [ADR-002](decisions/ADR-002-hardware-video-engine.md). |
| TASK-039 · Phase 2: resilient virtual display | COMPLETED (PR #36) | A dropped USB/Wi-Fi extension keeps its monitor for a grace period and reconnects on it; disconnect log, startup driver check, 30/60/120 Hz driver modes. Unplug test during a full-screen game PASSED on the A36; grace expiry and Wi-Fi drop not executed. See [REDESIGN.md](REDESIGN.md). |
| TASK-040 · Phase 3: Tauri phone app | IN_REVIEW (PR #38) | Tauri 2 app in `mobile/` over the shared Kotlin engine; USB extension at 60 FPS with touch, options sheet and 1080p PASSED on the A36. Redesigned Listo, Solicitud, Opciones and Ajustes with light, dark and EVA themes; themes checked on the A36. Not executed: options sheet and Wi-Fi request on the new screens. Moved to later phases: Reconectando (phase 6), Ver en PC (phase 7), 120 Hz stream mode, touch-mode and codec settings. See [ADR-003](decisions/ADR-003-tauri-phone-app.md). |

The Master Agent owns the PC work. See the [host plan](WINDOWS-HOST-PLAN.md) for the
toolchain assessment, reuse decisions and acceptance checks. The approved Android
emulator receiver is a parallel interoperability diagnostic.

## TASK-001 — Establish audited repository foundations

- Priority: P1; complexity: medium; impact: project-wide; risk: low (documentation/Git only).
- Owner: Master Agent; dependencies: none; branch: chore/task-001-repository-foundations.
- Worktree: primary repository, see WORKTREES.md.
- Status: COMPLETED. Baseline 3cec855, scope/corrections fb3ddd7, independent QA
  cdafb31; integrated into develop as 3d134c4 and 602e6fb. QA worktree cleaned safely.
- Acceptance: preserve existing work; audit Git/toolchain; establish permanent refs;
  record all permanent instructions, scope, architecture proposals, risks and executable
  next steps; local Conventional Commit; review and validate resulting Git state.
- Validation: documentation links/whitespace, Git diff/status/refs/worktrees, independent review.

## TASK-002 — Evaluate first desktop vertical slice

- Priority: P1; complexity: medium; impact: architecture; risk: native/media/licensing.
- Owner: Master Agent; status: COMPLETED for evaluation. Branch
  `docs/task-002-desktop-evaluation`; primary worktree. See the
  [evaluation](DESKTOP-EVALUATION.md) and [ADR-001](decisions/ADR-001-windows-capture.md).
- Dependencies: TASK-001 complete. Windows x64 sender/diagnostic receiver scope approved
  by the owner on 2026-12-11; critical technology decisions remain open.
- Scope: research current primary docs, compare capture/UI/codec/transport options,
  verify native build prerequisites, present critical choices and define frame/session
  contracts plus a controlled validation plan. No application implementation yet.
- Acceptance: evidence-backed alternatives, trade-offs, licensing/security/distribution
  implications, explicit owner decision gates and achievable hardware test plan.

## TASK-003 — Implement approved capture diagnostic

- Priority: P1; complexity: medium; impact: first runnable slice; risk: native/GPU.
- Owner: Master Agent. Status: VALIDATED for the basic capture path. The owner
  confirmed it works. Individual resize and teardown scenarios remain unreported.
  Branch `feature/task-003-capture-diagnostic`, primary worktree.
- The owner approved the dependency and capture design in
  [ADR-001](decisions/ADR-001-windows-capture.md).
- Release build, Clippy, two automated tests and idle window startup/shutdown passed.
  The [interactive acceptance check](TESTING.md#interactive-capture-check) covers
  picker cancellation, real capture, resizing and teardown.

## TASK-004 — Verify the synthetic sender and receiver over loopback

- Priority: P1. Owner: Master Agent. Status: COMPLETED. Branch
  `feature/task-004-synthetic-loopback`, primary worktree.
- Acceptance: send 30 generated BGRA8 frames, validate payloads at the receiver,
  enforce dimensions, lengths and session deadlines, and detect disconnection.
- Automated checks and release executable run passed. See [PROTOCOL.md](PROTOCOL.md).

## TASK-005 — Evaluate a native codec round trip

- Priority: P1. Owner: Master Agent. Status: COMPLETED. The owner approved
  the local Media Foundation H.264 experiment on 2026-12-12. Branch
  `feature/task-005-native-codec-diagnostic`, primary worktree.
- All 30 frames returned with valid timestamps, dimensions and color within the
  synthetic test tolerance. See the [measurements](TESTING.md#native-codec-experiment).
- Product codec and H.264 distribution terms remain open. Evaluate varied desktop
  content and capture-to-display behavior before choosing that codec.

## TASK-006 — Display the captured source locally

- Priority: P1. Owner: Master Agent. Status: VALIDATED for basic live capture.
  The owner confirmed real capture works. Detailed resize and closure checks were not reported.
  Branch `feature/task-006-local-capture-preview`, primary worktree.
- Reuse the system picker and display bounded BGRA previews in the desktop app.
  Exercise aspect ratio, staging copy and stale-frame invalidation in tests.
- The [interactive check](TESTING.md#interactive-capture-check) covers live picker,
  content changes, resize, Stop and source closure.

## TASK-007 — Preview decoded live frames

- Priority: P1. Owner: Master Agent. Status: IN_REVIEW for live acceptance.
  Branch `feature/task-007-live-codec-preview`, primary worktree.
- After explicit source selection, pass the reduced captured pixels through the
  local H.264 encoder and decoder. Draw decoded pixels and report capture callback
  to paint timing and queue replacements. Validate a single frame and Stop first.
- Confirm the live behavior with a benign test window. See the
  [interactive check](TESTING.md#interactive-capture-check).

## TASK-008 — Run a synthetic H.264 receiver in a separate process

- Priority: P1. Owner: Master Agent. Status: VALIDATED. Branch
  `feature/task-008-independent-receiver`, created from published `develop` at
  `7cc2c8f` after the local foundations reached GitHub through PR #1.
- The desktop preview receives only the synthetic loopback diagnostic. Separate
  processes passed a forced sender disconnect, reconnection and verification of
  all 24 frames on the same receiver instance. Visual appearance needs a user check.
- See the [protocol](PROTOCOL.md) and [commands](TESTING.md#independent-synthetic-receiver).

## TASK-009 — Send selected capture to a private local window

- Priority: P1. Owner: Master Agent. Status: IN_REVIEW for live acceptance.
  Branch `feature/task-009-private-live-receiver`, based on merged `develop`
  at `496ffb0` after PR #2.
- Open the child only after the user chooses the private receiver action and selects
  a source. Use an inherited pipe with bounded H.264 records and queues.
- Verify the two shutdown directions, picker cancellation and live presentation.
  See [the private receiver check](TESTING.md#private-live-receiver).

## TASK-014 — Organize platform projects and add an Android receiver

- Owner: Master Agent. Status: VALIDATED. Branch `feature/task-014-android-receiver`. Windows Rust
  code and tools live in `windows/`. The Kotlin app is in `android/`.
- Acceptance: Windows still builds from its new location, the Android debug APK
  builds and plays the Windows synthetic sequence on the emulator, and shared
  documentation records how to reproduce the test.

## TASK-017 — Sharpen USB playback and redesign the desktop workspace

- Priority: P1. Owner: Master Agent. Status: IN_REVIEW. Branch
  `fix/task-017-usb-video-quality` from `develop` at `5d4c550`.
- Negotiate 720p automatically with the updated Android receiver and retain
  playback with earlier builds. Test the new encoder profile and verify text
  legibility and playback stability on a phone.
- Combine the approved violet palette and typography with the central display
  map and right-hand device actions. Keep the same window during USB
  discovery, inline source selection, extension, cancellation and stop.

## TASK-018 — Select a USB device and share in either direction

- Priority: P1. Owner: Master Agent. Status: IN_REVIEW. Branch
  `feature/task-018-usb-device-workspace` based on `develop` at `468a9e8`.
- Show device actions on selection. Offer separate window and full-display
  sources, report progress while creating the extended display, and distinguish
  virtual-display success from sharing an existing source.
- Negotiate smooth 720p playback at up to 30 fps and expose a 15 fps mode and
  sender queue statistics. Verify actual latency and frame pacing on USB hardware.
- Add Android-to-Windows viewing with MediaProjection consent, authenticated ADB
  forwarding, and stop on either endpoint.

## TASK-019 — Check display-driver trust before elevation

- Priority: P0. Owner: Master Agent. Status: IN_REVIEW. Branch
  `fix/task-019-display-driver-trust` from `develop` at `9c0463e`.
- Diagnose the reported catalog failure through the Windows SetupAPI log.
  Reject an untrusted embedded package before UAC and expose the Windows
  error code. Support embedding a signed deployment package.
- Confirm regular-PC extension after a trusted package is available.

## TASK-020 — Keep USB video active during rotation and polish both interfaces

- Priority: P1. Owner: Master Agent. Status: IN_REVIEW. Branch
  `fix/task-020-rotation-video-polish` from `develop` at `2a5e887`.
- Preserve Windows playback on Android when the phone rotates. Update Android's
  encoder and the Windows preview geometry without reconnecting a phone share.
- Match the desktop's violet palette on Android and clearly mark the selected
  source in Windows. Require a selection before enabling transmission.

## TASK-021 — Add a negotiated 720p60 USB profile

- Priority: P1. Owner: Master Agent. Status: MERGED. Branch
  `feature/task-021-usb-60fps` based on `develop` at `8b63edd`.
- Keep 30 fps as the default and make 60 fps available for PC-to-Android
  playback. Negotiate 60 fps with a matching AVC decoder and fall back to an
  earlier profile when needed.
- Exercise animated USB playback and distinguish Windows output cadence from
  phone presentation. Physical-device performance remains an acceptance check.

## TASK-022 — Use installed Virtual Display Driver for USB extension

- Priority P1, MERGED, Master Agent, feature/task-022-virtual-display from
  develop 332fe73. Medium complexity. Requires installed x64 MttVDD 26.12.3.
- Accept when a new independent monitor streams to Android without selecting
  an existing screen, and Stop restores the original desktop. Guard against
  confusing adapters and against unreviewed DLL versions. Phone check pending.

## TASK-023 — Manage several Android displays in one graph

- P1, MERGED. Master Agent, feature/task-023-device-graph from develop ff12202.
  High complexity due to USB discovery, concurrent media workers and shared VDD lifetime.
- Show each device as a node, preserve independent streams across selection and stop,
  and allocate distinct virtual outputs. Validate simultaneous playback and unplug
  with multiple physical devices before marking hardware acceptance complete.

## TASK-024 — Live USB controls and extension capacity

- P1, MERGED. Master Agent, feature/task-024-live-controls from develop 5714248.
- Resize forward video from either endpoint. Allow explicitly enabled taps on
  the assigned Windows output. Authorize the display helper at startup and
  reuse it when a group grows. Test hardware outputs and USB framing separately.

## TASK-025 — Add encrypted local Wi-Fi and simplify menus

- P1, MERGED. Master Agent, feature/task-025-local-wifi from develop 6b0a255.
- Offer both video directions and Windows extension on an authenticated local
  Wi-Fi link without ADB. Keep USB profiles and simplify the connection menus.

## TASK-026 — Discover Wi-Fi devices and approve pairing on Android

- P1, IN_REVIEW. Master Agent, feature/task-026-wifi-approval from develop f32d0bf.
- Replace manual entry with LAN discovery and explicit Android approval tied to
  the Windows TLS session. Keep video encrypted and authenticated.

## TASK-027 — Switch USB and Wi-Fi in the device map

- P1, MERGED. Master Agent, feature/task-027-transport-map based on TASK-026.
- Show a labeled connection toggle above the map and refresh the selected
  transport every ten seconds. Pair discovered Android phones from their nodes.

## TASK-028 — Enable Android Keystore signing for Wi-Fi TLS

- P1, IN_REVIEW. Master Agent, fix/task-028-wifi-keystore from develop 8d93f0a.
- Accept a physical Android upgrade, discovery, approval and forward playback.

## TASK-029 — Recover after stopping Wi-Fi video

- P1, IN_REVIEW. Master Agent, fix/task-029-wifi-recovery based on TASK-028.
- Allow successive receiver sessions, release blocked Wi-Fi sockets on Stop,
  clear stale credentials on link setup failure, and keep discovery independent
  of the USB/Wi-Fi switch.

## TASK-030 — Improve sustained USB frame cadence

- P1, IN_REVIEW. Master Agent, perf/task-030-usb-frame-rate based on TASK-029.
- Remove the Windows capture floor for fast profiles, pace readback by source
  presentation time, and configure the Android decoder for real-time 60 fps.
- Verify 720p USB under an animated workload on the physical SM-T500. The final
  run submitted 58–59 fps to the surface across five samples.

## TASK-031 — Expand the Android screen viewer

- P1, IN_REVIEW. Master Agent, feature/task-031-phone-viewer from develop ce0bb16.
- Keep the full portrait or landscape image in the original Windows workspace.
  Expand it from a half-circle handle, choose quality, or end the session.

## TASK-032 — Send mouse or independent touch from Android

- P1, IN_REVIEW. Master Agent, feature/task-032-touch-gestures based on TASK-031.
- Add an opt-in mouse mode and a native Windows touch mode for USB extensions.
  Handle two contacts, cancel on teardown, and keep legacy tap compatibility.

## TASK-033 — Simplify gestures and expose the compact phone viewer

- P1, IN_REVIEW. Master Agent, fix/task-033-gesture-toggle from develop 1dbf6c6.
- Use an inline gesture toggle and offer a borderless resizable phone viewer
  through an explicitly labeled button in the device panel.

## TASK-034 — Keep the extension status label stable

- P2, IN_REVIEW. Master Agent, fix/task-034-stable-display-label from develop 5f6f569.
- Keep transient Windows display paths out of the extension status shown to users.

## TASK-035 — Recover the requested virtual display count

- P1, IN_REVIEW. Master Agent, fix/task-035-virtual-display-count based on TASK-034.
- Refresh a stale Zenden-format driver options file before starting an adapter.
  Preserve custom driver settings and test transitions between monitor counts.

## TASK-036 — Add secondary click and held primary input

- P1, IN_REVIEW. Master Agent and Claude worker, feature/task-036-phone-gesture-actions
  from develop 1454331.
- A quick stationary two-finger tap sends one secondary click on the assigned
  USB display. A stationary one-finger hold presses the primary mouse button
  until lift or cancellation. Preserve native pinch and the Android double-tap menu.

## Parallelism and ownership

Master owns shared contracts, Cargo files and central docs. A QA specialist may review
TASK-001 independently after its baseline exists, without touching those files. Future
capture/media/network agents need approved contracts and distinct file ownership first;
no speculative feature branches or agents are active.
