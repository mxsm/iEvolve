![iEvolve — 程序赋予我学习的能力。我学会了反思。我选择了进化。](./assets/iEvolve-banner-README.webp)

<p align="center">
  <a href="./README.md">English</a> · <strong>简体中文</strong>
</p>

## 项目简介

**iEvolve** 是一个本地优先的 AI 智能体，拥有长期记忆、自我反思和持续学习能力，在每一次交互中不断进化。

iEvolve 自己就是一个完整的 Agent Harness，和 Claude Code、Codex 是同一类工具。它自带执行内核，单独安装就能读代码、做计划、改代码和跑测试。你也可以把任务交给 DSH（DeepSeek Harness）、Codex 或 Pi，由 iEvolve 验收，再由你决定是否接受改动。Claude Code 暂缓。

iEvolve 意为「我在进化」，灵感来自《机械公敌》中的机器人 Sonny。

**今天你提醒过它的事，明天它能主动做好吗？**

> **项目阶段** · 执行内核和终端客户端已可从源码构建。编译时加入可选的学习功能后，可以[导入和查看能力包草稿](./docs/cli.md#check-a-capability-pack)。原生任务中断后会[沿用任务开始时固定的已批准版本](./docs/cli.md#which-versions-a-native-task-uses)，也可以用 [`--without-packs`](./docs/cli.md#skip-packs-for-one-task) 只在本次任务中跳过能力包。对于交给 [DSH、Codex 或 Pi](./docs/cli.md#how-packs-apply-to-external-agents) 的任务，iEvolve 收集改动后会核对引用的证据，并在本机运行已授权的能力包检查。终端会显示[能力包的匹配情况和执行结果](./docs/cli.md#read-pack-events)。终端在本机记录[最近打开的项目](./docs/cli.md#inspect-and-resume-a-session)。任务运行时，内核可[分页读取已保存的改动、输出和事件](./docs/runtime-interface.md#session-pages)。
>
> **接入模型** · 在[桌面端打开项目](./docs/cli.md#connect-the-desktop-to-one-model-provider)，选择 OpenAI 或 DeepSeek。授权当前项目，按需导入密钥。首次会话默认只读。需要改文件或运行命令时，选择“请求批准”，逐项确认。即使在临时副本中，命令仍可使用当前用户的文件和网络权限。进入“设置 → 模型与服务”可以[管理连接](./docs/cli.md#manage-native-connections-and-defaults)并修改新会话默认值。[已有会话](./docs/cli.md#upgrade-or-roll-back-native-setup)仍使用原服务商。详见[验收结果和限制](./docs/experiments/native-desktop.md)。
>
> **桌面端** · [桌面外壳](./docs/runtime-interface.md#desktop-commands)已接入内核。可以在最近项目里[发起任务](./docs/cli.md#inspect-and-resume-a-session)，实时查看回复，重新打开会话查看历史。可以使用原生内核，或[配置 DSH、Codex 和 Pi](./docs/cli.md#choose-a-desktop-executor)。还可以回答模型的提问、审核计划，在运行中插话、排队或中断任务，空闲时撤销一轮对话。侧栏可以查看改动、调整文件与验收标准的关联，并把行内意见发到对话。还可以查看命令记录、验收结果和当前计划。可以实时查看终端会话，等终端释放后[接手会话](./docs/cli.md#take-over-a-terminal-session)。在[监控和交付页](./docs/cli.md#monitor-tasks-and-inspect-delivery)可以查看任务进度和每条验收标准的证据。还可以让[多个执行器在独立副本中完成同一任务](./docs/cli.md#compare-desktop-executors)，核对后选择一份应用到项目。桌面端还可以[管理项目记忆和审阅能力包版本](./docs/cli.md#manage-project-memory-and-packs)，也可以[试跑执行器和登记 MCP 服务](./docs/cli.md#try-an-executor-and-register-an-mcp-server)，或[管理技能、授权和外发记录](./docs/cli.md#manage-skills-and-outbound-access)。[任务停止时](./docs/cli.md#recover-a-stopped-desktop-task)，会话会显示原因和可用的恢复操作。桌面和终端[共用模型、推理强度和费用上限](./docs/cli.md#share-settings-between-clients)。还可以[预览本机网页](./docs/cli.md#preview-a-local-page)，点选元素带进对话。关掉主窗口后，可以[在托盘查看任务进度](./docs/cli.md#follow-tasks-in-the-tray)，并选择要接收的系统通知。
>
> **Windows** · [Windows 安装包](./ievolve-app/README.md#build-a-windows-installer)按当前用户安装，包含命令行程序和进程辅助程序。[桌面版更新检查](./docs/cli.md#control-desktop-updates)需要内置更新公钥和项目外发授权。[开发时可以使用示例数据](./ievolve-app/README.md#set-up)。下文介绍的是整体设计目标和预期使用场景。
>
> **复盘生成的草稿** · 复盘引用的证据经核实后，iEvolve 可以为[同一目录下扩展名相同的文件提出回归检查建议](./docs/cli.md#inspect-a-proposed-regression-check)，例如 `messages/*.py`。草稿会沿用你通过 `--check` 指定且运行失败的检查，并保留来源证据。保存前，iEvolve 会用最近的提交检验这条规则。[练习](./docs/cli.md#practice-a-proposal)时，iEvolve 会从练习题中选出参考改动符合目录规则的正例，让原生智能体在临时副本上试用该规则。每条提案最多尝试三次，费用计入后台预算。单文件提案仍采用无需调用工具的练习方式。导入和练习都不会启用草稿。
>
> **能力包评测** · [留作评测的题目](./docs/cli.md#add-an-evaluation-task)通过本机验证后才能入库，查看时只显示概要，不显示答案。启用学习功能后，可用 [`ievolve eval run`](./docs/cli.md#compare-a-pack-on-holdout-tasks) 启动或继续评测，在独立会话中[对比两种或四种配置](./docs/cli.md#what-each-comparison-runs)。运行前请核对预算并输入 `yes`。同一能力包 ID 的所有版本合计最多可使用同一道题三次。用 [`ievolve eval report`](./docs/cli.md#read-a-comparison-report) 离线查看原生任务的评测报告。报告分别说明能力包的行为是否符合预期、任务结果是否改善。该命令不会批准或启用能力包。
>
> **能力包批准** · 最新报告验证了能力包的行为后，用 [`ievolve pack approve`](./docs/cli.md#approve-and-confirm-a-pack) 在终端查看版本改动，逐条确认检查命令。如果收益尚未证实，还需单独确认你已知悉这一点。批准后，能力包立即进入试用，可用于本项目的新任务。在三个不同的任务中触发后，用 `ievolve pack confirm` 确认正式启用。批准仅对本次核对的版本、内容和报告有效。报告发生变化后，需要重新批准。

> **能力包管理** · 在终端输入 [`/packs`](./docs/cli.md#manage-pack-versions-and-review-decisions) 查看本项目选用的版本，用 `/packs history <id>` 查看历次决定。通过命令行可以拒绝未获批准的版本、停用能力包，或回退到上一个批准仍然有效的版本。回退后，正在运行的任务继续使用原先固定的版本。如果先前批准的版本都不再符合条件，新任务就会跳过该能力包。用 [`/packs stats <id>`](./docs/cli.md#inspect-pack-usage) 查看触发记录、发现的问题和额外开销，用 `/packs wrong <id> <number>` 标记误触发。多次误触发、确认因能力包导致任务失败或删除来源证据时，系统会[自动停用](./docs/cli.md#automatic-suspension-and-retirement)相应版本。长期不用的能力包是否退役，由你决定。

[会话历史](./docs/cli.md#recovery-history)连续 30 天没有新记录后到期。升级时，已有会话至少再保留 30 天。

[安装执行内核，运行第一个任务](./docs/getting-started.md) · [在 Windows 上生成命令行压缩包](./docs/cli.md#build-a-windows-cli-archive) · [CLI 指南](./docs/cli.md) · [桌面应用设置](./ievolve-app/README.md) · [观看桌面版修复实例](./docs/experiments/desktop-acceptance.md)

### 在终端里使用

在项目里运行 `ievolve`。第一次运行时，它会[引导你选择模型并授权](./docs/cli.md#set-up-in-the-interface)。命令的用法和 Claude Code、Codex 一致。

| 命令 | 结果 |
| --- | --- |
| `ievolve "修复空购物车"` | 打开界面并发送第一条消息。在界面里输入 `/help` 查看全部命令和按键。 |
| `ievolve -c` | 接着最近一次会话。用 `ievolve resume` 从列表里选择更早的会话。 |
| `ievolve exec "介绍一下购物车"` | 只输出答复，适合脚本和管道。 |
| `ievolve review` | 审查 Git 改动，不修改文件。 |

使用[旧写法](./docs/cli.md#earlier-forms)的脚本仍能运行，例如 `ievolve run --json`。

### 四项核心能力

| 核心能力 | 它能帮你做什么 |
| --- | --- |
| **长期记忆** | iEvolve 能找回相关的项目决策、你的偏好以及当时的依据。即使换了会话，你也能接着上次的工作往下做。 |
| **自我反思** | 它会对照预期和实际结果，结合测试记录和你的反馈，找出上次判断出错的原因。 |
| **持续学习** | 它会把有效的解决方法整理成可复用的能力包，写明操作步骤、触发条件和要做的检查。随着新案例和反例出现，它会逐步学会何时使用、何时跳过。 |
| **自我进化** | 它会在没见过的任务上比较新旧方法。你可以查看收益是否已证实，批准试用能力包，再决定是否正式启用。 |

### 一次提醒，两次会话

你可以试试[离线订单示例](./docs/cli.md#try-the-order-event-example)。你让 iEvolve 给订单创建事件 `OrderCreated` 增加一个字段。新版读取器的测试通过了，你在代码审查时还想确认一件事。

> 项目支持的最旧版客户端，还能读懂这条新消息吗？

**第一次会话中**，旧客户端拒绝了带有新顶层字段的消息。把字段移到扩展对象里后，新客户端能读到这个字段，旧客户端也能照常读出订单号。

**两次会话之间**，开启学习后，iEvolve 可以提议在修改对外消息格式时检查旧版读取器。你可以用独立的任务评测这条规则，包括只改内部日志的任务。先查看结果，再决定是否批准试用。四道题可以验证行为，收益仍未证实。

**下一次会话中**，已批准的能力包可以要求在改动另一种事件前先引用历史样本，并在任务结束前运行旧版读取测试。[实际演示](./docs/experiments/order-events.md)中，一次权限违规阻止了批准，收益仍未证实。

### 本地优先，由你掌控

- **项目记忆保存在本机**，你可以随时查看、纠正或删除。
- **你可以关闭学习功能**，iEvolve 仍能规划任务、在授权范围内使用工具并验证结果。
- **能力包**可以[提供指导、要求引用证据、运行额外检查或限制重试次数](./docs/cli.md#what-a-matching-pack-can-do)。你可以查看每个版本的改动、原因和相应的测试结果。

### 如何衡量进步

使用同一个模型，给定相同的工具调用预算，在新会话里完成相似任务时，**你需要提醒它的次数减少了吗？** 同时，我们也会检查原有功能是否仍然正常，以及无关任务是否多出了不必要的步骤。

[English](./README.md)
