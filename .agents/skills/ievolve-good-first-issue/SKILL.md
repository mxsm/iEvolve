---
name: ievolve-good-first-issue
description: Help iEvolve maintainers draft, split or publish good first issues for new contributors, including tasks grouped by crate or UI area.
---

# iEvolve good first issues

Turn a maintainer's request, diff, error report or screenshot into a task a
first-time contributor can pick up. Keep drafts local. Follow
[publication](references/publication.md) for requested GitHub changes or
parent and child issues. An issue request alone gives no permission to
implement the change, open a PR or merge it.

## Choose a small task

- Check [AGENTS.md](../../../AGENTS.md), the relevant source, tests and
  manifests. Compare local edits with the target branch before describing
  the current behavior. Flag work already done or in progress.
- Check reported paths and symbols against the checkout. For a bug, separate
  the reported symptom from any reproduction you verified. Leave unknown
  steps or environment details for the maintainer to confirm.
- Pick one outcome a contributor can verify independently. If the work still
  requires a decision about permissions, stored data or a public interface,
  identify that decision and propose a smaller task with agreed behavior.
- Give repository-relative paths, the starting symbol or heading and what
  to change in each file. Include observable acceptance criteria, behavior
  to preserve and a focused check from the repository root. Separate checks
  for the contributor from results you actually observed.
- See [examples](references/examples.md) for a complete draft and how to
  scope changes to Rust code, desktop translations and documentation.

## Write the issue

Read the matching [issue form](../../../.github/ISSUE_TEMPLATE/). Use its
title prefix, label and field order. Write public text in English. Use the
form's field labels as `###` headings and fit the guidance above into those
fields. Omit unused optional fields. Report missing facts separately.

| Intent | Prefix | Form label |
| --- | --- | --- |
| Reproducible defect | `[Bug]` | `bug` |
| Improve existing behavior or its test coverage | `[Enhancement]` | `enhancement` |
| Fix documentation or a translation | `[Docs]` | `documentation` |
| Ask for clarification | `[Question]` | `question` |
| Add a new capability | `[Feature]` | `feature` |

For a claimable task, suggest `good first issue` and `help wanted` alongside
the form label. Keep open design questions separate from newcomer tasks.
For a draft, return the title, form, proposed labels and body. For a title
request, return just the title.

## Check the draft

From the repository root, pass the exact body as UTF-8 on stdin or replace
`-` with a Markdown file. The [checker](scripts/issue.mjs) reads the local
forms, checks the title, sections and common local paths, then prints the
form and its labels. It makes no writes or network requests.

```sh
node .agents/skills/ievolve-good-first-issue/scripts/issue.mjs --title "[Enhancement] Test the title bar controls with the Space key" --body -
```

Review the English, file list and commands by hand. Remove secrets, private
prompts and identifying details, including those in screenshots and logs.
