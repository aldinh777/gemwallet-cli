# Task Workflow

Apply to every task. Keep prose unwrapped in docs, skills, commits and PRs. Use one paragraph per block and one list item per line. Preserve code, tables and headings.

## 1. Establish the Task Contract

- Investigations and reviews stay read-only unless fixes are requested. Leave changes uncommitted and external systems unchanged unless authorized. Follow [publication boundaries](commits-and-pull-requests.md#publication-boundaries). Honor authorization already given in this session.
- Confirm repository, checkout, branch and `git status --short`. Preserve unrelated edits. Avoid stashing. If unavoidable, label and verify the stash before restoring.
- Fetch only when needed. Record exact review base and head. Compare PRs against their own bases, using `git range-diff` when bases differ. Inventory threads separately.
- State scope, security and compatibility assumptions. Before changing behavior, read the area's [product page](../docs/development/README.md). Resolve changes to stated product rules with the user before editing. Document durable user-facing rules there alongside the change. Omit release notes, minimum app versions and implementation details.

## 2. Ground the Change Before Editing

- Trace input through the owner to consumers. Check entry point, immediate callers, comparable code and tests/testkit against current contracts. Declarations, generated models and registrations alone cannot prove behavior.
- For behavior changes, briefly share intent, owner, reference and checks. No separate approval or design document required.
- For large refactors or audits, identify architectural baseline and affected surfaces, then freeze the range. Separate observations, proposals and upstream compatibility claims.

## 3. Run a Tight Implementation Loop

- Change the owner and tests before consumers. Keep working checkpoints between layers. Revisit ownership and remove rejected designs before replacing them.
- Before closing checks, inspect the task diff for unnecessary abstractions, duplicate paths, dead code, stale fixtures, unused imports, inconsistent naming and debugging leftovers. Keep cleanup in scope.

## 4. Verify the Actual Result

After branch switches confirm the workspace and lockfile. Follow [Quality Checks](quality-checks.md) through [Proof of Done](quality-checks.md#proof-of-done).

## 5. Hand Off a Reproducible State

Confirm final status and review subsequent edits, including formatter changes. Report changes, commands, results, risks and reasons for missing proof. For wallet-critical work, disclose skipped records, swallowed errors and untested branches. Identify CI-only checks.

## 6. Maintain Agent Guidance

At handoff, evaluate corrections and costly discoveries. Fix demonstrably wrong guidance during implementation or authorized guidance work. Otherwise suggest where the lesson belongs. Keep procedures in `skills/`, platform rules beside the platform, contracts in `docs/` and rationale in decision records. Exclude temporary paths, credentials, transient status and unverified workarounds. Use [Guidance Refresh](../.agents/skills/guidance-refresh/SKILL.md) for periodic sweeps.
