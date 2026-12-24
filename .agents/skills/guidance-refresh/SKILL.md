---
name: guidance-refresh
description: Audit or compact shared agent guidance. Use for cleanup and monthly reviews of local Claude and Codex history.
---

# Guidance Refresh

Follow [Task Workflow](../../../skills/task-workflow.md#6-maintain-agent-guidance). Limit edits to authorized documentation. Leave product code, generated files, configuration, dependencies and external systems unchanged.

## Canonical Guidance

Keep each rule in one place. Link to it elsewhere. Root and platform `AGENTS.md` files route tasks and state non-negotiables. Check history against current source, security requirements and user instructions before promoting lessons.

## Budgets and Format

- Keep root under 800 words and the four always-loaded guides under 3,000 combined. Trim or split skills above roughly 900 words.
- Lead with the load trigger, action, verification boundary and important exceptions.
- Link verified examples. Keep snippets only where they clarify structure. Put commands in command guides or verification matrices.

## Procedure

1. Reuse completed preflight and investigation. Inventory relevant guides, skills and linked contracts. Record word counts, duplicate rules, contradictions, stale references and scope expansion.
2. Check available local memory in `~/.codex/memories/` and `~/.claude/projects/<slug>/memory/`. Replace checkout path slashes with hyphens for each Claude worktree slug. Exclude unrelated repositories, credentials, transient status and private material.
3. For history sweeps, filter Claude `~/.claude/projects/<slug>/*.jsonl` and Codex rollouts in `~/.codex/sessions/` and `~/.codex/archived_sessions/` by `git worktree list`. Start at the previous cutoff or 30 days ago. Widen only for an explicit full sweep. Keep transcripts local. Check surrounding turns for changed requirements, rejected designs and unsupported assumptions.
4. When useful, measure compactions, input/context sizes, agent launches by model and inspection/edit calls. Account for transcript formats, inherited turns, forks and scope. Raw totals cannot establish relative agent efficiency. Exclude model settings and tool failures from policy.
5. Group repeated, costly, security-sensitive or non-obvious lessons. Skip existing rules. Record rejected workarounds, unsafe defaults, transient failures and personal preferences. Preserve justified security, concurrency and wire-test exceptions.
6. Remove obsolete instructions and transient inventories. Verify examples against their stated responsibility. Review the diff before checks and again at handoff.
7. Run [documentation checks](../../../skills/quality-checks.md), verify cited paths and commands and review contradictions. Skip app and Core builds for documentation-only changes. Report changes, rejected lessons, word counts, checks and overlap with existing edits.

## Shared Skill Layout

Edit `.agents/skills/<name>/SKILL.md` with YAML `name` and `description`. Preserve the `.claude/skills` symlink to `../.agents/skills`. Check tracked status despite personal ignore rules. Keep agent hooks and local settings outside the repository.
