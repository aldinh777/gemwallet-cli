<!-- One row per thing a CLI user, Core caller or Dynode operator sees: the case, what should happen, what happened on main, what happens now. A short value in each cell, the value itself and never "wrong" or "fixed". Last, the nearest case that stays the same. Delete the table only when the change shows nowhere: a refactor, tests, docs. -->

| What | Expected | Before | After |
| ---- | -------- | ------ | ----- |
|      |          |        |       |

**Why:** <!-- What goes wrong today, in a few plain sentences or numbered steps a reader can retell, with one concrete case: the amount, screen or network. For a refactor, the rule written twice or the code nothing calls. For a feature, what the user could not do. -->

**What changed:** <!-- The fix in a sentence: what happens now, not the function that changed. One sentence per independent change; a numbered list in reading order when there are several or the diff is large. End with "No behavior change" when that is so. -->

**Proof:** <!-- What was tested, one result per Proof of Done row (skills/quality-checks.md): the test that fails on main, a terminal flow with test data, before and after measurements. What was not run, in one line. A result, not the commands that produced it. -->

<!-- Only when it applies, one line each:
**Behavior change:** what terminal users or Core callers see differently and no table row carries.
**Not in this PR:** the sibling left out and where it is tracked.
**Deploy:** a setting or rollout order the change needs.
Related change or discussion, if available
Leave out what the diff and CI carry: file paths and identifiers, command lists, test counts, checklists. A body that needs two Whys is two PRs. -->
