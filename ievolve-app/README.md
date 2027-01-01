# iEvolve desktop app

A Tauri 2 shell in Rust (`src/`) with a React and TypeScript UI (`ui/`). The shell embeds the runtime through [four scoped commands](../docs/runtime-interface.md#desktop-commands).

## Connect a native project

1. Start a packaged build or [use the runtime during development](#set-up). Select **Open a folder** and use the system picker. You can draft a read-only chat before connecting a model or skip setup to inspect settings.
2. Choose **OpenAI** or **DeepSeek**. Check the project and destination before allowing access. If a key is missing, approve the separate import and select a text file containing just that provider's API key. The host checks the key without sending project data.
3. Review the model, permissions and preview. Send a read-only question when ready. First connection sets the starting model for new chats across projects. Even read-only requests can send project content and incur charges.
4. Choose **Ask for approval** next to **+** to [review access](../docs/cli.md#connect-the-desktop-to-one-model-provider). You can stay read-only or separately confirm **Review edits only**. Each text change requires a new decision. Those chats keep commands disabled after you enable local execution elsewhere. For new chats, review the project and local access warning before enabling commands. Windows uses Windows PowerShell. Commands can access other files and the network as your account. External workers require Linux.

Open **Settings → Models and services** to connect the other provider, test or replace a key, set defaults and inspect the spending limit. Adding a connection here preserves the default model. **Revoke project access** affects this project only. **Remove key** affects all projects of this user that use the provider. A failed replacement keeps the old key.

The new chat menu sets model and effort for one draft. In an existing native chat, select the model in the message box to adjust effort or choose another model from the same provider. Wait for the current task and its queue to finish. Your next message saves the choice for this chat. For a stopped chat, check the original permission and key before retrying. See [connection states](../docs/cli.md#connect-the-desktop-to-one-model-provider) and [migration, recovery and rollback](../docs/cli.md#upgrade-or-roll-back-native-setup).

## Work in a session

The [executor menu](../docs/cli.md#choose-a-desktop-executor) lists the native kernel and three optional workers. Unavailable choices explain which prerequisite is missing. Review a plan and its actions separately. Press Ctrl+Enter to approve the displayed request and Esc to deny it. Model questions have a separate answer field. Use Enter to steer, Tab to queue and Esc to stop.

The sidebar opens saved conversations with their queues. Type `/undo N` at an idle checkpoint to rewind. Open the side panel to review changes, adjust requirement links and send comments on added or removed lines. Use Terminal for read-only command history, Checks for individual results and the overall verdict, and Plan for the proposal or saved steps. A session controlled by the terminal updates in read-only mode. When the terminal exits, [take over the session](../docs/cli.md#take-over-a-terminal-session) and review any uncertain operation before continuing. If a task stops, [review the error card](../docs/cli.md#recover-a-stopped-desktop-task) before taking another action. Removing a recent entry leaves the project and history intact.

Use [Monitor and Delivery](../docs/cli.md#monitor-tasks-and-inspect-delivery) to follow verification across recent projects and inspect a task's recorded evidence. [Compare results](../docs/cli.md#compare-desktop-executors) runs configured external workers against shared requirements. Each launch and publication needs a separate decision. Open [Project memory](../docs/cli.md#manage-project-memory-and-packs) to inspect a confirmed requirement and its source session, review suggestions and conflicts, or examine independent results and trial counts for a capability pack. Pack decisions need a build with the optional `learning` feature. Pages without runtime support stay hidden. Display language, appearance and startup preferences are stored locally.

Development is only tested on Windows 11.

## Set up

Install these first:

- [Rust](https://rustup.rs) 1.96 or later. The workspace pins 1.99.1 for development and CI.
- Visual Studio Build Tools with the "Desktop development with C++" workload.
- [Node.js](https://nodejs.org) 24.

Windows 11 already includes the WebView2 runtime. The desktop tests use the installed Microsoft Edge browser.

Run every command in this guide from the repository root.

```sh
npm ci --prefix ievolve-app/ui
npm --prefix ievolve-app/ui exec -- tauri dev
```

The first start compiles all Rust dependencies and takes a few minutes. UI changes appear without a restart. Rust changes restart the app.

Development uses examples by default. To use real projects, run the following in a dedicated PowerShell session instead of the development command above.

```powershell
$env:VITE_IEVOLVE_DATA = 'runtime'
npm --prefix ievolve-app/ui exec -- tauri dev
```

The production build always uses the runtime and rejects sample modules. Navigation can open a recorded review, a verification report or an access prompt. A scene parameter cannot load sample data. Tauri builds enable the Cargo feature `learning`. The setting remains off by default.

## Build a Windows installer

With the build tools above and WebView2 already installed, build an x64 NSIS installer locally. Run the command from the repository root.

```sh
npm --prefix ievolve-app/ui exec -- tauri build -- --locked
```

Run the setup program under `target/release/bundle/nsis`. Use an empty directory. The default is `%LOCALAPPDATA%\iEvolve` for the current user. The bundle includes the desktop app, [the CLI](../docs/cli.md#use-the-installed-windows-command), the Windows process host and the license. Packaging checks both clients for local command support. The updater no longer expects separate scripts. When replacing a version whose updater requires old helper files, use the full installer. The new uninstaller leaves files it did not install alone, including files with former helper names. No administrator access or system runtime installation is requested. The installer is for local testing until signed distribution is available.

Quit the app from the tray and close any installed CLI sessions before removing it under **Settings → Apps → Installed apps**. Leave the data-removal box unchecked to keep the desktop cache. Removing that cache does not erase projects, shared history, memories, packs or credentials. Silent uninstall keeps the cache.

Run `node --test ievolve-app/packaging/tools.test.mjs` for payload checks. On a Windows machine with Windows PowerShell, `npm --prefix ievolve-app/ui run test:installer` builds a separately identified app, rejects a nonempty target, installs in a temporary directory, checks installed files, checks command configuration and the packaged desktop suite, and uninstalls that copy. It checks preservation of a separate profile and an unrelated file. This is a same-machine test. Clean Windows setup still needs separate verification.

### Exercise signed updates locally

With the Windows SDK signing tools and PowerShell 7 installed, run `npm --prefix ievolve-app/ui run test:installer -- --signed`. This adds a second isolated build, creates a disposable code-signing certificate and a separate temporary Tauri key, signs a test installer and exercises the native update worker. No certificate is installed in a trust store. The test checks altered input, a busy installation, continued operation of the previous CLI and replacement with the next test build. Test artifacts are never release inputs.

A distribution build needs a real Windows signing identity and the public part of a separate Tauri signing key in `IEVOLVE_UPDATE_PUBLIC_KEY` at compile time. Keep private signing material in encrypted CI secrets. The default build ships without a key. For an authorized production release, sign the installer with Authenticode first and stage it as `ievolve-setup.exe` in an empty directory. With the Tauri signing secret available only to that step, run `node ievolve-app/packaging/channel.mjs <staging-directory>`. The script requires a trusted Windows signature. It generates the signed descriptor `desktop-windows-x64.json`. The runtime expects these two assets on the latest GitHub release tagged `desktop-v<version>`. This repository does not publish them automatically.

The worker checks the staged image digest under a read lock before invoking NSIS. It checks every installed payload path, copies the managed files to temporary storage and restores them after an installer error. It leaves unrelated files and shared state alone. This covers a returned failure. A machine losing power or a disk becoming unwritable during restoration may still require manual repair.

## Tray and alerts

[Track desktop work](../docs/cli.md#follow-tasks-in-the-tray) from the tray when the main window is hidden. The host requests Windows alerts for approvals and task outcomes. The tray shows live controllers without access to project history. A replaced request loses its approval controls until you open the latest request. To adjust text size, motion or startup playback, open **Settings → Appearance & notifications**. Quitting with active work requires a native decision. Closing the main window leaves active work alone.

## Preview a local page

The session panel can [open a static project page](../docs/cli.md#preview-a-local-page) in a separate window. The [embedded trial](#reproduce-the-embedded-preview-trial) found that the child webview intercepted clicks on overlapping menus. The separate window has a fresh profile and no command grants. Rust requests the approved local page and renders only its text and structure. The packaged test checks denied commands, inactive resources, element selection and recovery after stopping the server.

## Display language

Open **Settings → General** and choose the system language, Simplified Chinese or English. English system locales select English. Other system locales fall back to Simplified Chinese. Explicit choices persist across restarts. The main window, approval prompt and tray use the selected language. User messages, edited content, code and logs keep their original text.

Add related translation keys to both catalogs in `ui/src/i18n/locales/`. Use `useT()` in React components and keep stable IDs for routes and actions. Supply complete phrases with named placeholders and use `count` for plurals. The app bundles both catalogs and never fetches translations.

## Update the desktop types

The runtime owns the [page data, actions and results](../crates/runtime/src/desktop/mod.rs). Both the sample client and the pages use [generated types](ui/src/domain/generated/index.ts). Keep translations in the UI. For a refusal, pass the code and its string parameters through to the view so a language change can update an open message.

After a contract change, run `cargo test -p ievolve-runtime --lib desktop_bindings`. When the generated types differ, the test fails and prints the path to a new temporary TypeScript file. Review it, copy it to `ievolve-app/ui/src/domain/generated/index.ts` and run the test and the UI type check again. The generator uses the test-only dependency `ts-rs` and never overwrites the checkout.

## Check your changes

CI runs the same checks on every pull request.

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
npm --prefix ievolve-app/ui run typecheck
npm --prefix ievolve-app/ui test
npm --prefix ievolve-app/ui run test:desktop
```

The Edge run starts its own local Vite server. It exercises both languages with the keyboard, captures 360 candidates and runs 492 accessibility scans. Open `ievolve-app/ui/test-results/screens/index.html` to inspect the candidates. See [desktop verification](VERIFICATION.md) for the screen list, review process and release checklist.

Run `npm --prefix ievolve-app/ui run test:4k` for a separate review at 3840×2160. It checks 100%, 150% and 200% scaling in both languages and themes, including the keyboard walkthrough at each scale. Open `ievolve-app/ui/test-results/4k/index.html` for 360 candidates and `ievolve-app/ui/test-results/4k/accessibility.json` for the 492 accessibility reports.

### Test the sidebar browser

The [sidebar browser](../docs/cli.md#browse-beside-a-conversation) uses a separate temporary Microsoft Edge profile. The main webview receives images and navigation metadata through a main-only command. It never loads the remote document, and its network and navigation rules remain in effect. The static local preview retains its separate window and permission model.

On Windows, set `IEVOLVE_TEST_BROWSER=1` when running `test:packaged` to exercise a loopback form, clicks, typing, history and draft retention with the installed Edge browser. Run `cargo test -p ievolve-app private_edge_profile -- --ignored` to verify a temporary Edge profile is removed after the pane closes.

### Reproduce the embedded preview trial

On Windows, run `cargo run --locked --release -p ievolve-app --example preview_trial --features preview-trial,learning`. The opt-in example enables Tauri's experimental child webviews for this trial. It has its own identifier, bundled menu fixture, two temporary profiles and a disposable loopback server. It does not load user projects. The handler behind the real command permissions returns an inert marker for any admitted call. The example uses the command list included by `build.rs` from `app-commands.in`.

The trial reports right-pane bounds at two sizes, focus in both directions, native hit testing where the main menu overlaps the child and every app command's dispatch result from the loopback page. A missing result invalidates the trial. A single failed observation rules out embedding. The trial does not grant a preview permission or ship a preview in the production application.

## Build the packaged app

```sh
npm --prefix ievolve-app/ui exec -- tauri build
```

The program is written to `target/release/ievolve-app.exe`, and an unsigned installer to `target/release/bundle/nsis/`.

To test only the executable, use `npm --prefix ievolve-app/ui exec -- tauri build --no-bundle -- --locked`. The [native verification report](../docs/experiments/native-desktop.md) lists the exact builds, offline provider tests, opt-in paid checks and packaged window coverage. For masked screenshots, point `IEVOLVE_TEST_NATIVE_SCREENSHOTS` at a new private directory before running the packaged check. Review the files before sharing them.

Set `IEVOLVE_TEST_UHD=1` for the packaged or installer check to exercise the same three scales on real WebView2 surfaces. This step emulates display metrics in the test window and restores them afterward. It verifies the pixels in memory even if screenshot output is off.

Close any running iEvolve instance, including the tray, and run this local Windows check against the release executable.

```sh
npm --prefix ievolve-app/ui run test:packaged
```

The checker uses a temporary WebView2 profile, a separate `IEVOLVE_HOME` for the child process and a loopback debugging port. It relaunches the app with the same profile to verify language persistence. It quits through the tray command, checks for leftover processes and cleans up its profile. CI builds the executable without an installer and skips this interactive check.

For a side-by-side test while another instance is open, first archive the regular executable. Build a separate copy with a distinct Tauri identifier, for example by passing `--no-bundle --config <json-file>` with `{"identifier":"io.github.mxsm.ievolve.verification"}` to `tauri build`. Copy that separate executable to `target/release/ievolve-verification.exe` and set `IEVOLVE_ISOLATED_BUILD=1` for the test process only. Renaming the regular executable alone does not isolate the instance.

Test anything related to security in the packaged app. `tauri dev` loads the pages from the Vite server, which does not apply the content security policy, and it leaves browser shortcuts such as F5 and F12 enabled.
