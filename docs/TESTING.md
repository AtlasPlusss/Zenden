# Validation strategy

There is no Cargo.toml, source or test suite. Application compilation, linting, tests,
capture, streaming and performance validation are NOT_EXECUTED, not PASSED.
Do not manufacture a crate or failing Cargo invocation to imply application validation.

Foundation checks: inspect Git state/history/remote refs/worktrees, verify Rust tools,
check tracked Markdown links and whitespace, review instructions against the mandate,
and verify clean develop after integration. Record actual outcomes in STATUS.md.

After an approved Cargo project exists, adapt these checks to its target/features:

```text
cargo fmt --all -- --check
cargo check --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release
```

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
