# Worktree and agent registry

Secondary worktree root: C:/Users/benja/Desktop/ATLAS/zendenProject/Zenden-worktrees.
It is outside the repository, initially absent, and will be created only for a ready task.

## Primary foundation / integration worktree

- Task ID: TASK-001.
- Agent ID / role: /root, Master Agent.
- Path: C:/Users/benja/Desktop/ATLAS/zendenProject/Zenden.
- Initial branch/base: unborn main; no base commit exists.
- Work branch: chore/task-001-repository-foundations (to be created before commit).
- Intended integration branch: develop; main/develop will share the initial
  documentation baseline only. Later main integrations require owner authorization.
- Current commit: unborn during initial audit; resolve actual HEAD with git rev-parse HEAD.
- Status: IN_PROGRESS.
- Owned modules: repository administration and central documentation.
- Allowed files: AGENTS.md, README.md, .gitignore, docs/**.
- Restricted files: no unrelated or application files; no remote publication.
- Dependencies: none.
- Validation: native standalone probe PASSED; documentation review pending.
- Integration: initial baseline pending, then develop is the Master integration checkout.

## Planned independent QA review

- Task ID: TASK-001 (independent review subtask).
- Agent ID: not assigned; role: QA reviewer; status: PLANNED, not active.
- Branch: test/task-001-foundation-review.
- Path: C:/Users/benja/Desktop/ATLAS/zendenProject/Zenden-worktrees/test-task-001-foundation-review.
- Base branch/commit: develop at the committed documentation baseline (not yet created).
- Allowed files: docs/agent-reports/task-001-foundation-review.md only.
- Restricted: all central docs, configuration and application files; reviewer must not integrate.
- Dependencies: completed baseline, actual branch/worktree verification, self-contained assignment.
- Validation/integration: pending activation; no code or dependency changes expected.

No feature/mobile agents or worktrees are active. Close a review worktree only after
delivery, reviewed merge, validation and verification of clean merged owned state.
