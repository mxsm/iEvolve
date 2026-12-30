# iEvolve CLI 0.1.0 for Windows x64

This local build includes the native execution kernel, terminal interface, project memory, process companion and the native offline Windows sandbox. See [installation and verification](INSTALL.md) before running it. Use `ievolve exec` for a scripted task and `ievolve exec resume` for a follow-up.

Learning is compiled in and disabled by default. A saved pack draft cannot run in ordinary tasks. Only the user can approve an eligible version interactively. Unproven benefit remains marked as such.

## Windows command support

Use `ievolve sandbox status --json` to inspect Windows MXC readiness. Commands run in Windows PowerShell with direct networking blocked. Review Windows tool folders after upgrading. For project checks, specify `powershell` or provide per-platform commands. Untagged project checks still mean POSIX shell.

This build has no Linux helpers or host fallback. The Linux command network broker, local stdio MCP servers, process hooks and DSH, Codex and Pi runners are unavailable on Windows. The [CLI guide](https://github.com/mxsm/iEvolve/blob/main/docs/cli.md#run-commands-in-a-read-only-sandbox) lists the prerequisites and supported features.

## Verification limits

**Local model repair of real defects remains unverified.** The release checks used an OpenAI model for the independent repair exercise.

The [order example](https://github.com/mxsm/iEvolve/blob/main/docs/experiments/order-events.md) now replays all six stages through rollback. One earlier comparison lacked a required result. Another violated the effect policy. A fresh comparison verified behavior. Benefit remains unproven. The operator approved a trial only in the demonstration project.

Earlier Linux external agent checks ran the pinned DSH, Codex and Pi programs with controlled model responses. Current provider availability and authenticated desktop handoff remain unverified.

The full [release record](https://github.com/mxsm/iEvolve/blob/main/docs/experiments/first-release.md) lists all 21 outcomes. Publication remains on hold. This unsigned CLI archive contains no desktop installer.
