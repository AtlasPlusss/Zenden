# ADR-002 — Hardware video engine

Status **ACCEPTED**, 2026-12-28, as part of the owner-approved
[Zenden 2.0 redesign](../REDESIGN.md). Validation happens in phase 1.

## Context

The current sender copies each captured frame to the CPU, converts BGRA to NV12 in
Rust and encodes with the Microsoft software H.264 MFT (`CLSID_MSH264EncoderMFT`,
Baseline profile). Modes are compile-time constants up to 1280 × 720 at 60 FPS.
The redesign requires 480p to 1080p at 30, 60 and 120 Hz over USB and Wi-Fi with low
CPU use.

## Alternatives

| Option | Benefit | Cost |
| --- | --- | --- |
| Keep software MFT | Works everywhere | CPU-bound; no 1080p120 |
| Media Foundation hardware MFTs | NVENC, Quick Sync and AMF through one API in the existing `windows` dependency; D3D11 texture input | Vendor MFT quirks; capability probing needed |
| Vendor SDKs (NVENC, AMF, oneVPL) | Finest control | Three integrations, extra licenses and binaries |
| FFmpeg | One API for all encoders | Large dependency, LGPL/GPL packaging, slower to integrate |

## Decision

Use Media Foundation hardware encoder MFTs enumerated with `MFTEnumEx` and
`MFT_ENUM_FLAG_HARDWARE`, fed with D3D11 textures through `IMFDXGIDeviceManager`.
Convert and scale on the GPU with `ID3D11VideoProcessor`. Keep the software MFT as a
fallback. Offer Automatic, H.264, HEVC and AV1, limited to what the PC encoder and the
phone decoder both report. Use low-latency settings without B-frames.

## Consequences

- No new dependency. Capture stays on Windows Graphics Capture (ADR-001).
- The wire protocol must negotiate codec, resolution and frame rate at runtime.
- Risks: per-vendor MFT behavior, async hardware MFT event handling and GPU device
  loss. Mitigation: capability probing at start, automatic fallback with a user notice.

## Implementation notes (2026-12-29)

- Enumerate with `MFTEnum2` and `MFT_ENUM_ADAPTER_LUID`, then check the MFT vendor ID
  against the adapter: on this PC the LUID filter alone returned every vendor.
- On hybrid laptops the NVIDIA MFT fails `ActivateObject` with `E_UNEXPECTED` unless
  the process exports `NvOptimusEnablement`; `build.rs` exports it from `zenden` and
  `zenden-hwcodec`.
- Shut down each `IMFActivate` after use, also after a failed setup: a second
  activation otherwise returns the used transform.
- Quick Sync announces `MF_E_TRANSFORM_STREAM_CHANGE` before its first unit and keeps
  one frame in flight (25–33 ms), so it is the fallback, not the 60/120 FPS path.
  `preferred_adapter` picks a non-Intel GPU when one has an encoder.
- The capture device is created on the encoder's GPU with video support and
  multithread protection. Windows Graphics Capture delivers frames there, capture
  copies them into a three-texture ring and the worker converts and encodes them.
  If encoder setup fails the worker refuses textures and capture returns to CPU
  readback.

## Validation

Phase 1 is done when 1080p60 is stable over USB with clearly lower CPU use than the
baseline in [TESTING.md](../TESTING.md#zenden-20-baseline), and 1080p120 is measured.

Status on 2026-12-29: 720p60 over USB passed on the GTX 1650 with the CPU of one
core at 6 % instead of 82 % and about 3 ms capture-to-send latency. 1080p60 over USB
PASSED on the same phone at 59 FPS and 6 % of one core (30 s run). 1080p120 encode was measured in
`zenden-hwcodec` (NVENC HEVC 120 FPS, 4 ms); a 120 Hz capture needs the 120 Hz virtual
monitor mode from phase 2.
