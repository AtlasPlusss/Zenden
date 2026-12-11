# Windows desktop MVP evaluation

The first experiment isolates capture through the native picker. Its dependency
and interface proposal are in [ADR-001](decisions/ADR-001-windows-capture.md).
The next experiment feeds synthetic frames through the receiver path before
sending real screen content over any connection. The recommendations below are
candidates for later milestones.

| Area | Candidate | Trade-off and decision trigger |
| --- | --- | --- |
| Codec | Media Foundation H.264 | Compare its software and available hardware transforms after capture works. The documented encoder accepts NV12, which requires conversion from the proposed BGRA8 input. Measure conversion, codec delay, bitrate, visual readability and recovery after a dropped frame. Confirm distribution obligations and tested Windows editions before committing to this codec. [Microsoft encoder](https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-encoder) · [AVC patent pool](https://www.via-la.com/licensing-programs/avc-h-264/) |
| Codec alternative | AV1 through a software encoder such as rav1e | Compare CPU usage, decoder availability and system latency on the actual target. rav1e publishes BSD-2-Clause software terms and an AOM patent license. Review build features and distribution implications separately. [rav1e](https://github.com/xiph/rav1e) |
| Transport | In-process first, followed by TCP loopback with synthetic frames | An ordered byte stream simplifies framing and debugging. Retransmission can delay newer data on a lossy link. Keep one listener bound to loopback with deadlines and strict maximum lengths. [TCP standard](https://www.rfc-editor.org/rfc/rfc9293) |
| LAN alternatives | TCP with TLS 1.3, QUIC, WebRTC | Compare TCP/TLS for simplicity, QUIC for independent streams and UDP-based transport, and WebRTC when standardized real-time playback or future browser interoperability matters. QUIC and WebRTC introduce more integration work for this desktop receiver. Select after measuring latency, stalls and recovery under loss. [TLS](https://www.rfc-editor.org/rfc/rfc9846) · [QUIC](https://www.rfc-editor.org/rfc/rfc9000.html) · [WebRTC](https://www.w3.org/TR/webrtc/) |
| UI and rendering | Win32 controls at capture stage, then compare native D3D presentation and `eframe` | Native controls keep the capture diagnostic small and can own the picker directly. `eframe` provides a native Rust UI and renderer integration with a larger dependency graph. Compare capture/render copies, DPI, accessibility, release size and GPU startup on supported hardware before selection. [eframe architecture](https://github.com/emilk/egui/blob/main/ARCHITECTURE.md) · [manifest](https://github.com/emilk/egui/blob/main/Cargo.toml) |

## Transport contract for the later receiver experiment

Specify a versioned envelope with explicit byte order, message type, payload
length, sequence and elapsed time from session start. Validate header and hard
length limits before allocating or decoding. Pick concrete payload limits when
frame dimensions and codec are known. Implement cancellation and deadlines for
handshake, inactivity and writes. Disconnect resets session and decoder state.
While encoding interdependent frames, discard stale raw input before encode or
recover from an encoded discontinuity at a keyframe. Start the first loopback
network test with synthetic inputs and explicit endpoint configuration.

For LAN, use an established TLS implementation and explicitly approved peers.
The candidate trust model binds a peer identity or certificate fingerprint during
attended pairing with out-of-band verification, then rejects changed or unknown
identities until re-paired. Both endpoints authenticate before screen frames are
sent. Document revocation, key storage and stop/reconnect behavior before LAN
implementation. No automatic peer discovery is needed for the diagnostic.

## Evidence on the development machine

- Rust/Cargo 1.97.0 on `x86_64-pc-windows-msvc`; prior standalone MSVC compile/link/run passed.
- Visual Studio 18 Community x64 C++ tooling and Windows SDK `10.0.26100.0` detected.
  Graphics Capture and D3D11 headers and x64 `d3d11`, `windowsapp` and `mfplat`
  import libraries are present.
- The Windows runtime returned `True` for `GraphicsCaptureSession.IsSupported()`.
- Windows enumerated NVIDIA GeForce GTX 1650 (driver `32.0.15.9282`) and Intel UHD
  Graphics (`27.20.100.8476`). The active capture adapter and available encoder
  transforms require measurement in their respective diagnostics.
- Native capture, codec integration, actual end-to-end latency and Zenden build
  remain `NOT_EXECUTED`. These prerequisite checks opened no capture session.
