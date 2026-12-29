# Roadmap

**Current plan:** the owner approved the Zenden 2.0 redesign on 2026-12-28. Its ten
phases in [REDESIGN.md](REDESIGN.md#6-plan-por-fases) replace the table below for new
work: baseline, hardware video engine, resilient virtual display, Tauri phone app,
Tauri desktop app, discovery, Wi-Fi, phone-to-PC view, new features, packaging.
The table and scope notes below record the original plan.

The owner approved Windows x64, a Rust sender and a desktop diagnostic receiver on
2026-12-11. Milestone implementation details remain proposed pending technology evaluation.

The [primary product goal](PRODUCT.md) is extending the Windows desktop onto one
or two phones or tablets. The existing desktop streaming work is the foundation.
The next architectural milestone is an independent Windows display that can feed
a diagnostic receiver. After validating one display, validate two distinct displays
and disconnect either without interrupting the other. Evaluate the mobile receiver
and authenticated device transport after the Windows display design is understood.

Follow the [Windows host work plan](WINDOWS-HOST-PLAN.md) for the order of work,
which diagnostics to reuse, the test-machine baseline and acceptance checks for
one or two additional displays. Host work takes priority over mobile development.

| Phase | Outcome | Prerequisites |
| --- | --- | --- |
| 0 | Audited environment, Gitflow and operational documentation | Empty repository inspection |
| 1 | Evaluate technologies, approve critical choices, define contracts for approved Windows MVP | Phase 0; OS/MVP approved |
| 2 | Explicit source selection, start/stop capture and measured frames | Capture decision and contract |
| 3 | Bounded frame processing and codec round-trip | Frame contract and codec decision |
| 4 | Diagnostic receiver and controlled end-to-end stream | Session/wire/trust contracts |
| 5 | Desktop controls, visible state and actionable errors | Testable engine lifecycle |
| 6 | Security review, recovery and sustained real-hardware validation | Authentication and encryption implemented early |
| 7 | Measured optimization, packaging and release candidate | Stable validated vertical slice |

The initial Kotlin receiver and Android emulator validation are approved. This
diagnostic runs alongside the Windows host work. Android touch input is scoped to
its assigned Windows extended display. Audio, Windows-to-Android control, recording,
Internet/cloud and full cross-platform compatibility are outside confirmed scope.
