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

## Validation

Phase 1 is done when 1080p60 is stable over USB with clearly lower CPU use than the
baseline in [TESTING.md](../TESTING.md#zenden-20-baseline), and 1080p120 is measured.
