# Validation strategy

Foundation checks: inspect Git state/history/remote refs/worktrees, verify Rust tools,
check tracked Markdown links and whitespace, review instructions against the mandate,
and verify clean develop after integration. Record actual outcomes in STATUS.md.

Run the Windows commands in this document from `windows/`. For the capture diagnostic:

```text
cargo fmt --all -- --check
cargo check --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo build --locked --release
```

## Interactive capture check

1. Run `cargo run --locked -- --capture` and open a test window with non-sensitive content.
2. Click **Select and start** and cancel the picker. Confirm the app returns to an
   idle state. Open the picker again and select the test window.
3. Change the test window content. Confirm the capture indicator is visible and
   that the diagnostic shows the source in the preview and reports increasing
   frame counts. Resize the test window and confirm both the reported dimensions
   and the preview aspect ratio update. Confirm that the H.264 line reports
   capture-to-paint time after the first decoded image, even with a static window.
4. Click **Stop**. Confirm the indicator disappears and the preview clears.
   Start again and close the source. Repeat once by closing Zenden
   during capture. Record each outcome and the display scale and GPU driver.

The UI reports average capture FPS, replacement count for the one-slot metadata
queue and the age of the most recent displayed sample. These measurements do not
describe platform drops or video delivery latency.

The preview uses one staging texture and schedules at most eight readbacks per
second at a stable source size. It keeps the aspect ratio within 448 × 256 pixels and clears the stored
image on stop or source closure. A synthetic D3D11 WARP test covers staging copy,
nonblocking readback and pending-image invalidation on resize. For the manual
check, choose a separate test window to avoid a recursive display preview.

The live experiment places each reduced image in a 448 × 256 canvas, converts
it to NV12, then uses the H.264 Baseline encoder and decoder with low latency
enabled. The UI reports elapsed time from capture callback/readback submission
to the first successful GDI paint of that decoded image. This software timing
does not include scanout or display latency. The replacement counter covers the
worker's input and output slots, separately from metadata or source sampling.

## Native codec experiment

Run `cargo run --locked --release --bin zenden-codec` on Windows x64 with Media
Foundation installed. The binary generates 30 synthetic 1280 × 720 BGRA8 frames,
converts them to limited-range BT.709 NV12, and uses the built-in synchronous
H.264 Baseline encoder and decoder. It checks the negotiated dimensions, every
presentation timestamp, and mean luma and chroma error on each decoded frame.
The threshold is 8/255 per channel group for this synthetic pattern.

One Windows 11 run on an Intel Core i5-10300H yielded these results.

| Measure | Result |
| --- | ---: |
| Decoded frames | 30 / 30 |
| Mean conversion time per input frame | 2.07 ms |
| Mean encode time per input frame | 1.10 ms |
| Mean decode time per input frame | 0.58 ms |
| Encoded bytes and rate at nominal 30 FPS | 167,644 bytes / 1.34 Mbit/s |
| Worst frame mean error, luma and chroma | 0.56/255 and 1.07/255 |

The bitrate target is 4 Mbit/s. The measured rate describes one second of
synthetic material at the nominal frame rate. Timers exclude pattern generation
and pixel verification and include output allocation and polling as applicable.
Capture, rendering and network latency require separate measurement. The codec
test uses no explicitly configured hardware acceleration. Check Windows edition
support and distribution terms before any packaging decision.

