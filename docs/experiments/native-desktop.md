# Native desktop verification

[Tracking issue #475](https://github.com/mxsm/iEvolve/issues/475) · [Verification #492](https://github.com/mxsm/iEvolve/issues/492) · 2026-12-30

This report covers the native desktop path introduced in [#494](https://github.com/mxsm/iEvolve/pull/494) through [#543](https://github.com/mxsm/iEvolve/pull/543). Checks started on `535dccd`. The full workspace runs used `2382bbc` with the test and lockfile changes. After [#546](https://github.com/mxsm/iEvolve/pull/546) changed sandbox backends, the platform checks, UI tests and Windows release build ran again on `807c7c8` with the verification patch. The packaged run used the Windows x64 executable with SHA-256 `ebb767df20ab3a0115120fed188d54e8300f22899b517a9b89c0bc6bbd68e0aa`. All results below are local. Hosted CI results are outside this report.

## Connection and recovery

The same matrix ran once for OpenAI and once for DeepSeek, against a loopback server. A fresh desktop object reread the project state after each transition. The key slot belongs to the current OS account and provider. A project grant applies to one provider in one project.

| Project grant | Saved key | OpenAI | DeepSeek | Expected next action |
| --- | --- | --- | --- | --- |
| No | No | Pass | Pass | Review the project grant, then choose a key file |
| Yes | No | Pass | Pass | Choose a key file |
| No | Yes | Pass | Pass | Review the grant without importing again |
| Yes | Yes | Pass | Pass | Ready for a read-only task |

- **A.** Declining a grant preserved both missing steps. Cancelling the picker and a 401 response preserved the grant with the import step pending. Neither failure stored a credential or an import time. A valid import and a separate test used metadata-only requests. Failed, cancelled, timed-out and stale replacements kept the previous key. See [desktop connections](../../crates/runtime/src/access/tests/desktop/native.rs) and [validation](../../crates/runtime/src/access/connection/tests.rs).
- **B.** The [OpenAI desktop replay](../../crates/runtime/src/access/tests/desktop.rs) and [DeepSeek replay](../../crates/model/tests/deepseek.rs) check tool round trips offline. A truncated tool call is withheld. [Pricing tests](../../crates/model/src/openai/pricing.rs) cover unknown prices, overflow, peak reservations and cache handling. [Runtime tests](../../crates/runtime/src/access/tests.rs) prevent overspend on first dispatch or retry. See the separate live results below.
- **C.** Project A began with both providers. B had only OpenAI permission. Revoking DeepSeek in A preserved both key slots and both OpenAI grants. No implicit transfer to OpenAI occurred. A separate test held a DeepSeek grant in B across revocation in A. See [routing](../../crates/runtime/src/access/tests/routing.rs) and [project isolation](../../crates/runtime/src/access/tests/egress.rs).
- **D.** Legacy grants never enabled DeepSeek. After the default changed to OpenAI, a reopened DeepSeek V4 Pro conversation kept its model and effort. With access revoked, retry and follow-up made no requests. Restoring access allowed an explicit retry and follow-up on the original route. Unidentified sessions stay view-only. Switching A → B → A restored the original unsent draft during the same app run. See [desktop recovery](../../crates/runtime/src/access/tests/desktop/settings.rs) and [composer tests](../../ievolve-app/ui/src/pages/home/Drafts.test.tsx).
- **E.** The real sandbox blocked a Desktop write, SSH read and direct network connection, and allowed an edit in a disposable project. Declining setup preserved read-only mode. A failed recheck blocked writes. A synthetic DeepSeek conversation accepted a plan and then declined its command. The runtime recorded an unsuccessful tool result, returned an explicit refusal to the original provider and created no marker file. Revoke and re-grant, key replacement, and removal invalidated prior decisions. Two concurrent replies yielded exactly one accepted decision. See [prompts](../../crates/runtime/src/desktop/prompts.rs) and [desktop flows](../../crates/runtime/src/access/tests/desktop/prompts.rs).
- **F.** Type checking and all 279 component tests passed after the platform change. The two previous runs covered 276 and 278 tests. The desktop suite produced 264 screenshots and ran 456 axe scans in English and Simplified Chinese, with light and dark themes at three sizes. This was a first capture without an accepted visual baseline. Reviewed the native menu at 480 × 600, verified that Tab brings the full sandbox action into view and checked dragging, high contrast and both reduced-motion preferences. The [2.8-second loop](../assets/native/effort.webp) and [plan confirmation](../assets/native/plan.png) show the runtime UI with synthetic host data.
- **G.** Tested the [Windows release executable](../../ievolve-app/ui/tests/packaged.mjs) with separate app and WebView2 data, including Chinese dark and English light settings, cold start, relaunch, all six settings pages and the [composer permission menu](../assets/native/permissions.png). Both provider prompts were declined in the main window. The tray received a stale result on duplicate approval. The app rejected out-of-scope commands in the splash, main, tray, approval and preview windows. No external page requests were observed in 593 Chinese and 567 English page requests. The corresponding WebView2 logs contained 634 and 610 URLs. The check covers page requests. WebView2 can also produce separate background traffic. This test exercises the executable, without the installer, in an existing Windows environment. The packaged test never writes to the real credential vault.

## Live and offline evidence

| Provider | Live checks | Offline checks |
| --- | --- | --- |
| DeepSeek | Model listing and synthetic tool round trips with Flash and V4 Pro in [#498](https://github.com/mxsm/iEvolve/pull/498). Flash also completed the end-to-end runtime check below. | Both native model encoders, streaming, tool replay, disconnection, cancellation, original-route retries and project isolation |
| OpenAI | **Unverified in this run.** No live OpenAI request was authorized for this check. The stored credentials were left untouched. | Existing recordings, simulated provider errors, read-only tools, question, plan, edit, verification and recovery |

The [two-turn runtime check](../../crates/runtime/src/access/tests/desktop/native/exchange.rs) used a disposable two-field JavaScript fixture and an in-memory vault. It exercised the normal project review and key-validation path, a read tool, a fresh desktop owner and a second question about the first answer. All four audited requests went to the selected provider, including the model check. A further message after revocation produced no additional request. The fixture stayed unchanged. No personal checkout or system credential was needed.

The offline conversation was added after the workspace runs. It passed for both providers on `807c7c8` under Windows and Linux. The original Flash live check used the same fixture and actions before the offline version was added. The live check was not repeated during later builds.

To run this same conversation against loopback servers for both providers, use `cargo test --locked -p ievolve-runtime --lib both_providers_import_read_reopen_and_stop_at_revocation`. It checks the metadata-only request, provider-specific paths, returned tool data and actual follow-up input, and verifies that the fake key and its filename stay out of model input.

To repeat a paid check, set the matching environment variable to a private credential **file path** outside the repository. Use `IEVOLVE_TEST_DEEPSEEK_KEY_FILE` for DeepSeek or `IEVOLVE_TEST_OPENAI_KEY_FILE` for OpenAI. Select only the intended test. These commands are excluded from ordinary test runs.

```sh
cargo test --locked -p ievolve-runtime --features live --lib live_deepseek_desktop -- --ignored
cargo test --locked -p ievolve-runtime --features live --lib live_openai_desktop -- --ignored
```

## Reproduction

Run from the repository root with the [pinned toolchain](../../rust-toolchain.toml). Optionally set `IEVOLVE_TEST_NATIVE_SCREENSHOTS` to a new private directory to collect the 23 screenshots with local paths masked during the packaged run. Keep screenshots out of user profiles and review them before sharing.

| Local check | Result |
| --- | --- |
| `cargo fmt --all --check`, `cargo xtask check-deps`, `cargo deny check` | Passed |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` and the same check with `--features learning` | Passed |
| `cargo clippy --locked -p ievolve-runtime --features live --tests -- -D warnings`, `cargo run --locked -p ievolve-cli -- --version` | Passed |
| `cargo test --workspace --no-default-features --locked` | 987 passed, 142 ignored on `2382bbc` |
| `cargo test --workspace --features learning --locked` | 1,378 passed, 176 ignored on `2382bbc` |
| `npm ci --prefix ievolve-app/ui`, UI type checking, component and desktop suites | Passed. See [timing observations](#timing-observations) for advisory targets. |
| `node --test packaging/cli.test.mjs ievolve-app/packaging/tools.test.mjs` | 8 passed |
| `npm --prefix ievolve-app/ui exec -- tauri build --no-bundle -- --locked` and `npm --prefix ievolve-app/ui run test:packaged` | Passed in both languages |
| Linux `cargo check --locked -p ievolve-store` | Passed in WSL2 with the updated Linux credential dependencies |
| Earlier sandbox checks on `2382bbc` | 393 runtime and 63 sandbox tests passed. All 10 Windows checks passed separately. |
| Linux sandbox and runtime on `807c7c8` | 398 runtime and 54 sandbox tests passed in a Linux checkout under WSL2, including both provider exchanges. |
| Native Windows container checks on `807c7c8` | 14 passed including Git, Node, Rust, IPv4, IPv6 and DNS. 19 runtime checks passed, including the two-provider conversation, revocation, approvals, onboarding and original and proposed tests. |

Windows uses the [native process container](sandbox.md#reproduce-the-checks). Run these commands in PowerShell with Git, Node and the pinned Rust toolchain installed. Two optional positive controls contact public example domains over IPv4 and IPv6 and test DNS resolution. Add `--skip outbound_public` to the Windows sandbox command for a local-only check.

```powershell
$env:IEVOLVE_TEST_RUST_TOOLCHAIN = rustc --print sysroot
$env:IEVOLVE_TEST_GIT = Split-Path (Split-Path (Get-Command git.exe).Source)
$env:IEVOLVE_TEST_NODE = Split-Path (Get-Command node.exe).Source
cargo build --locked -p ievolve-process
cargo test --locked -p ievolve-sandbox --lib windows:: -- --include-ignored --test-threads=3
cargo test --locked -p ievolve-runtime --lib verification::dual:: -- --ignored --test-threads=2
cargo test --locked -p ievolve-runtime --lib -- access::tests::desktop::native:: access::tests::desktop::prompts::confirming_a_native_plan access::tests::desktop::settings::reopening_after_a_default_change desktop::bindings::desktop_bindings desktop::prompts::tests:: desktop::onboarding::tests:: access::tests::desktop::onboarding:: --include-ignored --test-threads=2
```

On Linux, including a separate Linux checkout inside WSL2, use Bubblewrap, GCC and Python 3. Run the following in the Linux shell. The exclusions cover a local model, the public package registry and Docker. The platform-specific test counts overlap the workspace and earlier runs.

```sh
export IEVOLVE_TEST_RUST_TOOLCHAIN="$(rustc --print sysroot)"
cargo build --locked -p ievolve-process
cargo test --locked -p ievolve-sandbox -p ievolve-runtime --lib -- --include-ignored --test-threads=4 --skip offline_cart_question --skip selected_registry --skip docker
```

## Timing observations

The [desktop suite](../../ievolve-app/ui/tests/performance.mjs) reports timing targets separately from pass or fail assertions. Each cell below is the slowest of four switches, two per language, in milliseconds. The switch target is 100 ms. The final column also counts cold start and scrolling samples.

| Run | First run | Native settings | Composer | Over any target |
| --- | ---: | ---: | ---: | ---: |
| Initial, during Rust builds | 45.9 | 46.7 | 41.5 | 7/74 |
| Integrated, separate desktop run | 40.1 | 41.7 | 33.8 | 2/74 |
| Native sandbox build | 27.6 | 27.6 | 22.8 | 2/74 |

The initial run exceeded targets on session history, monitoring, memory and one large diff frame. The slowest switch took 288.1 ms. The second run exceeded the target only on the first session history switch, at 198.0 ms in Chinese and 118.2 ms in English. The first session history switch remained over target on the third run, at 143.8 ms in Chinese and 113.8 ms in English. These are measurements on this machine. No thresholds were changed.

## Findings and recovery

- The first DeepSeek protocol check exposed extra encrypted fields and a role difference on V4 Pro. The adapter now keeps only the fields needed for a tool replay. Both real models passed the repeated exchange.
- A first assertion treated the start of a tool request as command execution. The [kernel](../../crates/kernel/src/tools.rs) emits the event before the [terminal check](../../crates/runtime/src/terminal.rs). The test now verifies the refusal returned for that call ID, the failed result and the absence of a file.
- The original lockfile pinned `zbus` 6.9.0. The audit reported [RUSTSEC-2026-0740](https://github.com/RustSec/advisory-db/blob/main/crates/zbus/RUSTSEC-2026-0740.md). Updated the affected dependency group to `zbus` 6.10.0, reran the audit and built the Linux store. No advisory was suppressed.
- The first offline two-turn check on both platforms expected a production domain. The audit correctly recorded the loopback destination. The test now checks the exact host separately for the local and paid paths. Both APIs have a four-request assertion on loopback.
- One named-stream test timed out while other jobs were running. The full 14-test Windows run passed again with the same timeout and concurrency.
- A screenshot initially covered the approval controls when it also masked hidden text. The capture now hides only host paths and stops when it detects another visible Windows path.
