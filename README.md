![iEvolve — I was programmed to learn. I learned to reflect. I chose to evolve.](./assets/iEvolve-banner-README.webp)

<p align="center">
  <strong>English</strong> · <a href="./README.zh-CN.md">简体中文</a>
</p>

## Overview

**iEvolve** is a local-first AI agent with persistent memory, self-reflection, continuous learning, and the ability to evolve with every interaction.

iEvolve is a complete agent harness in its own right, the same kind of tool as Claude Code or Codex. It has its own execution kernel, so on its own it can read code, plan, edit, and run tests. You can also hand a task to DSH (DeepSeek Harness), Codex or Pi. iEvolve verifies the result before you accept it. Claude Code support is deferred.

The name *iEvolve* reads as “I evolve” and takes inspiration from Sonny in *I, Robot*.

**If you correct your agent today, what will it do differently tomorrow?**

> **Project status** · You can build the execution kernel and terminal client from source. With optional learning, you can [import and inspect pack drafts](./docs/cli.md#check-a-capability-pack). Native tasks [pin approved versions](./docs/cli.md#which-versions-a-native-task-uses) across interruptions and support [`--without-packs`](./docs/cli.md#skip-packs-for-one-task) for one task. For [DSH, Codex and Pi](./docs/cli.md#how-packs-apply-to-external-agents), iEvolve checks citations and runs authorized pack checks locally after collecting changes. The terminal shows [pack decisions and results](./docs/cli.md#read-pack-events). The terminal records [recent projects](./docs/cli.md#inspect-and-resume-a-session) locally. The runtime can [page through saved changes, output and events](./docs/runtime-interface.md#session-pages) while a task runs.
>
> **Connect a model** · [Open a project on the desktop](./docs/cli.md#connect-the-desktop-to-one-model-provider) and choose OpenAI or DeepSeek. Allow this project and import a key if needed. The first chat is read-only. Use **Ask for approval** to review each edit or local command. Commands run with your file and network access, even in a disposable working copy. Under **Settings → Models and services**, [manage connections](./docs/cli.md#manage-native-connections-and-defaults) and change new-chat defaults. [Existing conversations](./docs/cli.md#upgrade-or-roll-back-native-setup) keep their original provider. See [verification and limitations](./docs/experiments/native-desktop.md).
>
> **Desktop** · The [desktop shell](./docs/runtime-interface.md#desktop-commands) embeds the runtime. It can [start a task](./docs/cli.md#inspect-and-resume-a-session) in a recent project, stream the reply and reopen the conversation. Choose the native kernel or [configure DSH, Codex or Pi](./docs/cli.md#choose-a-desktop-executor). You can answer questions, approve a plan, steer or stop a task, queue follow-ups and undo a turn. Review the diff, link files to requirements and send inline comments to the conversation. The side panel also shows command history, verification results and the current plan. Follow a terminal session and [take it over](./docs/cli.md#take-over-a-terminal-session) after the terminal releases it. [Monitor tasks and inspect delivery](./docs/cli.md#monitor-tasks-and-inspect-delivery) to check progress and the evidence for each criterion. [Compare external workers](./docs/cli.md#compare-desktop-executors) on separate copies and review one result for publication. [Manage project memory and review pack versions](./docs/cli.md#manage-project-memory-and-packs) from the desktop. You can also [try an executor and register an MCP server](./docs/cli.md#try-an-executor-and-register-an-mcp-server) and [manage skills and outbound access](./docs/cli.md#manage-skills-and-outbound-access). A [stopped task](./docs/cli.md#recover-a-stopped-desktop-task) shows its cause and available recovery actions. [Share model, effort and spending limits](./docs/cli.md#share-settings-between-clients) with the terminal. You can [preview a local page](./docs/cli.md#preview-a-local-page) and bring a selected element into the conversation. [Follow tasks in the tray](./docs/cli.md#follow-tasks-in-the-tray) and choose which Windows notifications to receive.
>
> **Windows** · The [per-user Windows installer](./ievolve-app/README.md#build-a-windows-installer) includes the CLI and the process helper. [Desktop update checks](./docs/cli.md#control-desktop-updates) require a configured signing key and approved outbound access. [Examples are available in development](./ievolve-app/README.md#set-up). The sections below describe the broader design.
>
> **Drafts from reviews** · A verified review can suggest a [regression check for related files](./docs/cli.md#inspect-a-proposed-regression-check) such as `messages/*.py`. The draft reuses a failed check you supplied with `--check` and retains its evidence. iEvolve checks the rule against recent commits before saving it. During [practice](./docs/cli.md#practice-a-proposal), the native agent can try a directory rule on disposable copies of matching positive practice tasks. Each proposal gets up to three attempts under the background budget. Single-file proposals keep their tool-free exercise. Import and practice leave drafts inactive.
>
> **Pack evaluation** · [Validate and inspect holdout tasks](./docs/cli.md#add-an-evaluation-task) without revealing their answers. With learning enabled, [`ievolve eval run`](./docs/cli.md#compare-a-pack-on-holdout-tasks) can start or resume a comparison of [two or four configurations](./docs/cli.md#what-each-comparison-runs) in isolated sessions. Review the budget and type `yes` before starting. Each pack ID can use a holdout at most three times across all versions. The offline [`ievolve eval report`](./docs/cli.md#read-a-comparison-report) command evaluates pack behavior and benefit separately on native tasks. It cannot approve or activate a pack.
>
> **Pack approval** · Once the latest report verifies behavior, use [`ievolve pack approve`](./docs/cli.md#approve-and-confirm-a-pack) to review the changes and each check command in the terminal. Acknowledge any unproven benefit before starting a trial in this project. The pack can apply to new tasks immediately. After it matches three distinct tasks, use `ievolve pack confirm` to make it active. Approval covers the exact version, content and report. A changed report requires fresh approval.

> **Pack decisions** · Type [`/packs`](./docs/cli.md#manage-pack-versions-and-review-decisions) to see the project's selections or `/packs history <id>` to review past decisions. Use the CLI to reject an unapproved version, disable a pack or roll back to the previous valid approval. Rollback keeps running tasks on their pinned versions. If no earlier approval qualifies, new tasks skip that pack. Use [`/packs stats <id>`](./docs/cli.md#inspect-pack-usage) to inspect triggers, findings and overhead. Flag an incorrect trigger with `/packs wrong <id> <number>`. [Automatic suspension](./docs/cli.md#automatic-suspension-and-retirement) protects the project from repeated misfires, a confirmed pack-caused failure or loss of source evidence. You decide when to retire an unused pack.

[Session history](./docs/cli.md#recovery-history) expires after 30 days of inactivity. Existing history gets a full retention window on upgrade.

[Install the kernel and run your first task](./docs/getting-started.md) · [Build a Windows CLI ZIP](./docs/cli.md#build-a-windows-cli-archive) · [CLI guide](./docs/cli.md) · [Desktop app setup](./ievolve-app/README.md) · [Watch a desktop fix](./docs/experiments/desktop-acceptance.md)

### In the terminal

Run `ievolve` in a project. The first time, it [asks for a model and access](./docs/cli.md#set-up-in-the-interface). The commands work like those of Claude Code and Codex.

| Command | Result |
| --- | --- |
| `ievolve "Fix the empty cart"` | Open the interface and send the first message. Type `/help` there for all commands and keys. |
| `ievolve -c` | Continue the latest session. `ievolve resume` lists earlier ones. |
| `ievolve exec "Explain the cart"` | Print only the answer, for scripts and pipes. |
| `ievolve review` | Review the Git changes without editing. |

Scripts with [earlier forms](./docs/cli.md#earlier-forms) such as `ievolve run --json` keep working.

### Four core capabilities

| Capability | How it helps |
| --- | --- |
| **Long-term memory** | iEvolve recalls relevant project decisions, your preferences, and the evidence behind them. You can pick up where you left off. |
| **Self-reflection** | It compares what it expected with what happened, then checks its assumptions against test results and your feedback. |
| **Continuous learning** | It turns a successful fix into a reusable capability pack: the steps to follow, when to apply them, and which checks to run. Each new example helps it learn when to use the pack and when to skip it. |
| **Self-evolution** | It compares a proposed capability pack with the current approach on unfamiliar tasks. You can see whether the benefit is proven, approve a trial and decide whether to keep the pack active. |

### One correction, two sessions

Try the [offline order example](./docs/cli.md#try-the-order-event-example). You ask iEvolve to add a field to an `OrderCreated` event. Tests for the current reader pass, but one question comes up in review.

> Can the oldest client we still support read the new message?

**In the first session**, the old client rejects the new field at the top level. Moving it into the extension object lets the current client read the field while the old client keeps reading the same order ID.

**Between sessions**, with learning enabled, iEvolve can propose checking the oldest supported reader whenever a public message format changes. You can test the proposal on separate tasks, including changes to internal logs. Review the results before approving a trial. Four tasks can verify behavior, but the benefit remains unproven.

**In the next session**, an approved pack can require a historical sample before editing another event and run the old reader before finishing. In the [recorded experiment](./docs/experiments/order-events.md), a permission violation blocked approval. Benefit remains unproven.

### Local-first, under your control

- **Memory** stays with the project on your device. You can inspect, correct, or delete what iEvolve remembers.
- **Learning** is optional. With it turned off, iEvolve can still plan tasks, use authorized tools, and verify its work.
- **Capability packs** can [supply guidance, require evidence, run extra checks or limit retries](./docs/cli.md#what-a-matching-pack-can-do). You can see what changed, why it changed, and which tests supported the change.

### How we measure progress

With the same model and tool budget, can iEvolve handle a related task in a fresh session with **fewer corrections**, **no new regressions**, and **no unnecessary checks** on unrelated work?

[简体中文](./README.zh-CN.md)
