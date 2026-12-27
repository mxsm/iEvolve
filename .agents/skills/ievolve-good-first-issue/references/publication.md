# Publishing and splitting issues

## Before writing to GitHub

1. Confirm the intended repository and branch. Search open and closed issues
   and PRs by symptom, symbol and path. Check whether a match already covers
   the task. Link to it instead of opening a duplicate. Edit an existing
   issue only within the requested scope.
2. Read the repository's current labels. Apply the form label and the agreed
   newcomer labels where available. Preserve unrelated labels on edits.
   Report missing labels without inventing equivalents or creating new ones.
3. Check the exact title and body with the [local checker](../SKILL.md#check-the-draft).
   Resolve errors and missing required facts before posting. Use GitHub's
   upload flow for requested, sanitized images. Verify hosted links. Report unavailable
   uploads and omit claims that the images are attached.

## When a split is requested

Group tracked files by owning Cargo package, UI area or documentation topic.
Keep paired translations and the tests for a change together. Check that
each requested change appears in one group and account for shared files.
Give each child its own file list, acceptance criteria and verification.
For a draft, show the proposed hierarchy and stop before making any writes.

For an authorized batch, create or reuse the requested parent. Record each
child's URL, number and ID as you create or reuse it. Link it using GitHub's sub-issue
relationship. The REST `sub_issue_id` takes the child's database ID. GraphQL
uses node IDs. Check the parent's child list before continuing. If linking
fails, stop the batch and report the existing children and missing links.

## Publish and verify

Use the GitHub integration or pass a UTF-8 Markdown file to `gh issue create`
or `gh issue edit` with `--body-file`. After an uncertain response, read back
the server state before retrying to avoid duplicate issues.

Verify each published URL, title, body, labels, attachments and requested
relationships. Report confirmed results in the maintainer's language. For
a split, include the parent, child count and coverage. If publication is
blocked, return the remaining drafts and the specific blocker.
