# ADR-003 — Tauri phone app

Status **ACCEPTED**, 2026-12-29, as part of the owner-approved
[Zenden 2.0 redesign](../REDESIGN.md). Validation happens in phase 3.

## Context

The owner chose Tauri 2 for both the desktop and the phone app. The Kotlin receiver
in `android/` already decodes USB and Wi-Fi extension streams at up to 1080p60 with
MediaCodec low-latency decoders and forwards touch with the current gestures. Its
screens are built in code and do not follow the redesign.

A WebView cannot present a low-latency H.264 stream at 60–120 FPS: WebCodecs plus
canvas adds copies and frame pacing that MediaCodec rendering to a Surface avoids.

## Alternatives

| Option | Benefit | Cost |
| --- | --- | --- |
| Decode in the WebView (WebCodecs) | One code base for UI and video | Extra copies and latency; uneven support across Android WebViews |
| Port the receiver to Rust (NDK MediaCodec) | Shares code with the PC host | Rewrites proven code before the UI exists; JNI glue either way |
| Keep the Kotlin engine under a Tauri UI | Proven decode and touch path stays unchanged | Kotlin and web in the same app |

## Decision

Keep the Kotlin receiver engine and put a Tauri 2 web UI over it.

- `mobile/` is the Tauri project; `mobile/ui/` is a static page with no bundler.
- The package id stays `com.zenden.receiver`, so the PC's `run-as` USB pairing is
  unchanged and the new app installs over the Kotlin app.
- The engine (`ReceiverSession`, protocol, gestures, pairing) lives in
  `mobile/engine/` and is compiled by both apps until the Tauri app replaces the
  Kotlin one.
- `Receiver.kt` places a `SurfaceView` behind a transparent WebView. While streaming,
  a native touch layer above the page sends touches to the PC; a double tap hands
  touches to the page so it can show the options sheet.
- The page calls the engine through a `ZendenNative` JavaScript interface and
  receives `window.zendenEvent` callbacks. Only the bundled local page loads in this
  WebView, so the interface is not exposed to remote content.
- A shared Rust protocol crate is deferred; it can replace the Kotlin protocol later
  without changing the UI.

## Consequences

- The proven 1080p60 decode path and touch handling carry over unchanged.
- The Tauri IPC and its permission model are not used for the video controls yet.
- `run-as` needs a debuggable build; signed releases need another pairing path
  (phase 9).
- Phone screen sharing (`PhoneShareService`) stays in the Kotlin app until it is
  ported.
