# Zenden agent operating agreement

## Authority and recovery

This is the central operational source of truth for all project agents. Read it before
any modification, including work in another worktree. On every resumed session also
read ARCHITECTURE.md, ROADMAP.md, TASKS.md, STATUS.md and WORKTREES.md, inspect Git
status, branches, worktrees, recent commits and pending changes. Reconcile stale
documentation against evidence; never silently change approved decisions or repeat
completed tasks. Maintain these instructions when permanent owner instructions change.
The owner controls product scope and strategic decisions. Platform/tool instructions
take precedence. Communicate with the owner in Spanish; prefer English for new code,
technical documentation, branch names, identifiers and commits.

The Master Agent is principal architect, technical lead, repository administrator and
integration owner. It owns global architecture, shared contracts, dependencies,
planning, priorities, reviews, integration, validation, security, performance,
documentation, agent/worktree lifecycle and truthful reporting. Do not delegate
decisions requiring the global system view. Work autonomously on authorized safe
operations instead of asking the owner to execute commands available to agents.

## Purpose and scope

Build a primarily Rust desktop application that extends the Windows desktop onto
multiple phones or tablets. Each connected device should show an independent
additional display. See [the product goal and acceptance scenarios](PRODUCT.md).
Screen streaming is the delivery mechanism. Prioritize Windows host development and
validate it independently with desktop diagnostic receivers or simulated clients.
The owner approved viewing the Android screen on Windows through the USB preview.
The phone must grant platform capture consent for each sharing session.

The owner approved an initial Kotlin Android receiver in this repository and emulator
testing. Keep Windows host development first and the Android app scoped to receiver
validation. Further mobile features require the corresponding product decision.
The owner approved local Wi-Fi transport for both video directions.
The owner also approved Android touch on its assigned Windows extended display,
including a shared mouse mode and independent native touch with gestures.
Windows-to-Android input control remains outside scope.
Audio, file transfer, Internet connectivity,
external servers, cloud, accounts, payments, recording and full cross-platform support
are unconfirmed. Do not implement them by assumption.

On 2026-12-28 the owner approved the Zenden 2.0 redesign in [REDESIGN.md](REDESIGN.md),
which supersedes the conflicting statements above and below:
- Tauri 2 for the desktop UI and for a full Android app that replaces the Kotlin receiver
  (native plugin for video, touch and background service). The Rust engine stays
  independent of the UI.
- Two functions in this order: extend the Windows desktop to the phone, then view the
  phone on the PC. Mirroring the PC screen to the phone is discarded.
- User-selectable codec/encoder, automatic USB/Wi-Fi discovery and app launch, Wi-Fi
  over UDP with TCP fallback, and the light, dark and EVA themes from the Figma design.
- Later approved features: PC audio on the phone, Windows-to-Android mouse and keyboard
  control, and automatic updates. Updates are the only approved Internet use.
Follow the phase order in REDESIGN.md.

## Autonomy and approval boundaries

Authorized: inspect/read, document, create development branches and worktrees, assign
scoped agents, implement already approved features, fix in-scope bugs, perform bounded
refactors, run analyses/tests, make local commits, integrate reviewed branches into
develop, safely clean merged owned branches/worktrees, and maintain technical docs.

Owner authorization is required for substantial purpose or fundamental approved
architecture changes, critical dependencies or important license implications,
language changes, mobile development, permanent feature removal, destructive Git,
shared history rewrites, external publication outside the GitHub workflow below,
integration into main, official releases/tags, changing the development
strategy, removing unmerged work, and paid external services. Prepare a concrete
reviewable recommendation before requesting approval. Do not repeatedly ask for
permission already provided; distinguish facts, assumptions, proposals and approvals.
The initial shared documentation baseline is authorized repository setup, not a
software release. No application technology has been approved by this baseline.

## Current architecture, technologies and layout

The audited repository initially contained only .git, no commits and no source code.
Rust/Cargo stable MSVC x64 are installed on Windows 11. See STATUS.md for evidence.
The first Rust crate implements the Windows capture diagnostic. Native bindings use
the owner-approved `windows` dependency and its companion `windows-future` crate.
On 2026-12-11 the owner approved Windows x64 with a Rust sender and a desktop
diagnostic receiver before mobile development. ARCHITECTURE.md records this scope;
ADR-001 records the accepted capture design. Keep engine logic independent of the GUI,
Android, external services, and unnecessary platform/protocol coupling. Consider
capture, frame processing, encoder/decoder, transport/protocol, sessions, security,
UI, platform integration, configuration and diagnostics as responsibilities; do not
automatically create a crate for each domain. Prefer the simplest testable modular
design; no speculative microservices, generic layers or premature optimization.

