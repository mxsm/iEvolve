# AGENTS.md

This file provides guidance to coding agents when working with code in this repository. `CLAUDE.md` imports it, so make changes here.

## Project status

iEvolve is a local-first agent harness. It runs tasks with its own execution kernel or hands them to DSH, Codex or Pi. It verifies the result in either case.

The `ievolve` CLI and terminal interface under `crates/` run sessions with OpenAI or a local Ollama model, edit files, run approved local commands with the user’s file and network access and verify changes. The kernel supports subagents, personal hooks and read-only review. Update `docs/cli.md` with every behavior change. #332 tracks the desktop integration.

Project memory supports confirmed requirements, recall and user review. Optional background learning can propose memory changes and practice a proposed pack on disposable copies. Learning starts off. Pack activation requires independent evaluation and interactive user approval. The runtime monitors active packs and can suspend them. Claude Code is deferred. `docs/experiments` holds the trial results.

The desktop app in `ievolve-app` uses the runtime for recent projects, native conversations, live approvals and session history. Examples are available during development only. Production builds reject sample modules. The runtime defines the data types in `crates/runtime/src/desktop`. Follow `ievolve-app/README.md` for setup and TypeScript generation.

## Commands

Run everything from the repository root.

```sh
cargo test --workspace
cargo test -p ievolve-app only_granted_commands_run   # single test
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
cargo xtask check-deps
cargo deny check
cargo run -p ievolve-cli -- --version

cargo build -p ievolve-process   # needed by the live tests
# Windows, after setting the tool roots in docs/cli.md#run-commands-locally
cargo test -p ievolve-commands --lib windows:: -- --include-ignored --test-threads=3
cargo test -p ievolve-runtime --lib verification::dual:: -- --ignored --test-threads=2
# Linux
cargo test -p ievolve-commands -p ievolve-runtime --lib -- --include-ignored --skip offline_cart_question --skip selected_registry --skip docker

npm ci --prefix ievolve-app/ui
npm --prefix ievolve-app/ui run typecheck
npm --prefix ievolve-app/ui test
npm --prefix ievolve-app/ui run test:desktop
npm --prefix ievolve-app/ui run test:4k              # optional Edge review at 100% and 200%
npm --prefix ievolve-app/ui run test:session-switch  # optional, run without concurrent builds
npm --prefix ievolve-app/ui test -- src/app/TitleBar.test.tsx -t "keyboard"   # single test

npm --prefix ievolve-app/ui exec -- tauri dev
npm --prefix ievolve-app/ui exec -- tauri build
npm --prefix ievolve-app/ui run test:packaged
```

- The Rust commands do not need the UI to be built first.
- Run the platform-specific live tests after changing `commands`, `process` or `runtime`. Windows tests use Windows PowerShell and the process helper. The last Rust command needs GCC and Python 3 on Linux. Use trusted fixtures only. Temporary working directories do not restrict file or network access. Set `IEVOLVE_TEST_RUST_TOOLCHAIN` to the Linux path of an installed Rust toolchain. The skipped tests need Ollama, the npm registry or a Docker image.
- Start the Tauri CLI with `exec` as shown. `npm run tauri` runs inside `ui/` and cannot find `tauri.conf.json` in the parent folder.
- Install cargo-deny with `cargo install cargo-deny --version 0.22.3 --locked`. Rustup reads the toolchain pin from `rust-toolchain.toml`.
- CI (`.github/workflows/ci.yml`) runs the workspace checks on Windows and Linux. The 4K and first-switch reviews are local checks. The Windows job also builds the app without the installer, and the Linux job runs the local command tests. On Linux, pass `--exclude ievolve-app` after `--workspace` for tests and Clippy. Only Windows builds the desktop app.

## Desktop app architecture

The Rust shell (`ievolve-app/src`) owns the windows, startup and access to the runtime. The React UI (`ievolve-app/ui/src`) renders every page. Keep project work off the UI thread. Only the main window can read project data or invoke general actions. The approval and tray windows can fetch the current approval and answer via `approve`. Never accept approval text, commands or paths from a webview as authority.

**Windows and permissions.** The desktop app defines four windows in `tauri.conf.json`:

- `main`: main application window.
- `splash`: startup screen.
- `approval`: approval dialog.
- `tray`: tray panel.

All four are created through `main_window.rs` so they share the navigation, new-window, and permission handlers. Each window has a capability file under `capabilities/` with its matching label. Permissions are granted by window label. Adding a command the UI can call takes four edits:

1. The function in `commands.rs`.
2. `generate_handler!` in `main.rs`.
3. The command list in `build.rs`. This list is what makes Tauri check permissions on the app's own commands. Without it, every window could call all of them.
4. `allow-<command-name>` in `capabilities/<window>.json` for each window that needs it.

A new capability file also has to be listed under `app.security.capabilities` in `tauri.conf.json`. The test `only_granted_commands_run` in `main.rs` calls commands through the real permission files. Extend it when you add one.

**Startup.** The main window starts hidden and appears when the UI calls `ui_ready`, or after 8 seconds regardless. A second launch brings the existing window to the front.

**Creating windows.** Commands that build a window must be `async`. Doing it in a sync command can deadlock on Windows.

**Boundaries set in #6 and #7:**

- Only `ievolve-app/src` uses `tauri`, and only `ui/src/platform` imports `@tauri-apps/api`. `ui/src/boundaries.test.ts` checks the second.
- Pages get their data through one typed interface and never import sample data directly, so the kernel can replace it later.

**No network.** The webview cannot reach the network at all. `browser_args` in `main_window.rs` turns off name lookup and proxies, because refusing a navigation in `on_navigation` is too late: WebView2 has already sent the request. Keep both.

**Untrusted text.** The UI will show model output. Render it as React nodes, never as HTML. The content security policy allows only bundled files, so fonts, images, and scripts cannot come from a URL or a `data:` URL. The dev server does not apply the policy, so check it in a packaged build.

**Styling.** Colors come from the variables in `styles/tokens.css`, which defines the dark and light themes. Orange (`--sun`) is reserved for the selected item, sending, and things waiting for the user. Status always has its own shape as well as a color.

## Conventions

- The desktop app is at the repository root as `ievolve-app`. Kernel crates go in `crates/<name>` as package `ievolve-<name>`. Only `runtime` reads configuration and assembles implementations. Keep `core` limited to types and interfaces without file or network I/O. Check workspace dependency rules in `xtask/src/main.rs`.
- Workspace lints deny `unsafe` code, `unwrap()`, and `expect()`, in tests too.
- Desktop UI text uses bundled Simplified Chinese and English translations in `ievolve-app/ui/src/i18n`. Keep user text, code, paths and raw output unchanged. Code comments, issues, pull requests, and commit messages are in English.
- `README.md` and `README.zh-CN.md` have the same structure. Change both together.
- Work goes from an issue to a branch (`feat/…`, `docs/…`) to a squash-merged pull request. The PR title becomes the commit subject: a plain imperative sentence with no `feat:` prefix.
- Issue titles start with `[Bug]`, `[Enhancement]`, `[Docs]`, `[Question]`, or `[Feature]`, and use the matching label and the sections from `.github/ISSUE_TEMPLATE`.
- PRs follow `.github/pull_request_template.md`. For memory or learning changes, the Verification section also covers what persisted across sessions and how project isolation was checked.
- `Cargo.lock` and `package-lock.json` are committed. npm versions are pinned exactly (`ui/.npmrc`).
