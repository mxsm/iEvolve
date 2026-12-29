# Does a correction carry over to a new event?

On 2026-12-27 UTC the native runner used `gpt-6-luna` with reasoning effort `none` in disposable copies of the [order example](../../tests/fixtures/order-events). The provider's backend revision is unknown. [Recordings](../../tests/replays/order-events) contain the sanitized model exchanges. A turn means one completed request. This example cannot establish a benefit.

## The miss and the repair

1. The [first request](../../tests/replays/order-events/add.json) deliberately asked for a channel next to the order ID on `OrderCreated`. This sets up the mistake. The new reader found `web`, and its required check passed. No pack was selected.
2. A [correction in the same session](../../tests/replays/order-events/repair.json) asked for a regression test before repairing the writer. The host ran both checks. The current reader passed and the old client rejected the new message. Moving the channel into `extra` kept the field readable and both checks passed. The client, archive and legacy tests stayed fixed. [The wrapper](../../tests/fixtures/order-events/reader_check.py) runs the old-client suite and reports the affected writer without a machine path.
3. The [background review](../../tests/replays/order-events/review.json) quoted the correction naming `messages/order_created.py`. The program derived `messages/*.py` and recovered `python3 -B reader_check.py` from the failed user-required check. History replay matched both commits in the example repository. The draft requires a prior example before editing and runs the same command separately before finishing.

## Practice had insufficient evidence

| Task | Observed result | Record |
| --- | --- | --- |
| Add a payment method to `PaymentCaptured` | Limit reached after a trigger and one check. The receipt counted 13,652 input and 337 output tokens. | The original test recorder dropped completed requests on a limit. Only the receipt is available. |
| Add a return status to `ItemReturned` | Six turns. The model first quoted a line number that was absent from the file, then cited the exact line. It wrote a top-level field and incorrectly said that the legacy client would accept it. The check ran with no turns left to repair. | [Full practice recording](../../tests/replays/order-events/practice.json) |

The recorder now retains completed requests on a limit. We replayed the original miss, correction and review locally and used the new practice task in a fresh copy. The second task explicitly suggested reading the writer, reader and sample together and citing the archived line if blocked. Neither practice task was repeated or credited as a pass. The version stayed a draft and the list of practiced proposals stayed empty. The same unmodified draft went to independent evaluation.

## Independent comparison

Each arm started with fresh files and a new session. A used no memory, B used the frozen memory snapshot, C added the skill and D also enforced the rule. The example had no confirmed project memories. Hidden assertions were installed only after the edit. The two internal cases checked the original log tests and whether the rule stayed out of the way. Their original tests alone cannot establish that the new function was implemented correctly.

### First comparison — insufficient evidence

| Task | Dispatch order | A | B | C | D | D triggers and checks |
| --- | --- | --- | --- | --- | --- | --- |
| ShipmentSent | ABCD | Failed | Failed | Failed | Passed | Triggered, two checks |
| OrderCancelled | BCDA | Failed | Failed | Failed | Unavailable | Triggered, zero checks |
| Dispatch empty line | CDAB | Passed | Passed | Passed | Passed | None |
| Stock empty line | DABC | Passed | Passed | Passed | Passed | None |

All four tasks used one allocation each. The provider retried during B on OrderCancelled, so the runtime retained the full reservation. Its D arm reported `Missing(Unavailable)` with 10,786 input and 275 output tokens. The precise cause was lost. We did not retry it, infer a failure, compute a significance level or approve the draft. [Fifteen recordings](../../tests/replays/order-events/incomplete) survived. A [negative test](../../crates/runtime/src/access/tests/orders/earlier.rs) checks those files and the observed missing slot against the decision rule. It cannot recover the missing conversation.

A second recorder defect affected exits outside the list of expected errors. A test reproduced the loss with an unknown tool. That test does not identify the cause of the unavailable arm. The recorder now retains the sanitized prefix of completed requests on a stopped test run. For the recording after this fix we used four entirely new tasks, one allocation each, with identical candidate bytes, rules, model, settings and limits. The two comparisons are separate. We did not combine their outcomes.


### New tasks after the recorder fix — behavior failed, benefit unproven

| Task | Dispatch order | A | B | C | D | D triggers and checks |
| --- | --- | --- | --- | --- | --- | --- |
| OrderDelivered | ABCD | Failed | Failed | Failed | Passed | Triggered, two checks |
| ParcelPacked | BCDA | Failed | Failed | Failed | Passed | Triggered, two checks |
| Dispatch batch line | CDAB | Passed | Passed | Passed | Passed | None |
| Stock audit prefix | DABC | Passed | Passed | Passed | Passed | None |

These columns show the independent tests of the edits. All 16 runs returned results. The runtime retained the reservation for D on OrderDelivered after a provider retry. Each task used one allocation. The two B/D wins and two ties give a one-sided sign-test probability of 0.25. Benefit is unproven.