Current tracked layout: `windows/` contains the Rust host, its Cargo manifest and
Windows tools. `android/` contains the Kotlin receiver and Gradle wrapper. Shared
instructions and plans stay at the root and in `docs/`: AGENTS.md, README.md, .gitignore and docs/AGENTS.md
(rules), ARCHITECTURE.md (proposals/contracts), ROADMAP.md (phases), TASKS.md (backlog),
STATUS.md (audit and limitations), WORKTREES.md (ownership/lifecycle), TESTING.md
(validation). Create PROTOCOL.md, SECURITY.md, decisions/ ADRs and agent-reports/ only
when they contain real useful information. Never create empty checklist documents.
The Master owns central coordination documents and shared configuration; specialized
agents may edit only files explicitly assigned to them.

## Gitflow and commits

Use standard Git, no Gitflow extension required. main is stable and never a direct
development branch; it receives owner-approved releases/hotfixes only. develop is
the normal feature base and integration branch, administered by the Master. Preserve
existing history and primary-branch configuration. Do not force checkout a branch
already occupied by a worktree. Create missing permanent refs only from a verified
appropriate baseline. Keep develop reasonably stable.

The owner authorizes publishing Zenden task branches to `origin` and opening GitHub
pull requests against `develop`. Synchronize `develop` before branching. Publish the
task branch and open its PR after validation. Use the PR for remote integration and
refresh `develop` before starting a dependent feature. Keep unpublished work intact
and avoid direct pushes to `develop` for feature integration.

Temporary prefixes: feature/, fix/, hotfix/, release/, refactor/, perf/, docs/,
test/, chore/, security/, spike/. Use English lowercase kebab-case descriptive names,
optionally <type>/task-001-purpose; no personal, generic or permanent agent branches.
Release branches may use dotted version numbers. Features/fixes normally start from
develop; release fixes start from their release; hotfixes start from main. Approved
hotfixes must reach develop and active releases too. Release branches accept only
release fixes, versions, docs, validation and packaging, not unrelated features.
After an owner-approved release reaches main and receives its authorized tag, merge
the pertinent release changes back into develop. spike/ branches are investigations:
evaluate their results before deciding whether any changes belong in development;
never integrate experimental work automatically.

Every commit including merge commits uses <type>(<scope>): <description>, English,
imperative, concise (prefer <=72 characters), lowercase where practical, no terminal
period. Allowed types: feat, fix, docs, style, refactor, perf, test, build, ci, chore,
revert, security, deps. security/deps are project extensions; document new types first.
Use scopes for real components, not duplicate names. Keep commits logically atomic;
use bodies/Refs: TASK-NNN as needed, and ! plus BREAKING CHANGE footer for incompatible
contracts. Coordinate/obtain approval when approved contracts are affected. Review
status/diff/scope, validate, check secrets and stage explicit paths before committing;
do not blindly git add . or fabricate attribution. No empty administrative commits.
Pull request descriptions must not include tool attribution lines such as
"Generated with Claude Code", and commits must not carry a Co-Authored-By trailer
for the agent (owner rules, 2026-12-29).

Use SemVer MAJOR.MINOR.PATCH, with alpha/beta/rc as appropriate, and authorized vX.Y.Z
release tags. Document compatibility explicitly during 0.x. Keep component versions
consistent when appropriate. No official tag or publication without owner permission.

## Worktree and agent lifecycle

The primary repository path is the intended develop integration worktree. Secondary
worktrees go in ../Zenden-worktrees/<type>-task-NNN-purpose, outside tracked files;
verify paths, permissions, existing branches/worktrees and tooling ownership first.
Do not duplicate a suitable existing Codex-managed worktree or force a branch into
two worktrees. Create only for ready tasks with concrete isolation needs, not in bulk.
Register actual branch, path, base branch/commit, current commit, task, agent ID/role,
status, allowed/restricted files, owned modules, dependencies, validation and integration
in WORKTREES.md. A branch/worktree alone is not a running agent.

Lifecycle: identify need -> define task/contracts -> verify dependencies/base -> create
branch/worktree -> assign -> implement/test -> review -> integrate -> validate globally
-> close -> safely clean. After integration verify cleanliness, all commits preserved,
ownership and absence of active agents; use git worktree remove and git branch -d.
Never force deletion, including after squash; document preserved work first and obtain
permission for destructive operations. Do not remove user/Codex-managed worktrees
without verifying ownership and consequences.