See the [Microsoft encoder](https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-encoder),
[Microsoft decoder](https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-decoder),
and [AVC licensing program](https://www.via-la.com/licensing-programs/avc-h-264/).

## Zenden 2.0 baseline

Recorded on 2026-12-28 for [ADR-002](decisions/ADR-002-hardware-video-engine.md),
same machine (Intel Core i5-10300H, GTX 1650, Windows 11 build 26300), release build,
three runs of `zenden-codec` on the current software path:

| Measure, 1280 × 720 synthetic frames | Range of three runs |
| --- | ---: |
| BGRA to NV12 on the CPU | 1.54–1.72 ms |
| Software H.264 encode | 0.88–0.94 ms |
| Software H.264 decode | 0.47–0.49 ms |

Limits: the synthetic pattern compresses to 1.34 Mbit/s, so real desktop content will
cost more. The current product has no 1080p or 120 Hz mode, so those have no baseline.

End-to-end USB extension, develop `ec62bba`, release host and debug APK, Samsung
Galaxy A36 (SM-A366E, 1080 × 2340, 120 Hz panel at 60 Hz), a video playing on the
extended display, 30 s per mode:

| Measure | 720p "up to 30 FPS" | 720p "up to 60 FPS" |
| --- | ---: | ---: |
| Host CPU, all `zenden.exe` processes (8 logical cores) | 7.3 % (58 % of one core) | 7.8 % (62 % of one core) |
| Host working set | 97 MB | 96 MB |
| Host GPU, sum of engines for those processes | 1.8 % | 2.5 % |
| Phone app CPU (`top`) | 30 % | 33 % |
| Phone frames, SurfaceFlinger average | 22.0 FPS, 64 dropped | 32.8 FPS, 42 dropped |
| Phone frames, app 2 s log windows | not logged in this mode | 29–43 FPS, mostly 29–30 |

The 60 FPS mode delivered about half its target, but the test video was most likely
30 FPS content and Windows Graphics Capture only delivers changed frames, so this run
does not isolate the software path as the cause. A repeat on 2026-12-29 with a page that
moves on every refresh (same software path, an installed pre-redesign build) reached
58–59 FPS in the app log (SurfaceFlinger: 1737 frames, 176 dropped in the window) at
10.2 % host CPU (82 % of one core), 97 MB and 3.9 % GPU, phone app 49 % CPU. That is
the 720p60 reference for phase 1: the software path keeps up but costs most of a core. 
The GPU path (`b376830`, NVENC H.264 on the GTX 1650, same page and phone) measured
0.8 % host CPU (6.2 % of one core, down from 82 %), 92 MB, 13.1 % GPU (3D 3.7 % for
the frame copy, video encode 10.5 %), 59 FPS in the app log, phone app 52 % CPU.
SurfaceFlinger counted 1608 frames and 282 dropped against 176 on the software path;
the extra drops are not explained yet. **NOT_EXECUTED:** end-to-end latency; the current build has no
instrument for it. Phase 1 adds one.

### Hardware video engine diagnostic

`cargo run --release --bin zenden-hwcodec` lists the hardware encoders of every GPU,
then for each one scrolls a 1920 × 1080 GPU pattern, converts it to NV12 with the D3D11
video processor and encodes 240 frames paced at the mode's rate. Latency runs from the
texture copy to the encoded unit. H.264 output is checked with the software decoder.
Recorded 2026-12-28, same machine, synthetic pattern (bitrates below target are
expected for it):

| Encoder | 720p60 latency mean / p95 | 1080p60 | 1080p120, achieved FPS |
| --- | ---: | ---: | ---: |
| NVIDIA H.264 (NVENC) | 3.7 / 5.7 ms | 4.2 / 10.7 ms | 5.8 / 12.4 ms, 113 |
| NVIDIA HEVC (NVENC) | 3.0 / 3.8 ms | 5.8 / 12.1 ms | 4.0 / 4.8 ms, 120 |
| Intel Quick Sync H.264 | 25.6 / 33.0 ms | 23.7 / 33.0 ms | 31.9 / 33.0 ms, 63 |
| Intel Quick Sync HEVC | 32.5 / 34.0 ms | 32.1 / 36.7 ms | 34.6 / 37.5 ms, 58 |

GPU conversion takes 0.2–0.7 ms of CPU time per frame. Every encoder put parameter
sets in its first unit. The software check decoded 240/240 H.264 frames at 720p and
refused the 1080p streams (`MF_E_NO_MORE_TYPES`); 1080p decode stays to be validated
on the phone. Findings: the NVIDIA encoder only activates in a process that exports
`NvOptimusEnablement` on this hybrid laptop; Intel encodes one frame at a time with
about 25–33 ms of latency and is a fallback, not a 60/120 FPS path. NVIDIA rejects the
B-frame count property and keeps its low-latency default. No AV1 encoder is present.

### GPU path on the phone

1. Build with `cargo build --release` and start an extension in "up to 60 FPS".
2. The stream metrics must read `… FPS · GPU · N ms · … desc.`; `CPU` means the
   hardware encoder failed and the session fell back to the software path.
3. Open a page that moves on every refresh on the extended display and measure host
   CPU, GPU engines and phone frames as in the baseline above.
4. In the phone menu choose **Cambiar a 1080p** (shown only when the phone decodes
   1080p60). The phone must report `Vídeo · 1920 × 1080`.

PASSED on 2026-12-29 (`236aea6`, NVENC H.264, Galaxy A36, same page): 1080p60 at 59 FPS
in the app log, 0.7 % host CPU (5.9 % of one core), 91 MB, 26.5 % GPU (video encode
23.4 %, 3D 4.8 %), phone app 56 % CPU; SurfaceFlinger 1610 frames, 299 dropped.

### Resilient virtual display (phase 2)

1. Extend to the phone over USB and open a full-screen game or video on the main
   display.
2. Unplug the cable. The game must keep running and no window may move; Zenden shows
   `Conexión perdida. Reconectando…` with the seconds left.
3. Plug the cable back with Zenden open on the phone. The image must return on the
   same virtual monitor within a few seconds.
4. Unplug again and wait for the grace period (2 min). Zenden then removes the
   monitor and says so. **Stop** during the wait removes it at once.
5. `%LOCALAPPDATA%\Zenden\disconnects.log` lists each drop, reconnect and removal.
6. With a new or upgraded `C:\VirtualDisplayDriver\option.txt`, the Zenden monitor
   must offer 30, 60 and 120 Hz in Windows display settings.

PASSED on 2026-12-29 (`236aea6`, Galaxy A36 over USB, extended at 1080p60): with a
game open on the main display the cable was unplugged; the game kept running and no
window moved. After plugging it back the image returned by itself. The log shows the
drop at 09:09:54 and `Reconectado.` at 09:10:07, 13 s later including about 10 s unplugged.
Windows offered 1280 × 720 at 120 Hz on the Zenden monitor. Steps 4 (grace expiry)
and the Wi-Fi drop are NOT_EXECUTED.

## Independent synthetic receiver

1. Run `cargo run --locked -- --receive-synthetic 7800`. Use port `0` instead to
   let Windows choose an available port and read it from the receiver status.
2. In another terminal run `cargo run --locked --bin zenden-peer -- send 7800`,
   or substitute the port shown in the receiver. The window should show a changing
   color pattern and report 24 verified frames when the sender finishes.
3. Run the sender again and interrupt it during the stream. Confirm the receiver
   clears the preview, reports the interrupted session and accepts another sender.

`zenden-peer verify <port>` provides a single-session console receiver for checking
the same decoding and validation without opening the desktop window.

## Private live receiver

1. Run `cargo run --locked -- --capture` on Windows and open a benign test window.
2. Click **Send to local window**, choose that test window, and confirm the
   separate **Zenden Private Receiver** shows its changing content.
3. Close the receiver while the test window is static. Confirm the capture window
   reports that the receiver closed and the capture indicator disappears.
4. Start again and click **Stop** in the capture window. Confirm the child window
   closes and the sender becomes ready for a new capture. Also check picker cancel.

The automated pipe tests cover actual Media Foundation encode/decode through an
anonymous pipe, clean EOF and rejection of oversized or incomplete records.

From an interactive Windows desktop, build the actual receiver and run the
opt-in live video test:

```powershell
cargo build --release --locked --manifest-path windows/Cargo.toml --bin zenden
$env:ZENDEN_TEST_RECEIVER = (Resolve-Path windows/target/release/zenden.exe).Path
cargo test --locked --manifest-path windows/Cargo.toml --bin zenden streams_an_owned_window_to_the_private_receiver -- --ignored
```

The test paints a known color in its own temporary window and checks the pixels
painted by the separate receiver of the live H.264 stream. It verifies that the
receiver exits when its window closes, a second session starts, the sender's
Stop cleanup closes the second receiver, and destroying the source produces a
capture-closed notification. The HWNDs belong to the fixture and its receiver
child. The manual steps above exercise picker selection, cancellation and the
sender's Stop button.

## Android emulator receiver

Build and lint from the repository root with
`android\gradlew.bat -p android assembleDebug lintDebug`. Follow the
[Android receiver guide](../android/README.md) to install and play the Windows
sequence over ADB. The Windows host and mobile diagnostics stay separate projects.

Native toolchain checks must distinguish tools absent from PATH from tools not installed.
Use a temporary isolated hello-world build if useful to verify the linker; it does not
validate Zenden. Do not capture the screen as an environment probe.

Future meaningful tests cover frame stride/size overflow, bounded queue backpressure,
cancellation, malformed/oversized wire inputs, timeouts, state transitions, disconnect
cleanup, peer authentication and codec round-trip. Real capture/render/latency validation
requires explicit initiation, an available display/GPU and recorded hardware/conditions.
Distinguish PASSED, FAILED, NOT_EXECUTED and BLOCKED for every required check; record
why unavailable hardware/device/permission checks remain pending. Do not treat a clean
build as proof of working end-to-end streaming.
