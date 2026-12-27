# Running DSH and Codex over ACP

**Initial experiment on 2026-12-26 UTC.** The first experiment kept external agents outside the kernel. DSH completed a local edit and cancelled a second turn. Codex could start and cancel an active turn, but its filesystem helper could not edit inside the existing sandbox. Neither agent was tested against an authenticated cloud service.

| Agent and recording | Edit in the first session | Cancel in a new session |
| --- | --- | --- |
| [DSH 0.3.0-rc.4](../../tests/fixtures/acp/dsh.json), Node 24.24.0 | Read and edited `client.ini`. All bytes matched the expected result. | The prompt returned `cancelled` in 6 ms. The pending HTTP stream closed. The agent exited normally after stdin closed. |
| [Zed codex-acp 0.16.0](../../tests/fixtures/acp/codex.json), bundled Codex 0.137.0 | The model proposed the requested change. Patch verification failed with `ENOSPC` creating a nested namespace. The file remained unchanged. | The active-stream prompt returned `cancelled` in 6 ms. The next text event released the stream. An earlier idle-stream run still had a connection after four seconds. The harness terminated the adapter after closing stdin and waiting four seconds. |

## What ran

Each fresh WSL2 Bubblewrap namespace used a cleared environment, private PID and network namespaces, no capabilities, no nested user namespaces, read-only programs and separate temporary profiles. Only loopback was present. The project and scratch space each had a 64 MiB limit. Neither agent received a host home directory, account, external credential or writable checkout. The ACP client offered no filesystem or terminal capabilities.

The first [example task](../../tests/fixtures/model-tasks/tasks.json) changes `retries = 2` to `retries = 5` in a four-line configuration file. The controller checked the entire file and workspace entries before and after each turn. It never applied the model's edits. Both agents used local Ollama 0.40.26 with `qwen3:1.7b` and cloud access disabled. Cloud spend was zero.

