---
name: ievolve-pr-submitter
description: Write or check iEvolve PR titles, commit messages and PR bodies, or submit and update GitHub pull requests for this repository.
---

# iEvolve PR submission

For a title or commit message, return only the requested line. For a local PR
draft, return the title and body separately. Keep these tasks read-only.
For an explicit request to open or update a PR, also follow
[submission](references/submission.md). Submitting a PR does not authorize a merge.

## Title and commit subject

Write one English line in the form `[ISSUE #<issue>] (<type>) <Imperative summary>`.
Use a single space between the three parts and before the squash suffix.

| Purpose | Text |
| --- | --- |
| PR title or commit before a PR exists | `[ISSUE #6] (feat) Set up the desktop app shell on Tauri 2` |
| Squash commit subject | `[ISSUE #6] (feat) Set up the desktop app shell on Tauri 2 (#16)` |

- Identify the primary issue from the request, linked issues, commits and diff.
  Prefer the specific change over its tracking issue. If the number is missing
  or ambiguous after checking, ask for it. Never guess either number.
- Choose one lowercase type by the main change. Start the summary with a
  capitalized imperative verb. Drop issue labels, branch names, `feat:` prefixes
  and trailing punctuation.
- When writing a commit message for a known PR, append its actual number once.
  For a final squash subject, read the current PR title and number first.
  Keep the suffix out of the PR title, even after publication.

| Type | Primary change |
| --- | --- |
| `feat` | New capability or user-facing enhancement |
| `fix` | Bug fix |
| `perf` | Performance improvement |
| `docs` | Documentation |
| `test` | Test coverage |
| `refactor` | Restructuring without a behavior change |
| `build` | Build system or dependencies |
| `ci` | Continuous integration |
| `chore` | Other maintenance |

## PR body

Fill in the checked-out [PR template](../../../.github/pull_request_template.md)
in English. Keep its heading order, remove comments and use repository-relative
paths. Exclude credentials, private details and local paths, including in logs.

- **Summary** explains the problem and the observable change.
- **Related issues** includes the title issue. Use `- Closes #6` for completed
  work or `- Related to #6` for partial work. List context such as
  `- Related to #5` separately. Never close a tracking issue just for one step.
- **Type of change** checks all applicable boxes. Use Enhancement for `perf`
  or an improvement to an existing feature.
- **Verification** lists actual checks and outcomes, including failures or
  checks skipped. Use the relevant commands in [AGENTS.md](../../../AGENTS.md).
  For memory or learning, describe what persisted across sessions and how
  project isolation was checked.
- **Risks and compatibility** covers applicable data, permission, migration
  and rollback concerns. Omit this section if none apply.

## Local check

From the repository root, [pr.mjs](scripts/pr.mjs) checks the title and prints
it. Add `--body <file>` to check a UTF-8 PR body (`-` reads stdin), or `--pr <number>`
to print the squash subject. The script uses Node.js built-ins and makes no writes.

```sh
node .agents/skills/ievolve-pr-submitter/scripts/pr.mjs --title "[ISSUE #6] (feat) Set up the desktop app shell on Tauri 2" --pr 16
```
