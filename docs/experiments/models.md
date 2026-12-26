# OpenAI model and edit-format comparison

The [ten synthetic tasks](../../tests/fixtures/model-tasks) cover a configuration edit, a compiler error, a regression test, a signature change, diagnosis, code and documentation, a three-file rename, extraction of a helper, eight coordinated edits and 30 sequential updates. A judge saw the candidate files and hidden checks. The model received only the task, its input files and the tool contract. The sequential task exposed one instruction at a time.

Before scoring, all ten unchanged inputs failed and all ten reference solutions passed. Checks ran in disposable network-disabled Docker containers with Rust 1.95, Python 3, a read-only root and no host mounts. The host applied structured edits in memory. A tool could update only existing fixture files.

## Results

Each request used standard processing, medium reasoning effort, `store: false` and full conversation history. A run counted only if every tool call matched the schema and the final checks passed.

On 2026-12-26 we selected **gpt-6.1-terra, medium, search_replace**. The formats tied on Sol and search and replace cost less. All three models cleared 16/20. Terra had the lowest cost and one additional success. Ten small tasks give little evidence about differences in general coding ability.

| Round | Model | Format | Passed | Responses | Tool calls | Scored cost (USD) |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 1 | gpt-6.2-sol | search_replace | 9/10 | 48 | 50 | 0.06018300 |
| 1 | gpt-6.2-sol | apply_patch | 9/10 | 48 | 50 | 0.08159110 |
| 2 | gpt-6.3-astra | search_replace | 18/20 | 96 | 100 | 0.44611840 |
| 2 | gpt-6.2-sol | search_replace | 18/20 | 96 | 100 | 0.10608120 |
| 2 | gpt-6.1-terra | search_replace | 19/20 | 96 | 100 | 0.06061880 |

All 400 scored calls matched their definitions and applied without conflicts. Every run passed tasks 1–4 and 6–10, including all 30 steps of task 10. Only Terra's second attempt passed the hidden diagnosis check in task 5. The same checks were used throughout.

## API observations

- **Editing.** The [built-in patch tool](https://developers.openai.com/api/docs/guides/tools-apply-patch) worked with storage disabled, including the next request containing the patch result. The three [offline replays](../../tests/replays) exercise both formats on the same input, with local call identifiers.
- **Reasoning summaries.** Both `auto` and `detailed` were accepted on Sol in separate probes. Neither returned a nonempty summary. [Organization verification may be required](https://developers.openai.com/api/docs/guides/reasoning). Acceptance of the option alone does not establish the organization's status or guarantee a visible summary.
- **Restricted keys.** Allow [model listing](https://developers.openai.com/api/docs/guides/rbac) for credential validation and [response creation](https://developers.openai.com/api/docs/guides/terraform/service-accounts) for generation. The relevant scopes are `api.model.read` and `api.responses.write`. The project role must also allow the operation. Listing, counting and generation succeeded with the test credential. We did not change its permissions to establish a minimal scope for the counting endpoint.
- **Token counting.** The input counting endpoint returned eight tokens for the probe. [Counting is free](https://help.openai.com/en/articles/4936856-understanding-and-counting-tokens). Each subsequent generation is billed separately, including reasoning in the output count.
- **Cancellation.** [Close the connection](https://developers.openai.com/api/docs/guides/background) for a synchronous request. [An interrupted stream may lack a usage receipt](https://help.openai.com/en/articles/10478918-reviewing-api-usage-and-costs). Keep a reservation for a missing receipt until billing can be reconciled. The exact server-side cutoff could not be verified.

## Cost accounting

Before sending a request, the runner atomically reserved a conservative input allowance and the output limit against a $50 cap. It used [standard token prices](https://developers.openai.com/api/docs/pricing) and [cache read and write counts](https://developers.openai.com/api/docs/guides/prompt-caching) to settle each receipt. A 30-minute write replaces ordinary input at 1.25 times the input rate. Reasoning tokens are counted once. The kernel now accounts for these writes and rejects unexpected extended-retention rates.

The 400 usage receipts totaled **$0.77769670**. This includes $0.75459250 for scored runs and $0.02310420 for probes and interrupted attempts. The receipts reported 487,635 input tokens (367,552 cache reads and 18,231 short writes) and 21,769 output tokens (685 reasoning). One interrupted connection during round 1 returned no receipt. Keeping its full $0.05917000 reservation brings the budget used to **$0.83686670**. The final invoice for that connection is unknown.
