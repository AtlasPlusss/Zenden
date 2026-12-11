# Roadmap

The owner approved Windows x64, a Rust sender and a desktop diagnostic receiver on
2026-12-11. Milestone implementation details remain proposed pending technology evaluation.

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

Android/Kotlin is inactive until explicit authorization. Audio, remote control, recording,
Internet/cloud and full cross-platform compatibility are outside confirmed scope.
