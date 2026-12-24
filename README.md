![iEvolve — I was programmed to learn. I learned to reflect. I chose to evolve.](./assets/iEvolve-banner-README.webp)

<p align="center">
  <strong>English</strong> · <a href="./README.zh-CN.md">简体中文</a>
</p>

## Overview

**iEvolve** is a local-first AI agent with persistent memory, self-reflection, continuous learning, and the ability to evolve with every interaction.

The name *iEvolve* reads as “I evolve” and takes inspiration from Sonny in *I, Robot*.

**If you correct your agent today, what will it do differently tomorrow?**

> **Project status** · iEvolve is in the design and MVP planning stage. The capabilities and examples below describe how we intend it to work.

### Four core capabilities

| Capability | How it helps |
| --- | --- |
| **Long-term memory** | iEvolve recalls relevant project decisions, your preferences, and the evidence behind them. You can pick up where you left off. |
| **Self-reflection** | It compares what it expected with what happened, then checks its assumptions against test results and your feedback. |
| **Continuous learning** | It turns a successful fix into a reusable skill. Each new example helps it learn when to use that skill and when to skip it. |
| **Self-evolution** | It compares a proposed skill with the current approach on unfamiliar tasks. With your approval, a better version becomes the default. You can roll it back. |

### One correction, two sessions

You ask iEvolve to add a field to an `OrderCreated` event. All tests pass, but one question comes up in review.

> Can the oldest client we still support read the new message?

**In the first session**, the old client rejects the message. iEvolve discovers that the tests used the latest code at both ends. It changes the sender to include the new field only for clients that support it. Once both versions pass, it saves the compatibility requirement and the regression test in the project’s local memory.

**Between sessions**, iEvolve proposes checking the oldest supported reader whenever a public message format changes. It tests this approach in an isolated workspace. The check catches a similar bug in another event and stays out of the way when only an internal log changes. You review the results and approve the skill.

**In the next session**, you ask for a new field on `OrderShipped`. Before editing the code, iEvolve checks the project's current support policy and prepares a compatibility test. This time, you don't have to ask.

### Local-first, under your control

- **Memory** stays with the project on your device. You can inspect, correct, or delete what iEvolve remembers.
- **Learning** is optional. With it turned off, iEvolve can still plan tasks, use authorized tools, and verify its work.
- **Skills** have a history. You can see what changed, why it changed, and which tests supported the change.

### How we measure progress

With the same model and tool budget, can iEvolve handle a related task in a fresh session with **fewer corrections**, **no new regressions**, and **no unnecessary checks** on unrelated work?

[简体中文](./README.zh-CN.md)
