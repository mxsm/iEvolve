# Local model trial

On 2026-12-26, [Ollama](https://docs.ollama.com/api/openai-compatibility) 0.40.26 ran [Qwen3 1.7B](https://ollama.com/library/qwen3:1.7b) on CPU with an 8,192-token context and cloud features disabled. Requests used streaming Responses with effort `none` and `store: false`.

## Disconnected run

The Linux runtime and Ollama shared a fresh Bubblewrap network namespace under WSL2. The sole interface was loopback. Both HTTP proxy variables pointed at an unused loopback port. There was no OpenAI permission or provider key. The local server loaded its weights from disk.

The runtime asked “What function is exported in cart.js? Check the file first.” The model called `read` on the [example](../../tests/fixtures/js-cart/cart.js) and answered `totalCents`. The test required a file read, the name in the answer, zero estimated cost, zero cloud credential reads and zero requests to the cloud test endpoint. With the server running, run the opt-in check below.

```sh
cargo test -p ievolve-runtime --features live offline_cart_question -- --ignored
```

The [Windows replay](../../tests/replays/local.json) uses the same question and fixture. In a separate trial the model returned a tool call as plain text. The runtime displayed it without executing anything. Small-model answers and tool use can vary.

In the Windows terminal the user switched from Qwen to Terra at low effort for one authorized follow-up, then back to Qwen. Terra got a readable summary and correctly named the function. The outgoing request contained no previous tool-call objects or assistant items.

## Ten tasks

The [earlier model trial](models.md) supplied the ten tasks, developer instructions, strict `search_replace` definition and 3,072-token output limit. Each task had one attempt. The evaluator used separate network-disabled Rust 1.95 containers for hidden checks. All ten original inputs failed and every reference solution passed. All 30 reference states of the last task were checked separately.

| Task | Result |
| --- | --- |
| 1 | Passed |
| 2, 4, 8, 9 | Edits applied but failed hidden checks |
| 3, 5, 6, 7 | Exact replacement conflict |
| 10 | First state incorrect, 0 of 30 steps completed |

The model passed **1 of 10**. All 30 calls matched the tool schema and 26 edits applied. The 15 responses reported 5,398 input and 1,961 output tokens. The trial took 110.08 seconds including isolated checks and made no cloud requests. A valid call alone gave little evidence that the edit solved the task.
