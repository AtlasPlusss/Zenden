# Task register

## TASK-001 — Establish audited repository foundations

- Priority: P1; complexity: medium; impact: project-wide; risk: low (documentation/Git only).
- Owner: Master Agent; dependencies: none; branch: chore/task-001-repository-foundations.
- Worktree: primary repository, see WORKTREES.md.
- Status: IN_REVIEW; initial baseline 3cec855, independent QA and closing integration in progress.
- Acceptance: preserve existing work; audit Git/toolchain; establish permanent refs;
  record all permanent instructions, scope, architecture proposals, risks and executable
  next steps; local Conventional Commit; review and validate resulting Git state.
- Validation: documentation links/whitespace, Git diff/status/refs/worktrees, independent review.

## TASK-002 — Evaluate first desktop vertical slice

- Priority: P1; complexity: medium; impact: architecture; risk: native/media/licensing.
- Owner: Master Agent; status: PLANNED; branch/worktree: not created.
- Dependencies: TASK-001 closure. Windows x64 sender/diagnostic receiver scope approved
  by the owner on 2026-12-11; critical technology decisions remain open.
- Scope: research current primary docs, compare capture/UI/codec/transport options,
  verify native build prerequisites, present critical choices and define frame/session
  contracts plus a controlled validation plan. No application implementation yet.
- Acceptance: evidence-backed alternatives, trade-offs, licensing/security/distribution
  implications, explicit owner decision gates and achievable hardware test plan.

## TASK-003 — Implement approved capture diagnostic

- Priority: P1; complexity: medium; impact: first runnable slice; risk: native/GPU.
- Owner: future capture specialist; status: BLOCKED; branch/worktree: not created.
- Dependencies: accepted TASK-002 target/backend and frame/cancellation contracts.
- Proposed acceptance: explicit start/stop and source, bounded frames, no hidden capture,
  meaningful errors and actual target-machine build/capture validation.

## Parallelism and ownership

Master owns shared contracts, Cargo files and central docs. A QA specialist may review
TASK-001 independently after its baseline exists, without touching those files. Future
capture/media/network agents need approved contracts and distinct file ownership first;
no speculative feature branches or agents are active.
