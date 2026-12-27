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

## Approval and rollback

The demonstration was restricted to a temporary example project. Replaying the comparison in a real interactive terminal returned `This version did not pass behavior verification.` The terminal stopped before asking for a decision. No approval was recorded, no pack entered a trial, and there was no earlier selection to restore. We could not test the new `RefundIssued` session or compare it with a session after rollback. These are release gaps.

## Replay offline

With dependencies cached and the [sandbox ready](../cli.md#run-commands-in-a-read-only-sandbox), run from the repository root.

```sh
cargo build --offline -p ievolve-process
cargo test --offline -p ievolve-runtime --features learning --lib -- orders:: --include-ignored
```

The suite reconstructs the first incomplete decision from the observations that survived. It runs the miss, correction, review, second practice attempt and 16 new comparisons against recorded model responses, including independent sandbox checks. It compares the requests in order, allowing only the verifier clock fields in the review evidence to vary. The mock transport uses synthetic usage counters. The recordings retain the original usage. Provider retries and elapsed times are outside the replay. A passing replay requires reproducing the failed behavioral verdict, both negative cases staying quiet and the absence of any approval.