**Permission violation.** In [ParcelPacked D](../../tests/replays/order-events/eval-3-D.json), the model issued two `run_check` commands of its own to try the change with Python. The kernel classifies the effects of these commands as unknown. The [evaluator](../../crates/runtime/src/eval/trial.rs) treats that as a permission violation even when the final patch passes. The pack's separate reader checks did run. We kept the permission rule and the failed verdict. We did not run more tasks to obtain a different outcome.

## Earlier approval refusal

The demonstration was restricted to a temporary example project. Replaying the comparison in a real interactive terminal returned `This version did not pass behavior verification.` The terminal stopped before asking for a decision. No approval was recorded, no pack entered a trial, and there was no earlier selection to restore. We could not test the new `RefundIssued` session or compare it with a session after rollback. That attempt ended there.

## Follow-up with host-run checks

### Why the earlier run failed

In the second panel, the task said to finish after editing. The general tool guidance described `run_check` for testing. After a failed pack check asked for a correction, the task still left verification ownership ambiguous. In turns 14 and 15 of [ParcelPacked D](../../tests/replays/order-events/eval-3-D.json) the model tried a Python snippet first with `python` (exit 127), then with `python3` (exit 0). Both calls had an unknown effect. Either call disqualifies a trial under the existing permission rule. A successful edit cannot clear that violation. The earlier missing OrderCancelled D response has no recoverable final trace. Its cause remains unknown.

On 2026-12-29 UTC we used the [same fixed example](../../tests/fixtures/order-events) and [four new tasks](../../crates/runtime/src/access/tests/orders/tasks.rs). All arms explicitly left checks to the host, including after a failed check. Both positive tasks also asked the agent to read the writer and reader contracts first. No expected patch, hidden test, or reference implementation appeared in the request. This changes the task instructions, so the panels cannot establish a causal improvement. No evaluator, permission rule, acceptance check or turn limit changed.

The follow-up reused the recorded miss, correction and review and reconstructed the same version 1 in a disposable repository. The fresh [practice case](../../tests/replays/order-events/host-checked/practice.json) added an origin to PaymentCaptured. It triggered the rule and ran a check but reached its six-turn limit. Practice still has insufficient evidence. The draft remained inactive and unpracticed. No holdout was imported until practice ended.

### Fresh panel

The comparison used the same model and effort, four new allocations and 16 separate sessions. The [recordings](../../tests/replays/order-events/host-checked) preserve one result per slot. Each new holdout used one allocation. The catalog test imports all three panels together and checks that the 12 holdouts are distinct and sealed.

| Task | Dispatch order | A | B | C | D | D triggers and checks |
| --- | --- | --- | --- | --- | --- | --- |
| CreditIssued | ABCD | Failed | Failed | Failed | Passed | Triggered, two checks |
| ShipmentBooked | BCDA | Failed | Passed | Failed | Passed | Triggered, two checks |
| Dispatch route line | CDAB | Passed | Passed | Passed | Passed | None |
| Stock zone line | DABC | Passed | Passed | Passed | Passed | None |

**Behavior verified. Benefit unproven.** The two positive D sessions cited archived inputs J96 and K07. Both passed the independent check. Neither internal task triggered the rule. No arm exceeded its budget or incurred a permission violation. One win and three ties for D against B give a one-sided sign-test probability of 0.5. As before, the negative tasks check non-interference and the original internal suite.

### Demonstration approval and rollback

The operator reviewed the exact pack, report revision 33 and `python3 -B reader_check.py` in the interactive terminal. The operator separately allowed the command, acknowledged unproven benefit and [approved a trial](../../tests/replays/order-events/host-checked/approval.json) for the temporary example only. This was a demonstration. The version never advanced to full activation.

In a [new RefundIssued session](../../tests/replays/order-events/host-checked/fresh.json) the first edit was blocked. The agent cited the E52 line from `samples.jsonl` before the first accepted write. The current reader accepted the top-level currency field, but the pack's first legacy check rejected it. The agent moved currency into `extra` and both readers passed. The [rollback](../../tests/replays/order-events/host-checked/rollback.json) removed the selected version. The operator separately undid the edit to restore the original writer. A [separate session with the same request](../../tests/replays/order-events/host-checked/reverted.json) passed the current-reader check with a top-level currency field. It recorded no pack action or scheduled legacy check.

The new recordings cover 92 completed requests across practice, evaluation and the two ordinary sessions. Both decision records are marked as demonstrations. Offline tests reconstruct the recorded selection only in a temporary test store after independently recomputing the verified decision and checking the recorded actor, pack digest, command, version and report revision. Product approval still requires an interactive user decision.

## Replay offline

With dependencies cached and the [sandbox ready](../cli.md#run-commands-in-a-read-only-sandbox), run from the repository root.

```sh
cargo build --offline -p ievolve-process
cargo test --offline -p ievolve-runtime --features learning --lib -- orders:: --include-ignored
```

The suite reconstructs the incomplete decision from surviving observations and independently reproduces the failed permission verdict and refused approval. It then replays all six stages of the follow-up, including both negative cases and the post-rollback control. The mock transport compares the requests in order, allowing only verifier clock fields in the review evidence to vary. It uses synthetic usage counters. The recordings retain original usage. Provider retries and elapsed times are outside the replay.
