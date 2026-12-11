# Zenden

Rust desktop screen-streaming project. The Windows x64 capture diagnostic displays
frame dimensions, sample rate and metadata replacements for a selected source.

Run `cargo run --locked` on Windows. Choose **Select and start**, then pick a window
or display in the Windows selector. Use **Stop** to end the session. See the
[validation guide](docs/TESTING.md) for an interactive check with a test window.

Run `cargo run --locked --bin zenden-loopback` to send and verify 30 generated
BGRA8 frames over a TCP connection on this machine. See the [loopback format](docs/PROTOCOL.md).

Start with [project instructions](docs/AGENTS.md), [current status](docs/STATUS.md),
[proposed architecture](docs/ARCHITECTURE.md), and [tasks](docs/TASKS.md).

The current priority is desktop development. Android/Kotlin requires explicit owner authorization.

.
