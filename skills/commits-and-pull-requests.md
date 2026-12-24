# Commits and Pull Requests

Use for commits, rebases, pushes and PR work.

## Commits

- Run applicable [Quality Checks](quality-checks.md) before committing or pushing. Stage only task-owned paths or hunks. Preserve existing staged changes, never use `git add -A` in shared checkouts and inspect the staged diff.
- Use the same imperative subject for the commit and PR title, at most 72 characters. Optionally prefix `TUI:`, `Core:` or `Docs:`. Describe the failure, outcome or simplification in everyday words. Omit implementation details and semicolons. Append TODO IDs in parentheses, e.g. `(MOD320)`.
- An optional commit body briefly explains the problem or steps, fix and tests. Omit diff recaps, attribution trailers, `Co-Authored-By` and session links from commits and PRs.
- Read and fill [the PR template](../.github/pull_request_template.md) even when using `gh pr create --body`, which skips it.
- Follow the requested commit shape. Keep cross-stack features in independently buildable commits ordered by dependency (Core, providers or swaps, apps). Ask before unrequested squashing or splitting.

## Publication Boundaries

- Branch creation, switching, committing, rebasing, pushing, force-pushing, opening PRs or issues, replying and resolving threads each require authorization. Use the current branch unless directed otherwise. Ask if the upstream is missing or rejects the push.
- Rebase only for conflicts, explicit requests or release requirements. Fetch the intended upstream, verify branch, worktree, local edits and base, then rerun focused checks after conflict resolution.
- Rebasing or amending grants no push permission. For authorized rewritten history, verify the remote branch and use `git push --force-with-lease`. Never force unconditionally.
- During review, batch fixes locally for one authorized update per round. Avoid per-comment amends or force-pushes.
- Push only after all applicable local checks pass. Continue work while CI runs. Treat CI failures as findings for the next commit.
