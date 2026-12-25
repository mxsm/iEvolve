# AGENTS.md

This file provides guidance to coding agents when working with code in this repository. `CLAUDE.md` imports it, so make changes here.

## Project status

iEvolve is a local-first agent harness, the same kind of tool as Claude Code or Codex. It is meant to run tasks with its own execution kernel or hand them to Codex, Claude Code, Pi, or DSH, and to verify the result itself either way.

The project is in the design and MVP planning stage. The READMEs describe intended behavior. There is no kernel, CLI, or memory store in this repository.

The only code is an early draft of the desktop app in `ievolve-app`. Its first phase builds every page with sample data, tracked in #5 with one issue per step (#6–#14).

That draft is not on `main` yet. If `ievolve-app/` is missing from your checkout, the commands and architecture below do not apply yet.

**The draft targets a Tauri 3 alpha, but the decision is to use the latest stable Tauri 2 (#6).** Port it before building on it, and check Tauri APIs against the 2.x docs.

## Commands

Run everything from the repository root.

```sh
cargo test -p ievolve-app
cargo test -p ievolve-app startup::tests::shows_only_once   # single test
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check

npm ci --prefix ievolve-app/ui
npm --prefix ievolve-app/ui run typecheck
npm --prefix ievolve-app/ui run build
npm --prefix ievolve-app/ui test
npm --prefix ievolve-app/ui test -- src/path/to/file.test.ts -t "test name"   # single test

npm --prefix ievolve-app/ui exec -- tauri dev
npm --prefix ievolve-app/ui exec -- tauri build
```

- `typecheck`, `build`, `test`, and the `tauri` commands cannot succeed yet. The UI has no `tsconfig.json`, Vite config, HTML entry pages, or tests.
- The Rust commands do not need the UI to be built first.
- Start the Tauri CLI with `exec` as shown. `npm run tauri` runs inside `ui/` and cannot find `tauri.conf.json` in the parent folder.
- There is no CI, so run the checks locally.

## Desktop app architecture

The app has two halves. The Rust shell (`ievolve-app/src`) owns the windows, startup, and tray. The React UI (`ievolve-app/ui/src`) renders every page. In this phase all page data is sample data inside the UI, and the shell has no command that touches files, tools, or the network.

**Windows and permissions.** There are four windows: `main`, `splash`, `approval`, and `tray`. Their labels are defined in `windows.rs`, and permissions are granted by label. Each window loads its own HTML page. Adding a command the UI can call takes four edits:

1. The function in `commands.rs`.
2. `generate_handler!` in `main.rs`.
3. The command list in `build.rs`. This list is what makes Tauri check permissions on the app's own commands. Without it, every window could call all of them.
4. `allow-<command-name>` in `capabilities/<window>.json` for each window that needs it.

A new capability file also has to be listed under `app.security.capabilities` in `tauri.conf.json`.

**Startup.** The main window starts hidden. `startup.rs` shows it once the UI has reported `ui_ready` and the animation has reported `splash_finished`, in either order, or after 8 seconds regardless. Closing the main window hides it to the tray. A second launch brings the existing window to the front.

**Creating windows.** Commands that build a window must be `async`. Doing it in a sync command can deadlock on Windows.

**UI data.** `ui/src/domain/types.ts` is the draft contract with the future kernel. `ui/src/backend/mock/` holds sample data in those types. Pages are to use one typed interface, so the kernel can replace the samples without rewriting them (#5, #7).

**Boundaries set in #6 and #7:**

- Only `ievolve-app/src` uses `tauri`, and only `ui/src/platform` (not created yet) imports `@tauri-apps/api`.
- Pages never import sample data or the Tauri API directly.

**Untrusted text.** The UI will show model output. Render it as React nodes, as `Rich` in `components/ui.tsx` does, never as HTML. The content security policy allows only bundled files, so fonts, images, and scripts cannot come from a URL. The dev server does not apply the policy, so check it in a packaged build.

**Styling.** Colors come from the variables in `styles/tokens.css`, which defines the dark and light themes. Orange (`--sun`) is reserved for the selected item, sending, and things waiting for the user. Status always has its own shape as well as a color (see `Mark`).

## Conventions

- The desktop app is at the repository root as `ievolve-app`. Other crates will go in `crates/<name>` as package `ievolve-<name>`. The one that assembles them is planned as `runtime`, because `app` would clash with the desktop app's name.
- Workspace lints deny `unsafe` code, `unwrap()`, and `expect()`, in tests too.
- UI text is Simplified Chinese. Code comments, issues, pull requests, and commit messages are in English.
- `README.md` and `README.zh-CN.md` have the same structure. Change both together.
- Work goes from an issue to a branch (`feat/…`, `docs/…`) to a squash-merged pull request. The PR title becomes the commit subject: a plain imperative sentence with no `feat:` prefix.
- Issue titles start with `[Bug]`, `[Enhancement]`, `[Docs]`, `[Question]`, or `[Feature]`, and use the matching label and the sections from `.github/ISSUE_TEMPLATE`.
- PRs follow `.github/pull_request_template.md`. For memory or learning changes, the Verification section also covers what persisted across sessions and how project isolation was checked.
- `Cargo.lock` and `package-lock.json` are committed. npm versions are pinned exactly (`ui/.npmrc`).