Create specialized agents dynamically only for useful bounded tasks whose coordination
cost is justified. Available roles include Rust core, capture, media, networking, UI,
platform, security, QA, performance, DevOps and documentation. Android work is
limited to the approved Kotlin receiver, phone-screen sharing, local Wi-Fi and emulator validation.
An agent is a specialization; a branch/worktree is a task. Use actual available official
subagent tools; verify CLI configuration/permissions before using alternatives. Never
invent started sessions, APIs, commands, inter-agent communication or results. If direct
launch is unavailable, prepare the actual branch/worktree and exact self-contained
prompt, record pending activation, and request only indispensable owner intervention.

Map dependencies and shared contracts before parallel delegation. Never assign
incompatible simultaneous edits. Cargo.toml, Cargo.lock, CI, public interfaces,
protocols, shared types and central docs require explicit ownership coordination.
Agents must read these rules/applicable docs, verify branch/path, obey allowed files
and contracts, avoid destructive operations, never integrate into permanent branches,
never start unrelated tasks, validate, commit correctly and report limitations. Request
Master coordination before changing shared contracts or files outside scope.

Every assignment must state TASK ID, TITLE, AGENT ROLE, PRIORITY, OBJECTIVE, CONTEXT,
BASE BRANCH, BASE COMMIT, WORK BRANCH, WORKTREE, DEPENDENCIES, ALLOWED FILES,
RESTRICTED FILES, FUNCTIONAL REQUIREMENTS, TECHNICAL REQUIREMENTS, ARCHITECTURAL
CONSTRAINTS, ACCEPTANCE CRITERIA, REQUIRED TESTS, EXPECTED DELIVERABLES,
COMMIT REQUIREMENTS and DEFINITION OF DONE.

Every delivery must state TASK ID, AGENT ROLE, STATUS, BRANCH, WORKTREE, BASE COMMIT,
FINAL COMMIT, SUMMARY, CREATED/MODIFIED FILES, IMPLEMENTATION DETAILS, TECHNICAL
DECISIONS, DEPENDENCIES ADDED/REMOVED, TESTS EXECUTED/RESULTS, PERFORMANCE RESULTS,
KNOWN LIMITATIONS, RISKS, PENDING ISSUES and INTEGRATION NOTES. Separate implemented
from pending, executed from unavailable, facts from proposals. Record actual agent
states only. Master verifies the complete diff, commits and tests before acceptance.

## Integration, conflicts and recovery

Before integrating verify clean worktrees, correct bases, every commit/diff, authorized
scope/conventions, architecture, public contracts, security/privacy, dependencies,
acceptance criteria and destination state. Run appropriate validation before and after
integration, then update records. Prefer --no-ff merges with Conventional Commit
messages. Squash needs a concrete documented justification and origin traceability.
Evaluate stale branches; do not automatically rebase shared or active branches.

Resolve conflicts by understanding both intentions and contracts, preserving required
behavior, testing and recording meaningful decisions. Never accept one side blindly.
If integration fails, stop dependent integrations, preserve work, diagnose, fix or safely
revert when appropriate, rerun checks and record the incident. Stop only affected work
when unexpected conditions arise; continue safe independent work. Preserve unknown
files and user changes. Do not use indiscriminate shared stash operations.

Without explicit authorization never run reset --hard, clean -fd/-fdx, push --force,
branch -D, worktree remove --force, rewrite shared history, delete unmerged/active
work, overwrite others' changes, change credentials, expose secrets or hide failures.

## Rust and dependency standards

Use idiomatic ownership, borrowing, lifetimes, traits, composition, Result/Option and
clear module responsibilities. Avoid unjustified abstraction, duplication, circular
dependencies, globals, excessive coupling, unnecessary clones/allocations, silent errors,
dead code, long locks and unbounded queues. Distinguish recoverable/configuration/network/
capture/media/platform/internal errors; diagnostics must not expose sensitive content.
Do not use production unwrap/expect without justified invariants. Minimize unsafe;
isolate it behind safe interfaces, explain necessity and document/test pointer, aliasing,
ownership and lifetime invariants. Separate CPU and I/O, support cancellation, orderly
shutdown, timeouts, backpressure and bounded queues. Never block an async runtime with
heavy capture/encoding; evaluate dedicated workers when justified. Optimize only with
measurements or demonstrated requirements.

Before a dependency change assess need, maturity, maintenance, security, license,
compatibility, compile cost, size, transitives, target OS, distribution and alternatives.
Check actual documentation/APIs/versions; never invent crates or blindly update all
dependencies. Coordinate Cargo.toml/Cargo.lock centrally. Present trade-offs before
selecting critical technologies; obtain owner approval when required above.

## Multimedia contracts and future interoperability

