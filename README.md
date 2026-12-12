# Zenden

Rust desktop screen-streaming project. The Windows x64 capture diagnostic displays
frame dimensions, sample rate and a local H.264 decoded preview for a selected source.

Run `cargo run --locked` on Windows. Choose **Select and start**, then pick a window
or display in the Windows selector. Use **Stop** to end the session. See the
[validation guide](docs/TESTING.md) for an interactive check with a test window.

Choose **Send to local window** to open a separate receiver for the source you
select. Zenden sends that preview through a private child-process pipe. Close the
receiver or press **Stop** in the capture window to end the session.

Run `cargo run --locked --bin zenden-loopback` to send and verify 30 generated
BGRA8 frames over a TCP connection on this machine. See the [loopback format](docs/PROTOCOL.md).

Run `cargo run --locked --release --bin zenden-codec` on Windows to verify and
time a local H.264 round trip. See the [codec experiment](docs/TESTING.md#native-codec-experiment).

To test the independent receiver, start `cargo run --locked -- --receive-synthetic 7800`
and then run `cargo run --locked --bin zenden-peer -- send 7800` in another terminal.
The second command sends a generated H.264 pattern to the receiver window.

Start with [project instructions](docs/AGENTS.md), [current status](docs/STATUS.md),
[proposed architecture](docs/ARCHITECTURE.md), and [tasks](docs/TASKS.md).

The current priority is desktop development. Android/Kotlin requires explicit owner authorization.

.
