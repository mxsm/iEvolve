# Runtime interface

The terminal and other native clients use [`ievolve-runtime`](../crates/runtime/src/lib.rs) to control a project. The desktop app embeds the same runtime. This document maps the [desktop contract](../ievolve-app/ui/src/backend/contract.ts) to runtime capabilities and identifies gaps.

## Using the Rust interface

Create a `CloudAccess::system()` client and keep the canonical project path with its session ID. Front ends never open storage or start commands.

A saved session ID can become unavailable after [history expiry](cli.md#recovery-history). Refresh the project list when a previously listed session disappears. A read-only listing does not refresh or extend the retention window.

- Await `act(project, Action::Run { goal, options }, callback)`. Supply `options.id` to resume. The callback gets each committed `Update { sequence, event }`. The session event identifies the new session. A separate `User::answer` handles questions and confirmations after display. Observing a prompt cannot grant approval.
- Use `claim(project, id)` to keep a controller across idle periods. Pass a fresh `Control` to `act_controlled` for each run. The controller can steer, cancel and inspect the active jobs. Use `fork(project, id, message, destination)` to start a separate session at an earlier checkpoint.
- Use `events(project, id, 0)` for a snapshot. Sequence numbers start at one and continue across resumes and undo. Keep the last sequence applied. `events(project, id, after)` returns only later updates, or `invalid_cursor` for a future sequence. Older journals have no UI events until their next run.
- To subscribe, call `follow(project, id, after)` and await `next()` on the returned handle. Drop it to unsubscribe. A follower reads the authenticated journal without taking the controller lock. Idle polls wait 250 ms. A reconnect can use a different process and needs no model access.
- Await `act(project, Action::Undo { id, message }, callback)` to restore files and conversation. The result acknowledges the operation. The audit stream keeps the original events. Use `watch(project, id)` to inspect model requests separately.

The controller combines consecutive text or thinking deltas for about 30 ms, up to 32 KiB per update. Other events flush pending text first. A failure returns `Refusal { code, details }`. For example, `project_consent_required` carries `action` and `provider`. Undo includes the message number and a cursor error includes the requested offset. Localize by code and treat all text as untrusted.

## Live progress

The active controller can implement `User::phase`. Start each run in `Phase::Working`. The runtime reports `WaitingForModel` when a provider stream opens and `Repairing` when a stream opens for a retry after failed verification. Each independent check reports `Verifying` when its attempt starts. An `Acceptance` event only lists configured checks. The runtime returns to `Working` between these operations. Show text, tool activity and live prompts as they arrive and clear progress when the run ends, including cancellation or errors.

This optional callback carries no project content and needs no response. It never advances the event cursor. Followers and replay have no live phases.

## File approval previews

For a live file replacement the controller can implement `User::answer_with_preview`. The callback receives the original `ApprovalRequested` event and a `ReplacementPreview` built from the same path and bytes. A missing `before` means a new file. An empty `before` means the file exists and is empty. Preserve whitespace and line endings and escape terminal controls. Keep the exact request and effects available throughout review.

The runtime checks the raw text for sensitive data and commits the original event before calling the controller. A sensitive request cannot proceed. With no preview or no custom callback the controller uses `User::answer`. Both routes require the same fresh answer and revalidate the destination before writing. The preview expires with that decision. No extra file content enters events, evidence, saved sessions, model requests or a follower's stream.

## Net line counts

The active controller can return true from `User::wants_line_stats` to receive `User::line_stats(message, stats)` after the corresponding `Summary`. Match each `LineStats` by its exact path and the current run's checkpoint number. Drop the counts when that run is rewound or replaced. Keep the verdict from the summary.

The runtime compares the message's private checkpoint with the owned snapshot observed throughout independent verification. A repair that replaces the same line twice counts once. A file restored to its original bytes can have zero changes. A missing count means the client should show just the path. Counts are unavailable on replay, on divergence, for unresolved changes from an earlier run, or for a batch over 64 paths. Each file version must be UTF-8 text without NUL bytes, at most 256 KiB and 4,096 lines. The comparison reports only counts and paths and never adds fields to stored events.

## User hooks

For ordinary agent runs, the runtime reads the user's opt-in local [hook settings](cli.md#run-personal-hooks) once per run. Forward `AgentEvent::Notice` for decisions, failures and ignored repository settings. Existing command and diff approval prompts apply. The hook name and moment identify its decision in the session journal. A tool veto returns a failed tool result with the reason. A run boundary veto returns `hook_blocked`.

Supplementary checks can stop completion. They do not change the required checks, emit acceptance receipts or authorize writes. A failed supplementary command returns `hook_check_failed`. When recovery is guarded, interrupted reads are settled as failed and unreported results are withheld from the model.

## Read-only code review

For an explicit [review command](cli.md#review-git-changes), call `ReviewTarget::parse(line)` and dispatch `Action::Review { target, limits, record }` through `act` or `act_controlled`. Targets are `Working`, `Branch { branch, base }` and `Commit(id)`. Keep invalid commands out of the ordinary task loop. Use a fresh `Control` for cancellation. The terminal starts a separate worker and disables steering and queuing during review. Leave `record` as `None` unless capturing an example in a new file outside the project.

Each review has a fresh encrypted session. Its ID arrives in a `Notice` so the client can inspect requests with `watch`. Keep the active conversation and its event cursor unchanged. The runtime reads Git data on the host, applies the project's access rules and supplies current instructions, matching confirmed memory and permitted patches. The reviewer has no tools or previous conversation.

Display notices about omitted files alongside the `Text` result. Files over 1 MiB and patches beyond the 96 KiB total or the encoded request limit can leave gaps. The runtime validates each finding's severity, relative path and hunk line before displaying the report. Render it as untrusted text. Surface a malformed reply as a failure. Review findings cannot grant permission, change acceptance criteria or establish a verification verdict.

## Session evidence

Use `collecting(project)` and `set_collection(project, enabled)` for the project setting. Show `EVIDENCE_NOTICE` and require an explicit opt-in before enabling it. The runtime asks projects with an earlier permission once about later edits. A trusted interactive controller implements `User::interactive` to request these one-time prompts and `User::pasted` to identify pasted goals. Pass the original answer, including a reason after `no`, to the runtime. Only an exact `yes` grants approval. Call `record_steering` before delivering a steering message.

`evidence(project, None)` returns the redacted export in collection order. Pass `Some(query)` for ranked matches. Each entry includes its session, sequence, collection time in Unix seconds, source, kind, importance and original redacted text. Render all fields as untrusted data.

## MCP controls

Show `AgentEvent::Notice(text)` as plain text. It needs no answer. A new session uses it to report MCP servers that cannot be used. It can contain names from the project's `.mcp.json`.

Use `mcp_status` for local inspection. Show the full `mcp_plan` notice, project and selected variable names. Confirm that exact plan with `mcp_approve`. Use `mcp_tools` only after approval because it starts discovery. Keep server annotations separate from the user's `mcp_rule` settings. Revoke through `mcp_revoke`. Treat tool results and metadata as outside content.


The runtime can adapt an already authorized local process to the MCP SDK. The transport opens no project configuration, grants no permissions and starts no server on its own. A caller must supply a filtered working copy, an exact argument vector, a selected environment and a deadline. Treat all returned descriptions and results as outside content. Never pass the transport or a raw process handle to a webview.

## Background queue

With `learning`, use `CloudAccess::background(project)` to inspect the queue or change the user's settings. Confirm enabling work, cloud access and clearing jobs with the user first. Keep the queue outside model tools. Job keys contain a run ID and kind. Never put evidence or instructions in an ID.

Before `Control::AllowCloud`, explain that OpenAI can receive evidence, examples, practice goals, working files, tool output, memory approved for cloud use and pack instructions when the local model is unavailable. Include the shared daily limit of USD 0.50. Earlier background grants leave `settings.practice_cloud` false even when `settings.cloud` is true. Obtain fresh consent before sending practice files. The separate project OpenAI grant must cover memory.

An interactive controller can own one `CloudAccess::idle_worker(project)` handle. Call `update(project, idle)` on project and activity changes. Dropping the handle cancels its pending request and joins the worker. A viewer must never start one. For a manual round, call `CloudAccess::consolidate(project, true, None)`. The optional recording path is for a new file outside a sample project. Leave it unset for ordinary sessions.

Each round selects evidence under the project lock, then releases the lock during inference. `Queue::process` checks the expected job and reserves the maximum cloud charge before dispatch. The worker settles usage, rechecks the sources and topic, then commits pending proposals and the checkpoint together. It cannot change active memory or approve suggestions.

Forward only typed controller decisions to `CloudAccess::memory_command`. A fresh session emits a count in a notice. Pending text stays out of the model request. Render the returned lines, including any conflict choices. Use the proposal ID to confirm, edit or ignore and the batch ID to undo. A changed or missing batch fails as a unit. A link is for user navigation only.

Drive `Queue::drive` only for the lifetime of the host. Its first callback waits for an idle opportunity and supplies local availability and a worst-case cloud charge. Return `None` to stop. The second callback performs one bounded step with the selected provider and reports actual usage and completion. It must respect the reservation, enforce current project consent at dispatch and make durable outputs idempotent by job and cursor. A dropped future leaves the checkpoint unchanged. A subsequent worker may repeat the interrupted step. Advancing a cleared job cannot revive it.

With `learning`, use `CloudAccess::retrospect(project, None)` to request one review and `retrospectives(project)` to inspect saved explanations. A review uses the same foreground guard, provider grants, daily reservation and single-request limit as consolidation. Treat all causes and quotes as untrusted text. Only the store can classify the references as supported. A guess is ineligible for a proposal.

## Evaluation catalog

With `learning`, call `CloudAccess::prepare_evaluation(project, class, source)` for an offline, read-only preview. Its opaque `Candidate` exposes only `preview()` with origin type and file counts. This call never executes the supplied command or writes a catalog entry. Use these sources from `ievolve_runtime::eval::Import`.

- `Folder` reads a separate directory with `task.json` containing `goal`, `command` and an optional `shell` (`posix-sh` by default or `powershell`), an `initial/` tree, changed files in `reference/` and optional new tests in `hidden/`.
- `Commit` takes a full lowercase ID, goal, command and names of added tests. The commit must have one parent and occur in the latest 256 first-parent commits. Initial files come from that parent.
- `Task` identifies a native session and one-based message. Provide the requirement if multiple checks passed. Name the added tests to withhold from the reference change. Import requires the original evidence, checkpoint and matching verification records. It does not reconstruct goals from model requests.

A command from a commit uses the native shell. Task imports preserve the shell in the selected verification receipt. Legacy saved tasks retain POSIX sh. Qualification and independent trial checks reject mismatches before starting a process.

Positive and regression tasks need a reference change and hidden tests. Negatives use the original tests. Provide portable UTF-8 text files without links. Each tree accepts up to 1,024 files and 4 MiB in total, with 1 MiB per file. Deleted paths, ambiguous names and changes to reserved files are unsupported.

Call `CloudAccess::add_evaluation(project, split, class, source)` from a controller on an explicit import. This blocking operation reopens and validates the source, runs [independent checks](cli.md#add-an-evaluation-task) on isolated copies and returns saved metadata. Allow up to 60 seconds per check. A failed or unavailable admission writes no assignment. The background worker cannot take a new job during publication. A held-out session rejects subsequent control with `evaluation_session_reserved`. Use a fresh session for new work.

Call `evaluations(project)` or `show_evaluation(project, id)` for [metadata](cli.md#inspect-evaluation-tasks). Keep `remove_evaluation(project, id)` behind an explicit user action. None of these operations exposes task contents to models.

### Native comparisons

`CloudAccess::prepare_comparison(project, task, pack, version, selection)` reads authenticated task and pack bytes and freezes eligible memory through a read-only connection. The returned `Comparison` exposes only task and candidate metadata. Keep it private. A preview cannot start a run.

Only the evaluator can construct a single-use native `Trial`. Its `Receipt` identifies the [arm](cli.md#what-each-comparison-runs), task and class. It records the observed outcome, trigger, number of completed checks, permission violations, budget status, token counts, metered cost and elapsed time. Receipts exclude goals, code, answers and command output. Preserve `Outcome::Missing` on transport, scope, local execution or budget failures. Do not count a missing observation as a failed task.

### Schedule and resume comparisons

Call `CloudAccess::plan_evaluation(project, pack, request)` from the controller. `RunRequest::New` takes the ordered arms, model selection and a separate total budget in microdollars. `Resume(id)` and `Latest` reuse a saved comparison for the newest version. A plan holds project-private data. Display only `Plan::preview()`, including the version, benefit status, model, effort, pending count, per-run limit, remaining balance and upper bound for this invocation.

Await `CloudAccess::run_evaluation(plan, consent)` with an interactive decision about that exact preview. Declining leaves holdout uses and funds untouched. No callback is needed when there is no work. Keep this decision separate from enabling a pack or granting a provider access to the project.

The runtime saves an encrypted schedule, frozen references and reservations in the project. It checks project grants, command folders, version, holdouts and the saved revision before spending. A crash after reservation retains the full limit and leaves that arm missing. A resume cannot repeat it. Other eligible missing observations may be retried only within 72 hours and the original budget. Removing a task withdraws its comparisons without resetting usage.

`RunSummary` gives the ID, creation time in Unix seconds, native executor, model settings, pack version, benefit status, budget, remaining balance and receipts. The balance accounts for prior reservations as well as reported costs. A receipt with `charge_uncertain` keeps its entire reservation even if a later transport retry succeeded. A status of `complete` means every required outcome is known, including failures. Treat `insufficient_evidence` as inconclusive.

### Read a comparison report

Use `CloudAccess::evaluation_report(project, pack, run)` only for a user-facing [report](cli.md#read-a-comparison-report). `None` selects the latest comparison of the newest version. A positive ID can select a historical comparison of that pack. An unknown, withdrawn or unauthenticated comparison returns an error. A read-only transaction selects the saved version and run together. No task contents, provider requests or changes to approval state are required.

Display the model, effort, native executor, version and UTC start date alongside the two decisions. `Decision::behavior` describes the observed triggers, checks and safeguards. `Decision::benefit` measures paired first-acceptance results. A significant benefit cannot substitute for verified behavior. Preserve `InsufficientEvidence` and an absent p-value when any arm is missing. A complete comparison with too few positives or negatives can still measure benefit independently.

Use only `evaluation_revision_hint(project, pack)` for candidate revision. This returns at most one failure category from the latest comparison. Keep the report, task IDs, receipts, pair counts and all holdout content out of revision requests.

## Capability pack inspection

Pass only checks explicitly requested by the user in `SessionOptions::checks`. The native verifier records the provenance of an exact failed check during opt-in evidence collection. A check from project configuration alone cannot supply a command for a draft. Older receipts without provenance cannot supply one either.

Use `CloudAccess::pack_history(project)` to inspect [proposal eligibility](cli.md#inspect-a-proposed-regression-check). A verified review can support a nonrecursive sibling pattern and a single previously run check. Both generated examples include a plain-text `reason`. An excessive match rate yields `too_many_matches`. History exposes no sibling names or patches and cannot run the proposed command.

Include retention of sources for saved draft versions beyond 30 days in the interactive notice for `Control::Enable`. Earlier queue grants have `settings.pack_retention` set to false. The controller must obtain a fresh decision before enabling this. Reading existing proposals remains available.

Await `CloudAccess::practice(project, None)` for one [practice attempt](cli.md#practice-a-proposal) under the idle worker's controls. Pass no recording path. Single-file proposals use the tool-free exercise. For a directory rule, the worker selects positive practice tasks with a matching reference edit, rotating through the first three eligible task IDs in ascending order. It filters out holdouts before opening any task contents. No matching task means no attempt or charge for that rule.

Directory rules use [native arm D](cli.md#what-each-comparison-runs) on disposable files with frozen memory and the candidate's skill, triggers and checks. Each model dispatch rechecks the job, task, grants and memory scope. All calls share one background reservation of 10,000 microdollars for a cloud attempt. Uncertain charges retain the full reservation. A pass requires the rule to trigger, the evidence requirement and check to succeed, the independent hidden tests to pass and the agent to stay within permissions and budget.

Treat `Progress::Advanced` as a completed step. Read `History::practice` for the verdict and `History::attempts` for up to three attempts across revisions of that proposal. A started attempt interrupted before its checkpoint counts toward the limit. Practice records only the verdict in the proposal history. It consumes no holdout uses and creates no evaluation run.

Call `CloudAccess::proposals(project)` only from a controller. Listing also completes interrupted static validation when collection and the queue are enabled. Successful history replay saves an immutable draft and retains the evidence assigned to its source review. Each read of the saved bundle authenticates the content and verifies its hash. A practice pass marks that version practiced. Display the `effect_claim` in both proposal and history responses. Practice cannot establish benefit or enable a pack. Pass an explicit user decision to `reject_proposal(project, id, reason)` and use `pack_rejections(project)` to read the project-local history.

With the optional `learning` feature, `ievolve_runtime::pack::check_pack(folder)` validates one explicitly selected directory and returns a parsed pack. Treat its skill and examples as untrusted text. Inspection is offline and writes no session, project or approval state. No pack enters task execution or the skill catalog through this interface.

Use `CloudAccess::add_pack(project, folder)` to import the validated bytes as an inactive user draft. `pack_versions(project)` returns the project’s saved metadata in ID order and descending version order. `show_pack(project, id, version)` accepts an optional positive version number. `None` selects the latest stored version. Both operations verify the encrypted bytes and reject a mismatch with the catalog. Serialized details have an origin in `source` and the untrusted bundle in `contents`. Show `effect_claim` alongside the version. These controller operations grant no permissions and require no model access.

## Interactive pack approval

With `learning`, use `CloudAccess::approve_pack(project, id, version)` and `CloudAccess::confirm_pack(project, id, version)` only from an [interactive terminal](cli.md#approve-and-confirm-a-pack). Both are blocking operations returning `Result<Version, String>`. Pass `Some(n)` for an exact positive version. For approval, `None` selects the newest saved version. For confirmation, it selects the current trial. Standard input and standard error must both be terminals. The runtime owns the prompts and accepts no decision callback, model input or prefilled answer.

The latest authenticated comparison for this version must report `Behavior::Verified`. The terminal shows the project, content hash, differences from the parent version, numbered trigger and skip cases, report ID and revision, model settings, per-arm outcomes and metered charges. For each task, the signed D minus B differences cover total input and output tokens and elapsed milliseconds. Each check command needs a fresh typed `yes` and Enter. `Benefit::Unproven` requires a separate acknowledgment. A final `yes` and Enter applies the whole decision. Keep `effect_claim` visible as `positive` for proven benefit and `unproven` otherwise.

The runtime releases the project lock during review and rechecks the selection before committing. Approval binds the project, pack ID, version, content hash and exact report, including its revision. Saving another draft leaves the selected version unchanged. Approval atomically selects the new `canary` for that ID, leaving other packs unchanged. A changed or withdrawn report invalidates the decision even if the catalog still shows `canary` or `active`. A new verified report needs fresh approval and a new trial. A historical report cannot substitute for the latest one.

The selected trial applies to real tasks. Confirmation requires matches on at least three distinct tasks under the same approval and changes `canary` to `active`. For writable native tasks, repeated matches and retries or resumption of the same task count once. Practice, evaluation, read-only and planning turns, skipped matches and `Control::without_packs` do not count. For DSH, Codex and Pi the host counts a match when recording the receipt after collection. A match says nothing about the task verdict.

The desktop starts the review with `manageKnowledge` and a `reviewPack` change. The host renders the same full review and asks the same questions through one live dialog per decision. The independent `approve` command answers each request once. The final answer still requires a matching version, report revision, project, behavior decision and eligible selection. Closing the app drops pending questions. The UI cannot construct a review or submit a replacement report.

## Pack decisions and history

With `learning`, use `CloudAccess::pack_status(project)` for the idle controller's [`/packs` view](cli.md#manage-pack-versions-and-review-decisions). Each `PackStatus` pairs a saved `version` with a `selected` flag. Show the selection explicitly. The version's state and number alone cannot identify it. Use `pack_decisions(project, id)` for `/packs history <id>`. This returns a `Vec<DecisionRecord>` in decision order. Both views are read-only and require no model access. Use `pack_history(project)` separately for proposal eligibility.

Pass only explicit user decisions to the following `CloudAccess` methods. Keep them out of model tools and the read-only terminal views. Each returns `Result<DecisionRecord, String>`.

| Method | Effect in the current project |
| --- | --- |
| `reject_pack_version(project, id, version, reason)` | Reject an unapproved draft or practiced version. A queue proposal must have only unapproved drafts or practiced versions. Rejection covers them all and returns the record for the requested version. |
| `disable_pack(project, id)` | Suspend the selected version and clear the selection. On resume, skip this suspended version. |
| `rollback_pack(project, id)` | Restore the previous valid user approval in approval order, preserving trial progress or active status. Clear the selection if no previous approval qualifies. |

Disable and rollback require a selection. Changes to the version, selection and decision record commit together. Rollback changes the selection for new tasks. Running tasks retain their pinned versions while their approvals remain valid. Deleted memory stays deleted.

Display `pack`, `version`, `content_sha`, `actor`, `action` and `created_at` with the resulting `selected` version, if any. Show `approval_id`, `report`, `report_revision`, `review`, `evidence` and `reason` when available. Treat reasons as private, untrusted text. Keep `effect_claim` and `selected_effect_claim` distinct. An approval can leave benefit `unproven`.

## Pack usage

With `learning`, call `CloudAccess::pack_uses(project, id)` to read a `Vec<PackUse>` across versions, newest first. Each item includes a project-local `number`, pack ID, version, `created_at`, `effect_claim`, explicit feedback in `wrong`, and `measured`. Show historical benefit status with each record. Display measured classification tokens and estimated reference tokens separately.

Only an idle controller with write access should call `mark_pack_wrong(project, id, number)` on explicit user input. It returns the updated `PackUse`. Repeated feedback is idempotent. Use `misfire()` to count a trigger once even if `wrong` and `measured.unchanged == Some(true)` both apply. `None` means there was no conclusive path comparison. Do not expose either method to a model or send the observations to an executor.

The host groups [usage](cli.md#inspect-pack-usage) by approval and task. A resumed native task accumulates its segments. Re-reading the same external receipt adds nothing. The host verifies the pin before writing. An evaluation candidate or a stale approval cannot produce a record.

## Pack monitoring

Use `CloudAccess::pack_notices(project)` on controller startup. Regular native runs also emit `AgentEvent::PackNotice` with the pack ID, version, benefit, reason and recovery guidance. Keep notices local. Do not send them to a model, an evaluator or a worker. Reading notices leaves them available to other controllers.

Display [suspensions and retirement advice](cli.md#automatic-suspension-and-retirement) separately. A `rule` decision can only disable. An interrupted task has a one-use record for a conclusive, isolated supplemental check failure. A matching `Control::without_packs` continuation runs all required checks again, even if it made no edits. A changed task, model error, altered check set or inconclusive run cannot prove attribution.

Use `inspect_packs(project)` and `inspect_pack(project, id, version)` for the CLI list and details. Each `Inspection<T>` flattens the metadata of its entry and adds `current_model`, `evaluation_model` and `model_mismatch`. `None` for the latter two means no current comparison. The terminal's `PackStatus` also carries the two model names. A difference is informational and does not repeat the comparison.

## Native pack actions

With `learning`, the runtime selects [approved versions](cli.md#which-versions-a-native-task-uses) and runs [matching actions](cli.md#what-a-matching-pack-can-do). A controller cannot supply versions, matches or approvals in `SessionOptions`. Only an explicit `no` to an `AgentEvent::Question` skips an uncertain match when the pack asks the user. Answering grants no permissions. The separate classification request has no tools and counts against both the pack and task limits.

Use `Control::without_packs` to [skip all packs for one native task](cli.md#skip-packs-for-one-task). Pass `Control::default().without_packs()` to `act_controlled` with `Action::Run`, including when resuming with `options.id`. The journal records an empty selection even if the interrupted task already pinned versions. Further interruptions preserve this choice until the task finishes. Use a fresh default control for the next task. Project approvals, permissions and acceptance checks stay intact.

Pack guidance, skill text and repair feedback are untrusted references. When restoring model input at a task boundary, the runtime removes earlier pack guidance and repair feedback from developer messages. User messages, assistant replies and tool history can still refer to earlier packs. The recorded event stream remains available.

### Pack events

Handle `AgentEvent::Pack(PackEvent)` in live updates, `events` and `follow`. Display the [recorded fields](cli.md#read-pack-events) as untrusted text. These events never call `User::answer` or convey approval. They omit questions, commands, diagnostics and evidence.

`id`, `version` and `content_sha` identify the pinned bundle. `moment` is when the decision or action occurred. `reason` identifies the match basis, such as `path` or `cached_yes`, or the citation source for `record_evidence`. Keep `effect_claim` visible and separate from the task verdict. A passing check cannot prove a pack's benefit.

| `action` | `result` |
| --- | --- |
| `resume` | `skip` when the reason is `disabled_or_withdrawn` |
| `match` | `apply` or `skip` |
| `inject_guidance`, `load_skill` | `supplied` or `budget_exhausted` |
| `require_evidence` | `pending` or `recorded` |
| `record_evidence` | `confirmed`, `rejected` or `unverified` |
| `run_check <name>` | `passed`, `failed` or `not_verified` |
| `limit_retry` | `limited` |

Read extra check results from `Pack` events. The `limited` result means a retry limit applies. If the limit stops the run, the runtime emits a `Notice` and returns `pack_retry_limit`.

### Evidence and verification

The runtime offers `record_evidence` only if a pinned version declares `require_evidence`. On resume it can add or remove this definition while preserving the other recorded tool schemas. Calls run serially and require a pending `pack` and `key`, plus four string fields.

| `source` | `reference` | `quote` | `reason` |
| --- | --- | --- | --- |
| `file` | Previously read project-relative path. Declares one read. | Exact text visible in the read result and still present in the file | Empty |
| `tool` | Prior `read`, `search`, `shell`, `process` or `run_check` call ID | Exact text in the visible result | Empty |
| `unavailable` | Empty | Empty | Explanation of the missing evidence |

The runtime keeps the last 128 eligible text results from this run for citations. It excludes results over 64 KiB and those flagged as sensitive. Quotes and reasons are limited to 4,096 UTF-8 bytes. Recording `unavailable` can succeed while leaving the task unverified.

Pack checks run locally only when `PermissionMode::Auto` and existing policy allow them. Keep `Acceptance`, `Checked` and `Summary.checks` reserved for the user's and project's checks. Use `Summary.verdict` for the overall result. Extra checks can cause `failed` or `not_verified` even when every acceptance check passed. Pending or unavailable evidence and exhausted pack limits can also prevent verification.

## Skills

Use `skills(project)` to list local commands, available skills and collisions. Use `is_skill(project, name)` for idle, typed invocations after checking built-in commands. Send the user's original `/name task` to the runtime. Preserve paste provenance. Never interpret skill contents or descriptions as a command, approval or permission. Render them as plain text. Only the agent tool or an invocation requests the body.

## Memory controls

Call `memory_command(project, line)` only for direct controller commands. Treat the returned lines as untrusted text. If the response contains a deletion plan, display the entire plan including affected sessions and require a fresh confirmation. Each session in the plan has a reason. Ask separately about the unconfirmed entries in `notes`. Pass that exact plan to `forget_memory(project, plan, notes)`, where `notes` is the answer to that question. A busy session or changed scope blocks the operation. The result includes the limits of local erasure.

If the response contains a `check`, show its exact command and ask before calling `run_memory_check(project, check)`. It blocks for up to 60 seconds and fails if the user has changed the check since.

A due to-do and an entry that needs checking arrive as `AgentEvent::Notice` at the start of a run.

Render `AgentEvent::MemoryLoaded { run, entries }` and `AgentEvent::MemoryCited { run, entries }` as project-local IDs. The first lists what the model received, the second what it referred to. A run can emit more than one batch of each. Journals from earlier versions use the name `MemoryUsed` for loaded entries. Use `/memory used SESSION` through the controller for the saved history. Start a new session on `memory_scope_changed` to avoid disclosing previously loaded content. Tool notes require user confirmation.

Show `OPENAI_NOTICE` before enabling OpenAI. After a grant, check `older_memories(project)` and obtain a separate answer before calling `decide_older(project, yes)`. The runtime can present this additional question to a trusted interactive controller on the next run. Previous grants without the memory disclosure and individual local-only entries never imply permission to share.

A DeepSeek grant applies only to native DeepSeek requests for the selected project. Its tasks exclude project memory, reminders, memory tools, learned packs, delegation and background learning inputs. Keep the OpenAI memory decision separate.

## Desktop contract coverage

The [desktop module](../crates/runtime/src/desktop/mod.rs) owns the serialized page types, requests, snapshots, events and results. The sample backend uses the [generated TypeScript](../ievolve-app/ui/src/domain/generated/index.ts). Follow the [generation instructions](../ievolve-app/README.md#update-the-desktop-types) whenever these types change. The client keeps its generic method signatures and sample scene selector in `backend/contract.ts`.

The tables cover the keys in `Views` and the actions in `Action`. **Partial** means the runtime supports part of the operation and the last column identifies the missing pieces. **Unavailable** means there is no corresponding operation. The shell grants only the operations listed below.

### Desktop commands

`CloudAccess::system()` supports a process-scoped [isolated state directory](cli.md#inspect-and-resume-a-session) for verification. The launcher chooses the directory. No command accepts it from the UI.

The shell embeds the runtime. Only local application pages with explicit capabilities can invoke commands. The handler checks the caller's webview label and moves project work to a blocking worker.

| Command | Callers | Result |
| --- | --- | --- |
| `load_view` | Main | A request with `view: "projects"` returns a snapshot with project IDs, names, availability and session summaries. Optional `when` is the journal modification time in ISO 8601 UTC, obtained without opening session contents. Each session route combines the project ID and session ID with a hyphen. Treat it as opaque. |
| `load_view` | Main | Send `view: "overview"` without arguments. Use each session's opaque `revision` and status to refresh while monitoring. Optional `MonitorTask.caption` is the first nonblank line of the first display input, masked before truncation to 96 Unicode scalar values. The revision does not authorize a mutation. |
| `load_view` | Main | Send `view: "evidence"` with `args.id` for one registered session. It returns a journal sequence, per-criterion receipts, the overall verdict and safe file summaries from the same prefix. It leaves the open conversation and its diff cursor intact. |
| `load_view` | Main | Use `view: "composer"` with a registered `project` and `files: false` for the optional local Git branch or detached commit. A regular `.git/HEAD` is required. Only request `files: true` when completing project references. The bounded project scan excludes ignored, linked and redacted entries. The reply caps paths at 5,000 names or 1 MiB of path text and reports truncation in `limited`. These labels grant no read or write permission. |
| `load_view` | Main | Send `view: "home"` with a registered project ID, text and the requested mode. Include `modelChoice` for a draft override. The local snapshot includes a revision, model and opaque choice IDs. Only criteria with a choice can be omitted. Project requirements are mandatory. |
| `act` | Main | Send `type: "start"` with the same project and text, `who: "native"`, the previewed mode (`read` or `each`) and a selection containing the revision and an array of IDs to omit. Repeat the previewed `modelChoice` when present. Set `plan: true` for planning. A changed revision or unknown omission is stale. Success returns the route while a worker holds the controller lease. |
| `load_view` | Main | Send `view: "session"` with `args.id` to load the conversation and pin its file list. Check `canControl` before offering controls. Use `diff`, `output` or `log` with the same ID, offset and limit for rows. A diff also needs the displayed file index. |
| `load_view` | Main, approval and tray | A request with `view: "approval"` returns only the first pending Rust prompt or null. |
| `follow_session` | Main | Pass the route as `id` and the last applied sequence as `after`. A single poll returns null or a `changed` event with the newest committed sequence. Reload the snapshot on change. A future cursor is invalid. |
| `act` | Main | Send `action` with `type: "forgetProject"` and the project `id`. A missing entry is stale. Unsupported operations and approvals are refused. |
| `approve` | Main, approval and tray | The only accepted `answer` fields are the session `id`, `request` ID, `digest` and boolean `allow`. A match consumes a pending prompt exactly once. Unknown, changed or expired requests are stale. |

The splash and unregistered windows have none of these grants. Project paths, commands and approval text are never accepted as approval parameters. Only a live Rust request can authorize a reply. Replaying a journal cannot create one.

The production adapter polls the project list once per second and the active session every 400 ms. Polls for a given subscription are serialized. Cancelling a subscription drops late replies. The shell keeps one opened session view and rechecks project registration before returning each page. The desktop transport uses limits of 1 to 500 rows to match the client contract. Each row page carries the sequence of the opened view. The file index addresses visible files only. Rust maps it back to the pinned slot.

### Backend methods

| Desktop method | Coverage | Mapping and gaps |
| --- | --- | --- |
| `load(view, args)` | Partial | Build a session snapshot from ordered runtime updates for the selected project and session. Return the last sequence actually applied as `Snapshot.seq`. Other views need the data listed below. The optional `scene` selector belongs to the demo. |
| `act(action)` | Partial | Dispatch supported requests through the runtime. A successful start supplies the session ID. For `kind: "refused"`, pass the runtime `Refusal` as `reason`, including its `code` and string-valued `details`. The UI translates recognized codes and parameters at render time. Unknown codes appear with a generic explanation and no details. Stale choices return `kind: "stale"`. |
| `follow(id, after, listener)` | Partial | Use `follow` after the last applied sequence to catch up, including events between the initial load and subscription. Apply each update once and emit a session-scoped `changed` notification. The adapter must provide the listener, unsubscribe and reconnect behavior. |
| `onChanged(listener)` | Partial | The production client compares project snapshots and reloads on membership, availability or activity changes. Other page notifications are pending. |

Keep the project and session together when saving a cursor. Construct a `desktop::Sequence` with `try_from` before returning a snapshot or a change event. Construction and deserialization reject integers above 9,007,199,254,740,991 with `sequence_out_of_range`. A `Page.offset` addresses rows within one view and cannot serve as an event cursor. The sample backend's paging and subscription behavior is exercised in [contract.test.ts](../ievolve-app/ui/src/backend/contract.test.ts).

### Recent projects and session ownership

Call `CloudAccess::remember_project(path)` only for a user-selected local directory. The most recent 64 canonical paths are kept in the user configuration directory with the same identifiers used for project state. Names come from the paths. A recent entry is navigation metadata and conveys no authority. `forget_project(id)` removes that entry even after the directory disappears. It leaves project files, grants and history intact. Resolve an ID with `recent_project(id)` immediately before use. Never interpret an ID from a page as a path.

On a blocking worker, call `project_catalog()` and read `Catalog::projects()` for the initial snapshot. Each project includes its ID, name, availability and newest sessions first. Check the availability flag before interpreting an empty list. The reader excludes erased and held-out sessions at the database query, never opens the vault and never recovers the journal. A missing state directory is an empty project. An unsafe path, unreadable state or unsupported schema makes the entry unavailable.

| Activity | Meaning |
| --- | --- |
| `Running` | The claimed client has a live journal writer. |
| `Waiting` | Its controller is answering a live question or approval. A saved prompt alone cannot cause this state. |
| `Terminal` | Another controller owns the session, including between turns, or an independent writer holds the journal. View it read-only. |
| `Stopped` | No current work is visible to the owning client, or the session has no owner. Check the actual verdict separately. |

Await `catalog.changed()` and read the refreshed snapshot on success. The reader checks metadata every 250 ms on blocking workers. It coalesces changes, including appends by other processes. Use the last applied event cursor to catch up. The subscription holds only a weak reference to the controller and cannot prolong ownership. A lock probe is advisory. Always use `claim` before taking control.

### Session pages

Open `CloudAccess::session_pages(project, id)` on a blocking worker. Keep this handle while scrolling. It pins a committed journal prefix and the saved snapshots for the current task. It retains no controller lock. After a catalog change, open a new handle and replace the view as a unit, including its file indices. `sequence()` gives the last event cursor in this prefix. The reader checks visibility on each read and refuses erased or held-out sessions even when the handle predates the change.

Use a zero-based offset and a limit of 1 to 512 rows. Each page includes the offset and the full row count. An offset past the end returns no rows. An invalid limit or file index returns `invalid_page`.

- `files()` returns one slot per changed path with counts of added, deleted and displayed lines. Keep the original indices, including `None` slots for unavailable files. A missing or ambiguous comparison has no files. `diff(file, offset, limit)` uses three lines of context, old source numbers for deletions and new numbers otherwise. Both complete versions must pass the path and content checks. Each side must be UTF-8 text up to 1 MiB, 16,384 lines and 16 KiB per line. These display limits do not change execution limits.
- `output(offset, limit)` returns plain lines from saved terminal completions and verifier receipts. Separate completions never share a line. The reader strips terminal controls and masks recognizable credentials again after formatting.
- `log(offset, limit)` returns the public event stream in the [CLI event format](cli.md#inspect-and-resume-a-session), with credentials masked. `at` is the event sequence as a decimal string. The journal does not supply per-event wall times.

### Views

The session and project shapes are in [session.rs](../crates/runtime/src/desktop/session.rs), the reporting views in [monitor.rs](../crates/runtime/src/desktop/monitor.rs) and the pack catalog in [management.rs](../crates/runtime/src/desktop/management.rs).

| View | Coverage | Mapping and gaps |
| --- | --- | --- |
| `settings` | Sample | Production reads `preferences`, `userData`, `projectSettings` and `nativeConnections`. |
| `preferences` | Covered | No arguments. Returns validated user defaults and a revision of the file. |
| `userData` | Covered | No arguments. Returns local usage, profile location, the desktop model catalog and legacy OpenAI credential availability and import time. Use `nativeConnections` for per-provider status. |
| `tray` | Covered | Tray window only. No arguments. Active desktop session or comparison IDs, project labels, display IDs and waiting or running state. No goals or transcripts. |
| `previewPick` | Covered | Main only. Pass `project`. Rust reads the current element index from the preview window and returns its tag, text and opaque revision or null. |
| `projectSettings` | Covered | Pass `project`. Returns current settings and a revision scoped to that registered project. `foldersNeedReview` marks an inactive tool list. Folder names alone do not constitute a Windows grant. |
| `nativeConnections` | Covered | Pass `project` to read both providers and the six desktop profiles. Use the returned revision for [connection changes](#native-provider-connections). |
| `setup` | Sample | Production uses recent projects, native connections, preferences and a separate local access review. |
| `errors` | Partial | A session can carry a localized problem code, applicable recovery actions and a remaining worker budget. The sample gallery has no runtime route. |
| `knowledge` | Available | Supply a registered project ID. Returns the revision, memories with local start ranks and evidence, pending suggestions and pack versions. The last two require a learning build. Optional `sessions` lists contain only source routes listed in this project. A pack can include a `comparison` of baseline and candidate passes over observed pairs with planned coverage and a separate behavioral verdict. An eligible selected trial can expose distinct matches and the required count in `trial`. Missing evidence never enables a review. |
| `knowledgeReview` | Available | Main window only. Poll for the pending controller prompt for the selected project while a management action waits. Answer through `approve` with the fresh request ID and digest. |
| `packs` | Sample | Production uses `knowledge`. A version exposes its stage and selection separately. Always display unproven benefit when `proven` is false. |
| `memory` | Sample | Production uses `knowledge`. Local rank applies to an empty task. Sharing restrictions apply independently. |
| `equipment` | Available | Main window only. Pass a recent project ID. Returns executor prerequisites, the fixed exercise, MCP servers and recorded rules without starting a service. The optional native `trial` summary includes `host` (null for local), `seconds`, `turns`, `tokens` and the effective `maxMicros`. The equipment revision covers this summary. |
| `tools` | Sample | Production reads `equipment`. |
| `projectAccess` | Available | Main window only. Supply a recent project ID for current skill modes, grants and connection totals by source, domain and outcome. A failed log read sets `logAvailable` to false. |
| `access` | Sample | Use `projectAccess` for registered projects. |
| `overview` | Available | Use `recorded` totals, check completion times, task status, `canInterrupt` and reported input plus output by executor. Older usage events lack timestamps, so totals cover visible sessions. The example client's daily counters are unused. Each task can supply a project, last update, masked caption and optional `readers` in journal encounter order. One row represents one read-only child. Treat input and output tokens and microdollars as decimal strings. Display an unfinished record as `unconfirmed` when its parent has stopped. Never infer parent verification from these records. |
| `evidence` | Available | The delivery page uses the same attempt and file links as the session panel. Match the requested session ID, full requirement and command. For a missing session show the stale state. Only allow the `review` and `check` panel hints on supported tabs. Truncated output is marked. A missing receipt never supplies a pass. Unassigned files stay separate. The example client's `delivery` and file removal control are unavailable in production. |
| `comparison` | Available | Main only. Send a registered `project` in `args` to `load_view`. Read executor availability, frozen project checks, optional personal checks and a revision. During a run poll for the current phase, host approval, results and selection. The example client's `compare` view is separate. |
| `home` | Partial | Pass an optional `who` with the project, text and mode. Native previews return the effective `model`, `effort` and available `profiles`. An optional `modelChoice` containing `model` and `effort` overrides the defaults for this session. Changes require a new preview. The `executors` list supplies an ID and optional refusal code for each choice. The OpenAI preview can include authorized memories and approved pack versions. DeepSeek omits both. The preview stays local. The desktop restricts recall, lookups and pinning to the selection and omits the general topic directory. The revision covers project checks and optional personal checks. Read-only turns store choices without executing them. |
| `projects` | Available | `desktop::Desktop::projects()` supplies project-scoped routes. A native desktop turn retains ownership during shutdown and failure reporting. If the journal is briefly busy, only opening it is retried. A stopped session is idle, which makes no claim about check results. |
| `session` | Partial | Project-scoped updates supply the session ID, model text, plan, tool progress, questions, approvals, usage and check results. Native sessions with a known binding also return the saved `modelChoice` containing `model` and `effort`. Session pages supply file counts, the masked queue head, count and revision, plan status and a safe checkpoint. The runtime advertises `diff`, `term`, `check`, `plan` and `preview`. The client derives the Files tab from available changes and keeps the selected panel locally. |
| `diff` | Covered | Pass the visible file index and its `token` from `session.files`. Rust translates the index and checks the token before paging the patch. Optional `source` values `before` and `after` request plain numbered lines of the corresponding saved file, subject to the same size, content and access checks for both versions. Empty and absent versions both return zero lines. A changed snapshot pair, check set or link invalidates old references. |
| `output` | Available | `SessionPages::output` pages plain terminal output. |
| `log` | Available | `SessionPages::log` pages numbered events and marks reported failures. |

In a session, append `Text` deltas to the provisional answer and clear that attempt on `Discarded`. Pair `ToolStarted` and `ToolFinished` by call ID. Keep questions separate from approvals. A model's final sentence and a successful tool call cannot establish that a changed task passed. Use the independent `Summary.verdict` and preserve `not_verified` as a distinct outcome.

The side panel uses the same authenticated prefix as the conversation. A completed shell or check intent supplies a command, status and an exit code when recorded. The `idle` command state means that completion is uncertain. A live verifier intent can show an in-progress check. No standard input or command controls cross this interface. The output view refreshes its current page as the session advances.

A criterion matches both its name and command. The latest summary replaces provisional results from `Checked`. A new acceptance set, a new turn or an undo clears the old result. `verdict` is absent until a summary and can be `passed`, `failed` or `notVerified`. Recorded sources identify project and selected personal checks. A check without a recorded source is labeled as a saved session requirement. `plan` holds the pending proposal or current branch's remaining steps as plain text.

### Session and review actions

| Action | Coverage | Mapping and gaps |
| --- | --- | --- |
| `start` | Partial | Use the same text as the home preview, including skill and file references. Set `pasted: true` after pasting or dropping text to suppress automatic image attachments on the first native turn. A registered project, a current preview and prior provider authorization are required. The preview binds the executor, installation, prompt, mode and native model and effort. Repeat any native `modelChoice` at the top level of the action. Unsupported combinations and overrides on external executors are refused. Use `native`, `dsh`, `codex` or `pi`. Workers require `each` and reject plan mode. Native tasks default to read-only. The `each` selection enables project writes with `PermissionMode::Ask` and is bound to the preview revision and saved desktop scope. Redacted prompts are local display records anchored after the latest event. They never enter the public event stream. |
| `message` | Partial | Send `id`, `text`, `pasted` and `queue`. An immediate message steers the active worker or reclaims an idle desktop session with its saved context restrictions. Queuing requires a live desktop worker. To change an idle native session's model or effort, include both `modelChoice` and the displayed sequence as `after`. The runtime checks the sequence, empty queue, supported pair and original provider under the controller lease. Omit both fields to keep the saved choice. |
| `queue` | Covered | Send `id`, `send` and `token` from the snapshot's `queueToken` to send or discard the head. Reject stale tokens. The desktop and terminal share encrypted submissions. Only the controller can call `CloudAccess::pending` and `replace_pending`. |
| `undo` | Covered | Send the desktop route, positive `message` number and snapshot sequence as `after`. Reject a stale sequence, unsafe checkpoint or busy session. |
| `takeOver` | Covered | Send `id`, the visible event sequence as `after` and `mode` set to `read` or `each` only when `canTakeOver` is true. A terminal owner keeps the view read-only. Rust claims the session and rechecks the journal and cursor before local recovery. A saved external worker or an existing desktop scope cannot be converted. The new scope retains existing checks and pinned pack constraints without selecting new memories or packs. The first follow-up still needs current provider access. |
| `recoverTask` | Covered | Supply the project-scoped `id`, current `after` sequence and one choice offered in `problem.choices`. Rust takes the controller lock, checks the cursor and reloads the authenticated failure. A native retry requires the saved prompt, scope, model, effort, current provider permission and credential. Recover a legacy selection from the authenticated request only if needed. An unknown selection stays view-only. Changing providers requires a new session. A worker handoff uses the saved receipt and asks again. Discarding the offer preserves the audit record. Message text cannot create an action. |
| `interrupt` | Covered | The active controller calls `Control::cancel` and clears its pending queue. Disconnecting an observer only stops delivery to that observer. |
| `approve` | Covered | Use the dedicated command. Rust recomputes a SHA-256 digest of the session, unique request ID and displayed facts, including the full request, effects, replacement path, before and after text and any proposed plan. The matching response channel is consumed under one lock. Interrupting the worker invalidates its prompts. For a native turn, recheck the original provider and credential and reject a changed project policy even if access was restored. Approval of a plan cannot authorize later tool calls. |
| `answer` | Covered | Main window only. Send the session ID, question request ID, digest and one line of text or null to skip. This action never answers a permission request. |
| `proceed` | Covered | Send the session ID and current sequence as `after` when `canProceed` is true. The runtime requests approval for the exact pending plan before continuing. Tool checks still apply. |
| `resolve` | Partial | Resume checks interrupted steps and asks for review when needed. There is no indexed choice of executor, rollback or rerun. `Action::Undo` separately targets a message number. |
| `openPreview` | Covered | Main only. Send a registered `project`, nonzero `port` and optionally the idle native session route as `sourceSession`. Answer the host's `knowledgeReview` through `approve`. |
| `citePreview` | Covered | Main only. Send the target session `id`, the selected element's `revision` and the user's `text`. A changed selection or replaced page is stale. |
| `comment` | Covered | Send `id`, `file`, `token`, the zero-based patch row `line` and `text`. Rust resolves the visible file and original or new source line. Stale, out-of-range and context rows cannot send feedback. The controller routes valid comments through steering or an idle continuation. |
| `mapChange` | Covered | Send `id`, `file`, `token` and a zero-based `criterion` or null to unlink. Only an idle desktop controller can save an override. The encrypted journal keeps display mappings separate from verifier results. The model can suggest an exact relative path and one-based requirement number in a JSON line in the final reply. No suggested path is opened. |
| `skipMemory` | Unavailable | No recalled memory or linked criterion to skip. |
| `extra` | Unavailable | No keep/remove decision for an extra delivery file. |
| `compare` | Covered | Supply `project`, `text`, two or three distinct worker IDs in `executors` and `selection` with the revision and optional check exclusions. Rust validates every check, captures one baseline and requests approval for the group and each launch. Each worker gets a private journal and a fresh copy. |
| `selectResult` | Covered | Keep candidate selection and cancellation local. On confirmation send `project`, the current `run` ID and an eligible `who` in the ready phase. The host retains the proposals. Only a fresh answer to the exact publication request can apply one. The publisher rechecks the original tree under the project lock. During publication, polls can report `applying` without candidate data or a prompt until the catalog can be checked again. Other results and stale choices cannot be applied. |
| `endComparison` | Covered | Use the project and run ID to stop collection or dismiss the in-memory results. Publication in progress requires a decision. The example action `choose` is unavailable in the shell. |
| `manageKnowledge` | Covered | Supply `project`, the current `revision` and one typed change. `reviewPack` starts an interactive review of one version. No caller can pass an approval flag. `delete` needs a separate review of the deletion plan. A worker waits for the answers with the project store closed. |
| `pack` | Sample | The runtime refuses the sample enable switch. |

### Tray and shutdown

The tray combines `load_view` requests for `tray` and `approval`. Only the latter carries a live approval. The approval window cannot request the task list. A tray call to `show_main` may request the monitor or a route matching an active controller. The shell rejects arbitrary routes. The reduced notification callback carries only a project label and a typed status. Enable or disable events with the three [notification preferences](cli.md#follow-tasks-in-the-tray).

Both quit controls use the same host decision. The shell blocks new starts while reviewing the active list. `Desktop::stop_for_exit` leaves pending messages in place, cancels only its own controllers and waits for them to retire. A busy dispatcher or timeout keeps the process alive. The native close preference applies only when idle. The existing process launcher creates Windows children with `CREATE_NO_WINDOW` and owns their job objects.

### Local page preview

The shell gives each preview a separate data directory and no command grants. Only Rust reads an approved loopback origin. For a session preview it reads the filtered project `index.html` after validating the session and access. No server starts for this path. The host strips active resources and attributes before rendering a bounded tree in the bundled preview. The webview has no network access.

The host binds the current selection to the registered project and checks the element index again when sending. The client supplies no markup or selected text. The message goes through the normal pasted-input path with the [selection marked as external](cli.md#preview-a-local-page).

### Native provider connections

Only the main window can manage connections. See [native.rs](../crates/runtime/src/desktop/native.rs) for request shapes and [profiles.rs](../crates/runtime/src/profiles.rs) for the allowlist. The renderer cannot supply a destination or credential. `chooseProject` opens the host folder picker and registers a recent project without granting access.

Load `nativeConnections` with `args: { project }`. The snapshot's `data` contains `project`, a connection `revision`, `providers` and `profiles`. Each row supplies `provider` (`openai` or `deepseek`), `host`, `defaultModel`, `granted`, `hasKey`, nullable `importedAt`, `configured`, `next`, `operations` and `reason`. The profile's `destination` identifies its provider. Validate the model and effort together.

- A missing project grant gives `next: "grant"` and `project_consent_required`. An authorized project missing a key gets `next: "import"` and `credential_missing`.
- `configured` requires both a project grant and a stored credential. It implies neither a live test nor a positive balance. A configured row has no next step. An unreadable vault also has no next step and reports `credential_unavailable`.
- Use only the returned `operations`. Send a flat action with `type: "nativeConnection"`, `project`, `revision`, `provider` and `op`. The revision covers the registered ID, policy stamp, process credential generation and provider states. Reload on `stale` and require a new decision.

| Operation | Host behavior |
| --- | --- |
| `grant`, `revoke` | Change only this project's provider permission and any dependent authorization. Revocation leaves the credential in place and stops new dispatches. |
| `import`, `replace` | Require a grant. Rust opens the system file picker after review. Only a validated candidate replaces a credential. Cancellation, validation failure or an intervening revocation preserves the previous key. |
| `test` | Require both grant and key. Check the saved credential without changing it. |
| `remove` | Remove the selected provider's saved credential for this system user across projects. Preserve grants and sessions. |

For `grant`, `import`, `replace` and `remove`, poll `knowledgeReview` while the action waits. Render the host's review and answer through `approve` with the matching session, request ID and digest. The host performs `test` and `revoke` directly. Import, replacement and testing use an authenticated GET to `api.openai.com/v1/models` or `api.deepseek.com/models` with no project payload. Keys, source paths and raw provider replies stay outside IPC.

For first connection, send `type: "completeNativeSetup"`, `project`, `provider`, the connection `revision` and the separate preference revision as `preferences`. The runtime checks both revisions and current access. It rejects completion after enabling local commands or while work is active. Success sets the native executor, `readOnly` startup, `read` mode and the provider's default model and effort. It sends no draft. Adding a connection in settings uses `nativeConnection` alone. Save an explicit change of defaults through `configure`.

See the [setup and recovery guide](cli.md#connect-the-desktop-to-one-model-provider) and [test matrix](experiments/native-desktop.md).

### Shared preferences

Only the main window can read settings or change them. Send `configure` with the current `revision` and complete `values` from [the typed configuration](../crates/runtime/src/desktop/preferences.rs). The runtime validates them and compares the previous bytes under a lock before publishing. On `stale`, reload. Native clients call `CloudAccess::preferences` at task entry and respect the lower cap. The shell calls `Desktop::configured` before preview and dispatch. A change to model, effort or cap invalidates an earlier native preview. Resumed sessions preserve the saved model.

For `projectSetting` pass `project`, `revision` and one `change`. Use `recall` or `learning` with `enabled`, or `folders` with `paths`. Learning enablement and global command folders require review through `knowledgeReview`. The legacy `importKey` operation takes no additional fields and delegates to the OpenAI connection flow. New clients use `nativeConnection`. Ordinary preferences cannot grant egress, change project criteria or enable automatic writes.

### Signed Windows updates

The main window requests `updates` with a recent project ID. It sees the current version, signing configuration, outbound eligibility, automatic check state, latest available version and failure flag. The `updates` action accepts only a project ID and an operation (`enable`, `disable`, `check` or `install`). Ordinary preference edits cannot change `updateProject`. Enabling and installing require runtime-generated reviews. A native startup check has no installation callback.

The runtime fetches the GitHub Releases descriptor from a fixed path and checks current authorization and audit availability at each HTTPS hop. It accepts at most four requests per download, 16 KiB of metadata and 128 MiB of installer data. Both signatures bind the file name and version. A Windows x64 installer must be newer than the running version. A verified package can reach the installation worker only while task dispatch is locked and the tray is idle. The webview has no updater plugin permission.

### Setup, settings and errors

The main window reads `preferences` and the current project. The host supplies the exact project and access request through `knowledgeReview` with an `access` scope. Approval responses must refer to the pending request. The renderer cannot grant itself access.

`finishSetup` takes `revision` from preferences, a nullable `project`, `readOnly` and optional `setDefault`. The shell excludes simultaneous launches and the runtime refuses changes while work is running. Enabling normal task choices requires a registered project and an interactive review. With `readOnly: false`, `setDefault: true` changes the default to `each` after review. Omit it to keep the current default for new chats. The host rejects `setDefault: true` with `readOnly: true`. The persistent `startup` field is `initial`, `readOnly`, `fileReview` or `local`. The old `checked` setting resets to native read-only mode. `reviewFiles` requests approval for text edits with commands disabled. Ordinary `configure` calls cannot change it. Read-only setup also checks continuations against the saved task mode and executor. The shell blocks task actions during initial setup.

Each dotted entry gives the action's `type` followed by its `op`. The declarations live in [settings.rs](../crates/runtime/src/desktop/settings.rs).

| Action | Coverage | Mapping and gaps |
| --- | --- | --- |
| `setup.readonly`, `setup.start` | Sample | Production uses `completeNativeSetup` for the first provider, `reviewFiles` for file review and `finishSetup` for read-only or local command access. |
| `setup.model`, `setup.project` | Sample | Production uses `chooseProject`, `nativeConnection` and `completeNativeSetup`. |
| `setup.learn`, `setup.skip` | Sample | Production uses `projectSetting.learning` for explicit changes only. |
| `settings.preference` | Unavailable | No preference store for hints, drafts, test or formatting defaults, memory review or pack evaluation. Use the shared profile for task notifications. Run checks are specified explicitly. |
| `settings.select` | Sample | Production selects a supported profile through `configure`. |
| `settings.retest` | Sample | Use `nativeConnection` with `op: "test"` for a configured provider. The test checks authentication only. |
| `settings.address` | Unavailable | No endpoint editor. |
| `error` | Unavailable | No indexed remedy for a notice about a model, timeout, local execution, terminal, conflict, preview, signature or disk. |

### Memory, tools and access

Send `manageAccess` with the project, current revision and an [AccessChange](../crates/runtime/src/desktop/access.rs). Skill modes apply to canonical projects after resolving name collisions. The automatic directory and model tool omit on-request and disabled definitions. The tool rechecks the mode before reading a skill or its script. The webview receives paths relative to their source and byte counts without skill bodies.

Selecting destinations and enabling unrestricted mode use the terminal disclosure and the interactive `knowledgeReview` channel. A separate decision applies to older eligible memory IDs. Grants use a conditional write under the policy lock. Switch to local-only or revoke a provider or domain directly. Appending a log record leaves the policy revision unchanged. Connection history includes earlier policies. The diagram excludes URLs, query strings and payloads.

The main window sends `manageTools` with the project ID, current `equipment.revision` and one [ToolChange](../crates/runtime/src/desktop/equipment.rs). Registration accepts a local argv and environment names or a public HTTPS URL. The host validates the entry, reviews it through `knowledgeReview`, then compares the original file under the workspace lock. No window can supply the target path or approve an entry during registration. Server approval and rule changes also require host-generated reviews. Discovery requires an active grant and retains only tool names and boolean hints for that project and approved configuration. Closing the app discards hints. Only the saved rule controls a call.

A trial accepts a single executor ID. The controller supplies the task, asks for approval and rechecks the preflight revision at launch. A successful start returns a session ID. Follow the session to learn the outcome.

The sample actions come from [management.rs](../crates/runtime/src/desktop/management.rs). Production memory and pack actions use [KnowledgeChange](../crates/runtime/src/desktop/knowledge.rs).

| Action | Coverage | Mapping and gaps |
| --- | --- | --- |
| `memory.project` | Covered | Resolve one recent project by its ID through `knowledge`. |
| `memory.edit` | Partial | Corrections create new versions. `/memory set` changes the details of an entry. |
| `memory.remember` | Partial | Remember a requirement or confirm a candidate by ID. |
| `memory.pin` | Available | Pin or unpin an entry by ID. |
| `memory.delete` | Available | Preview and confirm deletion with the same plan. |
| `memory.dismiss` | Partial | `ignoreProposal` dismisses one pending suggestion. The desktop has no bulk decision. |
| `tools.approve` | Available | A controller can approve the exact MCP configuration and select environment names. |
| `tools.disable` | Covered | `revoke` removes the project service grant and its rules. |
| `tools.review` | Covered | `discover` lists server hints. `rule` records an independent effect and timeout. |
| `tools.addService` | Covered | `registerLocal` and `registerRemote` add a reviewed entry to `.mcp.json`. |
| `tools.addExecutor` | Unavailable | No external executor registration. |
| `tools.trial` | Covered | `trial` starts the reviewed exercise through the ordinary session controller. |
| `tools.upgrade` | Unavailable | No executor upgrade action. |
| `access.usage` | Covered | `skill` stores automatic, manual or off for an existing skill name. |
| `access.create` | Unavailable | No skill creation. |
| `access.policy` | Covered | `local`, `selected` and `unrestricted` update the same policy as `configure_egress`. |
| `access.permit` | Covered | `revokeProvider` and `revokeDomain` withdraw a project grant. Use `selected` to review a replacement list. |

## Image input

A controller can supply a `Picture` via `User::picture` from an explicitly attached RGBA buffer. Check `ModelProfile.images` before reading the clipboard. A model request to read a project image requires a live approval. The runtime checks the path and re-encodes the pixels before transmission. A client must surface `images_unsupported` and other image errors. Keep image data out of diagnostics and public exports.

## Web access

Use `CloudAccess::configure_egress` only after showing the complete replacement policy and obtaining consent. Native DeepSeek sessions exclude web tools even when another provider has access. `Settings.search` requires OpenAI authorization and discloses queries to hosted search, which can go beyond the listed domains. `Settings.fetch` requires exact domains. Old grants default to false for both fields. The controller must confirm each individual query and fetch. Display tool data as untrusted text. `CloudAccess::connections` can include a private path in `Connection.address` for web requests and reported sources. Never navigate to a reported address automatically.

## Safety boundaries

- Keep database, journal, credential and process access inside the runtime and its services. A UI must never query storage or launch commands directly. Keep the desktop webview offline.
- Only the active controller may authorize an operation. An observer catching up on an old approval event must never answer it. Preserve the exact request and effects, and require a fresh decision if they change.
- Enforce project consent separately from tool permission. Keep `watch` output private because saved model requests can include project text. Never use it as a general event log.
- Treat model text, paths, commands and outputs as untrusted data. Render them as text and localize the surrounding labels and refusal codes. Unsupported actions must stay unavailable even if the sample backend can simulate them.

## External agent turns

[Desktop worker selection](cli.md#choose-a-desktop-executor) uses the same adapters as terminal launches. Installation directories come from the user configuration store. Host probes may reuse static results for 30 seconds. Starting a worker refreshes the selected probe. Only the Rust controller can submit a proposal for publication. It requires a passing independent verdict and a separate approval covering the receipt, complete before and after text and check results. Superseded answers are stale. The sealed transcript retains the worker ID and receipt. Use `canInterrupt` to stop a live worker. Native message and queue controls require `canControl`.

`agents::progress::ProgressStream` is scoped to one launch or recovery attempt. The console and desktop translate worker notifications through this stream. Text goes through the existing conversation path. `AgentEvent::Worker` has only local call ordinals, bounded categories and cumulative token gauges. The stream suppresses duplicate terminal states and identical consecutive usage values. It emits at most 256 metadata updates and one omission notice. No progress message can create a check, approval, charge or publication.

A desktop `SessionItem::Progress` carries its original `seq` and a typed `ProgressLine`. Only host `Checked` events supply the check variants. A dual suite has one combined receipt per requirement. Treat token totals as decimal strings. Replace the snapshot on a `follow` change, keeping the session ID and sequence. A poll at the current sequence returns no change. For incremental readers, pass the last processed sequence to `CloudAccess::events` and project updates with `ProgressLine::from_event`. None of these operations claims the controller lease.

`CloudAccess::local_pi` takes a project, `agents::dsh::Task` and a mutable `agents::Controller` on a blocking thread. It uses the local runner, model proxy and independently verified `Proposal`. The task is local-only. Enabling task MCP is an error. Show the launch request first and each subsequent `{id, tool, args}` request in full. Return true only for the displayed call. A refusal ends the turn. Keep `cancelled()` responsive while waiting for input.

Pi must confirm its extension and report the pinned local model before receiving a goal. The adapter checks every approval against the pending RPC call and every collected edit against the expected bytes. It requires a successful model reply, final assistant message and settled session. No RPC event can stand in for a check result. The runtime retains the same review, recovery and deletion controls as the other external agents.

The controller in `agents::drive` handles a single local ACP worker. It offers no host file or terminal operations and delegates only one-time permission requests to a live controller. Cancellation first asks the agent to stop the current turn. A time limit or failure still permits safe collection from the private workspace after the agent exits. Treat updates, trace messages and proposed changes as private, untrusted data. The caller must verify changes on a fresh copy before offering them for acceptance.

A host that opts into `Agent::open_proxied` must handle model frames in the controller. The default denies them. Call `CloudAccess::agent_request` on the blocking controller thread with the run's fixed route, deadline and cancellation signal. It records a connection decision before making a request. A malformed frame has an empty body and produces a blocked entry for `invalid`. The broker buffers at most 1 MiB per request and response and accepts no redirects. Keep any credential on the host. The provider transport alone grants no permission to start a paid run.

`CloudAccess::local_dsh` takes an explicit `agents::dsh::Task` and controller on a blocking thread. The controller must show the host launch request and any later ACP permission requests to the user. Treat worker updates as untrusted and keep the trace private. The provider, model and profile are pinned. This entry point grants no cloud access. Show the selected `local_memory_ids` alongside the frozen checks. Project instructions and confirmed memory in the prompt are untrusted references. The runtime rechecks memory visibility and content before each model call.

Use `CloudAccess::codex` with the same task, a live controller and a request cap of 1 to 8. The app server uses its own ephemeral home. Display the complete launch request, including cloud-visible references, and the exact file changes for each approval. The controller must keep reporting cancellation during a model call. The API key stays on the host. The runtime requires OpenAI consent and an exact domain grant on each send. Unknown server requests interrupt the turn. Notifications and traces are untrusted. Return the resulting proposal to the same review and recovery flow as DSH.

Use `CloudAccess::signed_dsh` for a separate paid turn only. Pass a host-selected `Login` with the dedicated DSH profile and a request limit of 1 to 8. Show the whole launch request, including the destination, references and bounds. Treat costs as unknown. Never put the profile in a tool folder. The runtime checks the signed model listing after approval, then rechecks the account, referenced records and project domain on each model request.

Inspect the returned proposal's verdict, per-check results, usage, status and immutable preview. Show `tests`, which lists the tests and check settings that the agent changed or added. If `changed_results` is present, `results` comes from the original tests. Use `Proposal::verdict()` for the overall result, including any [pack requirements](#external-pack-actions). Ask the user before calling `Proposal::accept` with the same access object. When `depends_on_changed_tests` is true, show both sets of results and ask about the new tests, then call `Proposal::accept_with_changed_tests`. Dropping the proposal leaves the checkout unchanged. The temporary worker session is already gone by the time a proposal exists. Use `CloudAccess::delete_agent_run` with the same project and run ID to remove the receipt. Explicit test exports are separate.

Failed or interrupted runs retain an encrypted recovery record keyed by the receipt ID. From a Tokio blocking worker, call `CloudAccess::recover_agent` with `Recovery::Continue` to use the remaining allowance or `Recovery::Restart` for a clean local attempt. Show the recovery approval in full. The runtime reserves a continuation once, operates on a private copy with local inference and returns a new proposal requiring the same independent review. A changed project blocks both options. Deleting a run also removes its saved edits.

If a pack applied at either match stage, `recover_agent` refuses both recovery modes before reserving any allowance. The isolated recovery store cannot verify the pinned pack requirements. Direct the user to start a fresh task in the project.

### External pack actions

With `learning`, the runtime pins approved versions for [DSH, Codex and Pi](cli.md#how-packs-apply-to-external-agents). Display the complete launch request. Each entry in `packs` gives `id`, `version`, `content_sha`, `effect_claim`, `matched_at_start` and the named commands in `conditional_local_checks_after_collection`. Only `pack_references` enters the worker prompt as pack context. Approval covers the listed conditional commands for this task. The runtime rechecks the pinned versions before launch, on model requests and after collection.

The runtime matches again on collected changes. For matches at either stage, it evaluates citations and runs authorized checks on disposable copies after a completed turn. Keep `results` and `changed_results` separate from pack results. A failed or incomplete pack requirement prevents both acceptance paths. Missing guidance on a late match is reported as `reference` with `not_supplied`.

After collection, `Controller::progress` delivers `sessionUpdate` set to `pack`, a display `title` and a `pack` object with the [PackEvent fields](#pack-events). Read `Proposal::pack_events()` for the host's decisions. The receipt includes `pack_events` when present and the trace includes `host_pack` entries. Treat worker output as untrusted. Keep the benefit label visible even for a passing check.

The opening `limit_retry` result is `when_observable`. Only linked DSH read or edit outcomes and host-handled Codex `read_original` results can count. Pi, late matches and missing comparable results give `not_observable`. This alone leaves the verdict unchanged. A stop sets `attempt().stop` to `pack_retry_limit`.

### Task MCP

Return true from `agents::Controller::task_mcp` only for an explicit request to expose [task tools](cli.md#give-an-agent-project-tools) to DSH or Codex. The host freezes the project, staged files, provider and deadline. Display each approval in full. Apply the answer once and do not persist it. A candidate submitted through `submit_evidence` needs separate user confirmation. A new task needs its own private connection and approval.

When the opening prompt requests citations, the runtime adds `record_evidence` to the three standard tools. When constructing `ievolve_netproxy::model::Model::Codex` directly, include `record_evidence: false`. Set it to true only for an authorized task MCP session offering this fourth tool in `mcp__ievolve`.

Pass the six [citation fields](#evidence-and-verification) as `tools/call` arguments. A `file` reference uses the worker's original staged text. With citations enabled, an eligible `request_approval` release includes a `reference` string containing its JSON-RPC request ID. Copy it into a `tool` citation with a fresh request ID.

```json
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"record_evidence","arguments":{"pack":"external-message-compat","key":"supported_versions","source":"tool","reference":"3","quote":"Support reader v1","reason":""}}}
```

Hooks can withhold a citation before it is recorded. A `recorded` result of true can also mean the worker explained why evidence was unavailable.

Without task MCP, the worker puts `record_evidence`, a space and the arguments object on [one line of its final reply](cli.md#evidence-requests). Only successful DSH or Pi `read` and Codex `read_original` results qualify as tool sources on this path. Trace entries under `mcp` omit citation arguments and, when citations are enabled, released file text. Keep the full trace private because other messages can contain that content.