- DSH used its OpenAI-compatible chat provider with a dummy local token. Only `read` and `edit` were offered. DSH ran both calls.
- The [Codex adapter](https://github.com/zed-industries/codex-acp/releases/tag/v0.16.0) used a private `CODEX_HOME`, workspace-write confinement, untrusted-command approval, no shell, no web search and a local model entry with `apply_patch`. Direct Ollama output used an incompatible tool payload. A local bridge then requested a structured patch from the same model, normalized unified-diff hunk coordinates to the custom tool's separator and forwarded the checked proposal in the Responses stream. It never supplied replacement bytes to the model.
- The [inner Codex sandbox](https://github.com/openai/codex/blob/rust-v0.137.0/codex-rs/linux-sandbox/src/bwrap.rs#L317-L326) requests a fresh user namespace. The [outer sandbox](https://manpages.debian.org/testing/bubblewrap/bwrap.1.en.html#--disable-userns) prevents this. Keep both protections and postpone Codex support. An ACP `end_turn` alone is insufficient evidence of a fix.

For [cancellation](https://agentclientprotocol.com/protocol/v1/prompt-turn#cancellation), the controller waited for the second session's HTTP request to reach the bridge. The bridge held that stream open and supplied heartbeats or text events to exercise cancellation without waiting for another generation. The client sent `session/cancel`, timed the original prompt's reply and checked the connection separately. Neither recorded run retried or changed the file during the following one-second observation. Turn cancellation and process cleanup are separate checks. The [Codex stream reader](https://github.com/openai/codex/blob/rust-v0.137.0/codex-rs/codex-api/src/sse/responses.rs#L399-L484) can continue waiting between events.

## Network boundary and domains

The allowed external domain set was **empty** for both trials. The in-namespace proxy accepted only its exact loopback authority and one model route per client. The DSH capture has three POST requests to `127.0.0.1:8080/v1/chat/completions`. The Codex capture has three to `127.0.0.1:8080/v1/responses`. Neither log had a rejected request or any external destination. The bridge could reach only the local Ollama service on loopback.

The [existing download proxy](network.md) handles restricted GET requests. It cannot carry authenticated model POST requests or general HTTPS tunnels. No sign-in was attempted. The following are candidates from provider source for a future approved trial. They are **not a verified cloud allowlist**.

| Mode | Documented host |
| --- | --- |
| DSH public API | [api.deepseek.com](https://github.com/deepseek-ai/deepseek-harness/blob/dsh-v0.3.0-rc.4/packages/llm/llm-deepseek/src/config.ts#L125) |
| Codex API key | [api.openai.com](https://github.com/openai/codex/blob/rust-v0.137.0/codex-rs/model-provider-info/src/lib.rs#L244) |
| Codex ChatGPT account | [auth.openai.com](https://github.com/openai/codex/blob/rust-v0.137.0/codex-rs/login/src/server.rs#L54) for sign-in and [chatgpt.com](https://github.com/openai/codex/blob/rust-v0.137.0/codex-rs/model-provider-info/src/lib.rs#L37) for the backend |

## DSH uploads and recordings

DSH has two independent upload paths. Both can be turned off. Before the first invocation, the trial supplied an isolated `DSH_HOME`, a profile patch and `DSH_TELEMETRY_DISABLED=1`. The controller checked the effective ACP profile with `--dump-config` before launching a session.

- [Session log](https://github.com/deepseek-ai/deepseek-harness/blob/dsh-v0.3.0-rc.4/packages/session/session-log-deepseek/README.md) — disable the `session-log-deepseek` row and set its `enabled` field to false. Leave custom upload hosts unset. The field alone does not control subagent headers.
- [Feedback](https://github.com/deepseek-ai/deepseek-harness/blob/dsh-v0.3.0-rc.4/packages/bundle/base/README.md) — disable `session-telemetry-otel`, set its mode to `DISABLED` and disable `command-feedback`. The [environment switch](https://github.com/deepseek-ai/deepseek-harness/blob/dsh-v0.3.0-rc.4/packages/boot/app-boot/src/profile-context.ts#L52-L55) also disables the telemetry row.

The bridge rejected any body containing a session-log or feedback field. Neither occurred. The local endpoint normally falls outside the official upload policy, so the configuration check matters. Behavior with an eligible production account remains unverified.

Each JSON file contains the measured outcome, the three proxy entries and the ordered ACP v1 JSON-RPC messages in both directions. Session, message and tool identifiers are stable placeholders. Thought text is redacted. Paths refer to the synthetic workspace. An offline check paired requests and replies, matched both session identifiers, reconstructed the DSH edit from the completed call and confirmed that the Codex trace contains no successful edit. The temporary trial programs were removed.

## Local DSH adapter follow-up

The [runtime recording](../../tests/fixtures/acp/dsh-local.json) captures one new CLI run on the same delivery settings example. The controller started the pinned agent in a fresh private home and checked the entire effective ACP configuration before starting the turn. The proxy saw one local model inventory check and two chat requests. The responses reported 4,171 tokens in total. No account or external host was used.

DSH read the file and edited the retry count. A separate sandbox compared all bytes with the expected configuration in 173 ms. The project still had the original bytes while the acceptance prompt was visible. It matched the verified proposal after acceptance. The CLI then deleted that run's receipt. A separate live test forcibly stopped DSH immediately after its completed edit event, collected the same change from the private copy and left the original intact.

The offline replay feeds the recorded ACP exchange through the worker bridge, performs the recorded edit in a copy and runs the same check again. This verifies the controller and the acceptance check without a model. Production domains and account behavior remain unverified.

## Signed follow-up for #40

The follow-up used the same four-line example and the existing outer sandbox. Both workers edited the copy and stopped on cancellation. The host supplies authentication after checking the project grant for each request. The private listener drops incoming headers, rejects alternative paths and never accepts a tunnel. These are the observed domains for the two tested modes.

| Mode | Exact host | Successful requests |
| --- | --- | --- |
| [DSH dedicated account](../../tests/fixtures/acp/dsh-account.json) | `api.deepseek.com` | One model listing and three chat completions. DSH read the file, edited it and passed the independent check. |
| [Codex API key](../../tests/fixtures/acp/codex-app-server.json) | `api.openai.com` | Two Responses requests. The host observed 3,986 input and 93 output tokens. |

The [ACP adapter's mode selector](https://github.com/zed-industries/codex-acp/blob/v0.16.0/src/thread.rs#L129-L136) offers no external sandbox preset. We retained its failed capture and tested the [app-server protocol](https://developers.openai.com/codex/app-server/) over stdio instead. The controller pinned the Linux x86-64 program from `@openai/codex@0.137.0-linux-x64`, created a disposable profile, disabled shell tools, apps, web search, feedback, analytics and subagents, and started an ephemeral thread. The turn used `externalSandbox` with `networkAccess` set to `restricted`. The outer sandbox still denies nested namespaces and exposes only private loopback. The API key stayed on the host.

Codex received the original text, requested approval for one patch and performed the edit itself. The controller checked the full resulting file and the absence of any other changes. The original stayed unchanged. In a fresh namespace, the controller held the second turn's request at the private listener, sent `turn/interrupt` and stopped the whole namespace. It collected no changes and got status 137 after about 12 ms. A repeat held the connection for four seconds before cancellation. The worker PID and its network namespace had no remaining processes on inspection. No second upstream request was needed for cancellation.

The recording replaces IDs, timestamps and the private profile location. The replay uses the captured patch as a tool call and checks the real program's approval request, edit and cancellation without a key. The domain results cover these exact providers. ChatGPT sign-in, other adapters and upgrades remain unverified.
