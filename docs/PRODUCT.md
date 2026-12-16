# Product goal: extend the Windows desktop

Zenden's primary purpose is to turn a phone or tablet into an additional display
for a Windows PC. Two connected devices should provide two independent extra
displays. With one existing monitor, that gives the user a second and third screen.
The owner requested a single PC-centered graph for all attached devices,
including groups larger than two. Device count is subject to host and driver capacity.

## What the user should be able to do

1. Connect one phone or tablet and see an additional display in Windows Display
   Settings. Choose **Extend**, arrange its position and move a window onto it
   using the normal Windows desktop controls.
2. Connect a second device and move different windows onto the two extra displays.
   Each device shows the content assigned to its own display.
3. Disconnect one device while the other stays usable. Once the session ends,
   Windows updates its display topology and the corresponding stream stops.

Reliability, legibility, latency and explicit connection controls apply to both
single-display and two-display sessions. This acceptance definition focuses on
Windows sending video to each additional display. The owner also approved
viewing the phone screen on the PC over USB using Android capture consent.

## Next technical investigation

The existing capture, H.264 and receiver diagnostics validate the video path.
They do not create an additional Windows display. First prove that an application
can provision one independent display on Windows and get frames from it. Then
verify two simultaneous displays, their identities, and removal of either one.
Desktop or simulated receivers can validate routing before mobile development.

Microsoft's Indirect Display Driver model and IddCx are candidates for this work.
Compare the existing Rust app's capture path with frames delivered directly by an
indirect display driver. Review WDK requirements, installation and signing, rollback,
lifecycle and supported Windows versions before choosing an implementation. The
Rust desktop app remains the first development target. The approved
[Android receiver](../android/README.md) validates decoding. Driver implementation
and production transport require their own decisions.
See [Microsoft's indirect display driver overview](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/indirect-display-driver-model-overview).
