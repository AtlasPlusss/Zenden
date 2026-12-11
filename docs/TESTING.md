# Validation strategy

Foundation checks: inspect Git state/history/remote refs/worktrees, verify Rust tools,
check tracked Markdown links and whitespace, review instructions against the mandate,
and verify clean develop after integration. Record actual outcomes in STATUS.md.

Run these checks on Windows x64 for the capture diagnostic:

```text
cargo fmt --all -- --check
cargo check --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo build --locked --release
```

## Interactive capture check

1. Run `cargo run --locked` and open a test window with non-sensitive content.
2. Click **Select and start** and cancel the picker. Confirm the app returns to an
   idle state. Open the picker again and select the test window.
3. Change the test window content. Confirm the capture indicator is visible and
   that the diagnostic reports increasing frame counts and the source dimensions.
   Resize the test window and confirm that the reported dimensions update.
4. Click **Stop**. Confirm the indicator disappears and the diagnostic stops
   updating. Start again and close the source. Repeat once by closing Zenden
   during capture. Record each outcome and the display scale and GPU driver.

The UI reports average capture FPS, replacement count for the one-slot metadata
queue and the age of the most recent displayed sample. These measurements do not
describe platform drops or video delivery latency.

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
