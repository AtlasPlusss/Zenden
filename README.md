# Zenden

Zenden aims to use a phone or tablet as an additional Windows display.

- [`windows/`](windows/) contains the Rust host and capture, codec and receiver diagnostics.
- [`android/`](android/) contains the Kotlin receiver for the emulator test sequence.

Run `cargo run --manifest-path windows/Cargo.toml --locked` on Windows. Choose **Select and start**, then pick a window
or display in the Windows selector. Use **Stop** to end the session. See the
[validation guide](docs/TESTING.md) for an interactive check with a test window.

Choose **Send to local window** to open a separate receiver for the source you
select. Zenden sends that preview through a private child-process pipe. Close the
receiver or press **Stop** in the capture window to end the session.

See the [Android emulator guide](android/README.md) for the two-platform test.
The [Windows host plan](docs/WINDOWS-HOST-PLAN.md) tracks virtual display milestones.

Start with [project instructions](docs/AGENTS.md), [current status](docs/STATUS.md),
[proposed architecture](docs/ARCHITECTURE.md), and [tasks](docs/TASKS.md).
