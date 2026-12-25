# Publish or update an iEvolve PR

1. Verify the target repository, base branch, source owner and branch, diff
   and primary issue. Compare with the intended remote base. Preserve unrelated
   work, including staged files. Commit or push only within the user's request.
2. Look for an open PR with the same source repository, branch and base.
   Reuse the matching PR. For updates, preserve unrelated fields and the
   current draft status unless the user requested a change.
3. Review the complete title and body together, including unchanged fields.
   From the repository root, run the [local check](../SKILL.md#local-check)
   with `--title` and `--body` using a temporary UTF-8 file outside the checkout
   or stdin. Check the issue relationship, test results and redaction by hand.
   Resolve errors before posting. Flag conflicts with existing content outside
   the requested edit instead of silently rewriting it.
4. Confirm the remote head matches the intended commit. Use the GitHub
   integration or `gh`. Open new PRs ready for review unless the user requested
   a draft. If the client creates a draft first, verify the new PR before
   marking it ready. After an uncertain response, look up the same head and
   base before retrying. Avoid duplicates and preserve drafts of uncertain origin.
5. Read back the URL, head SHA, base, title, body, issue links and draft state.
   Report the verified URL and state. If blocked, give the reason and return
   the existing link or the unpublished text. Leave review and merge to
   separate requests.