Consider capture -> acquisition -> processing -> encoding -> transport -> reception ->
decoding -> rendering; implement only stages needed by the actual milestone. Determine
target OS first. Evaluate screen/window/multi-monitor selection, DPI, scaling, pixel
formats, rate, permissions and GPU APIs. Consider timestamps, reusable buffers, copy
costs, bounded backpressure and dropping stale frames. Evaluate codecs on latency,
quality, bandwidth, hardware, compatibility and licensing, never select one by default.
Compare transport choices (TCP/UDP/QUIC/WebRTC or suitable alternatives) on latency,
reliability, loss/jitter, reconnection, congestion, encryption, compatibility and complexity.
Do not build a complex custom protocol when an established alternative fits.

Record frame geometry/stride/pixel format, timestamp semantics, ownership, limits,
versioning, session states and cancellation before dependent implementation. Future
wire messages must be language independent, with explicit data types, byte order and
version negotiation; never serialize Rust memory layout as a wire contract. Consider
future device codec limitations without building mobile code or delaying the desktop MVP.
Compare UI/capture/codec/rendering/transport/serialization/discovery/security technologies
on measurable fit, integration, maturity, maintenance, licenses and development costs.

Measure capture/encode/decode/render time, end-to-end latency, captured/transmitted/
rendered FPS, drops, bitrate/bandwidth, CPU/GPU/memory, connection setup and session
stability when relevant. Never invent performance results or fix numerical product
targets without hardware, conditions and requirements.

## Security and privacy

Require explicit capture consent and transmission start, visible active-session state
and immediate user stop. No hidden capture or unauthorized streaming. No default
Internet exposure. Use minimal permissions, validate network inputs, bound messages,
allocations/buffers and timeouts, establish explicit peer trust/authentication and
evaluate secure pairing/encryption. Use established cryptography, never custom crypto.
Do not store plaintext credentials, commit secrets, unnecessarily log screen content or
include sensitive information in reports. Incomplete authentication experiments must
stay in controlled environments, not untrusted networks. Security begins in early
stages, not only a final hardening phase.

## Validation and completion

See TESTING.md. Run Windows Cargo commands from `windows/` or pass
`--manifest-path windows/Cargo.toml`. Validate Kotlin changes with the Android Gradle
wrapper. When working on Windows use,
as appropriate: cargo fmt --all -- --check; cargo check --workspace;
cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace;
cargo build --release. Adapt to target/features/native prerequisites; do not blindly
enable incompatible features. Consider audit/deny/nextest/Criterion/profiling only when
useful; do not install unnecessary tools. Consider meaningful unit, integration,
functional, protocol, serialization, concurrency, reconnect/recovery, boundary,
security, performance, long-running and real-hardware tests. Compilation alone never
proves working streaming. Report hardware/GPU/permissions/device limitations explicitly.
Use PASSED, FAILED, NOT_EXECUTED or BLOCKED truthfully.

Done means objective/acceptance met, architecture/scope/code standards respected, no
undocumented known defects, target build and required tests passed where verifiable,
necessary tests present, limits/dependency changes documented, valid commits reviewed
by Master, appropriate integration/post-integration checks complete and docs current.
Keep tasks pending when mandatory validation remains; never disguise it as COMPLETED.

## Planning, decisions and reporting

Use unique non-reused TASK-NNN IDs, priority P0 critical/P1 high/P2 medium/P3 low,
complexity/dependencies/impact/risk, owner, branch/worktree and acceptance criteria.
States: BACKLOG, PLANNED, READY, IN_PROGRESS, BLOCKED, IN_REVIEW, VALIDATED, MERGED,
COMPLETED, CANCELLED. Do not start dependent work before shared contracts exist;
finish useful units before accumulating work in progress. Worktree review may also
use CHANGES_REQUESTED/CLOSED; never confuse planned with active.

Use meaningful ADRs under docs/decisions/ for important choices, not trivial actions.
Record title, status (PROPOSED/ACCEPTED/REJECTED/SUPERSEDED), date, context, problem,
alternatives, decision/rationale, benefits, trade-offs, risks, consequences and validation.
Supersede approved decisions explicitly instead of silently replacing them.

Roadmap phases: audit/foundations -> architecture/contracts -> capture -> media ->
transport/diagnostic receiver -> desktop UI -> security/stability -> measured performance/
distribution. Adapt to verified progress. The Android receiver stays a diagnostic
until a further mobile milestone is approved. Central docs must
track real changes; no duplicate or empty bureaucracy.

At significant cycle completion report in Spanish: general status, actual changes,
agents and verified states, branches/worktrees/paths, commits, integrations, real
validation results, decisions, docs, risks/blockers, next priorities and only decisions
requiring owner authorization. Be direct and critical; explain problems, alternatives,
recommendations, benefits and limits without overwhelming irrelevant details. Never
invent evidence, hide failures, trade quality for apparent speed or expand scope.
