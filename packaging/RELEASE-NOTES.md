# iEvolve CLI 0.1.0 for Windows x64

This local build includes the native execution kernel, terminal interface, project memory, process companion and the native offline Windows sandbox. See [installation and verification](INSTALL.md) before running it. Use `ievolve exec` for a scripted task and `ievolve exec resume` for a follow-up.

Learning is compiled in and disabled by default. A saved pack draft cannot run in ordinary tasks. Only the user can approve an eligible version interactively. Unproven benefit remains marked as such.

## Verification limits

**Local model repair of real defects remains unverified.** The release checks used an OpenAI model for the independent repair exercise.

The [order example](https://github.com/mxsm/iEvolve/blob/main/docs/experiments/order-events.md) now replays all six stages through rollback. One earlier comparison lacked a required result. Another violated the effect policy. A fresh comparison verified behavior. Benefit remains unproven. The operator approved a trial only in the demonstration project.

The external agent checks ran the pinned DSH, Codex and Pi programs with controlled model responses. Current provider availability and authenticated desktop handoff remain unverified.

The full [release record](https://github.com/mxsm/iEvolve/blob/main/docs/experiments/first-release.md) lists all 21 outcomes. Publication remains on hold. This unsigned CLI archive contains no desktop installer.
