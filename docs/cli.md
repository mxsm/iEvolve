# Ask a question about a project

Build the command with `cargo build -p ievolve-cli` from the repository root. Run the binary from the project directory. The interface [asks for everything it needs](#set-up-in-the-interface) the first time. For scripts, [save an OpenAI key](#sign-in-and-check-the-setup) or [import a DeepSeek key on the desktop](#connect-the-desktop-to-one-model-provider). Authorize each project for the provider you choose.

```sh
ievolve login
ievolve egress allow openai
ievolve exec --json --max-turns 8 --max-usd 0.25 "Where does the parser reject empty input?"
ievolve egress revoke openai
```

The [desktop client](../ievolve-app/README.md) uses the same runtime for tasks and history. It translates refusal codes in English and Simplified Chinese and shows unknown codes alongside a general explanation. [Connect a model](#connect-the-desktop-to-one-model-provider) to start in read-only mode. Select **Ask for approval** to request editing and commands.

## Commands and options

Run `ievolve --help` for the list of commands and `ievolve <command> --help` for the options of one command. Options can come before or after a prompt. Add `=` between an option and a value that starts with a dash.

| Command | Result |
| --- | --- |
| `ievolve` | Open the interactive interface. |
| `ievolve "Fix the empty cart"` | Open the interface and send the prompt. A prompt that starts with `/` runs as a [slash command](#interactive-terminal). |
| `ievolve -c` | Continue the latest session in this project. `ievolve resume --last` does the same. |
| `ievolve resume` | [Choose a session](#find-a-session) of this project. |
| `ievolve resume <session-id>` | Open the interface on an earlier session. `ievolve -r <session-id>` does the same. |
| `ievolve exec "Explain the cart"` | [Run one task](#run-one-task-from-a-script) and print the answer. `ievolve -p` and `ievolve e` do the same. |
| `ievolve exec resume <session-id> "Continue"` | Send a follow-up without the interface. |
| `ievolve review` | [Review changes](#review-git-changes) in an isolated session. |
| `ievolve login` | [Save an OpenAI key](#sign-in-and-check-the-setup). `ievolve logout` removes it. |
| `ievolve doctor` | [Find out why something does not work](#sign-in-and-check-the-setup) on this computer. |
| `ievolve completion bash` | Print a completion script. `elvish`, `fish`, `powershell` and `zsh` work too. |

A single word that is close to a command stops with a suggestion, because `reviw` is more likely a typo than a prompt. Put `--` before a prompt to send it as it is, for example `ievolve -- review`. A prompt that starts with a dash also needs `--`.

`-C <folder>` changes to another directory first. Other relative paths on the command line start from there. `--project <ancestor>` stays in the current directory and [treats an ancestor as the project](#project-instructions-and-long-sessions).

| Exit code | Meaning |
| --- | --- |
| 0 | The command finished. |
| 1 | The command failed, or a change was not verified. |
| 2 | An argument is wrong. The message names it and nothing started. |
| 130 | You stopped the task. |

### Sign in and check the setup

`ievolve login` asks for the OpenAI key and hides what you paste. It checks the key with OpenAI, then stores it in the system credential store. If the check fails, the previous key stays. `--from-file <key-file>` reads the key from a file and leaves the file in place. Scripts can pipe the key in:

```sh
cat key.txt | ievolve login --with-api-key
```

Never write the key in the command itself, because shells keep a history. iEvolve refuses such a command without repeating the key. `ievolve logout` removes the saved key after you confirm. Projects keep their permissions, and [external agents](#external-agents) keep their own sign-in.

**Desktop connections.** For each project the desktop reports which providers have
consent and which credentials are present. “Configured” means both are present.
Test the saved key separately to check whether the provider currently accepts it.
Granting project access and replacing a credential are separate decisions. Only the
main window can initiate a change. If another window changes a grant or a key,
reload the connection details and review the new state. Revoking permission keeps
the key for other projects. Removing a key affects every project of the current user.

Native OpenAI and DeepSeek credentials have separate entries in your system credential
store. They are shared across your projects, each of which needs its own grant. Replacing
one key leaves the other untouched. The existing login and logout commands manage OpenAI.
The desktop receives availability and an optional import time, never a key or its file path.

In a desktop project, grant access first and approve the import separately. The host
checks the candidate with a GET request to the provider's model list. This sends
no conversation, file path or project text. A failed check, cancellation, a 20-second
timeout or an intervening permission change keeps the original key. Testing a saved
connection repeats the check without changing the key. A successful check confirms
authentication only. It does not confirm model access or a positive balance.

`ievolve doctor` checks the terminal, the saved key and project access. A problem comes with a suggested fix and exit code 1. The command contacts no provider and writes no file.

Commands that change permissions or delete something show what will happen and ask `[y/N]`. Enter means no. [Unrestricted network access](#control-project-connections) and [activating a capability pack](#check-a-capability-pack) need a typed `yes`. Without a terminal, all of them refuse.

### Set up in the interface

Run `ievolve` in a project to open the terminal interface. The [desktop setup](#connect-the-desktop-to-one-model-provider) has a separate flow. If the selected model needs OpenAI and something is missing, the interface asks for it step by step:

1. **A model.** Enter an OpenAI API key, or use `qwen3:1.7b` on this computer through [Ollama](#choose-a-model). The key stays hidden, OpenAI checks it once, and the system credential store keeps it. It never becomes part of the draft, a session or the list of earlier messages. Choosing the local model also makes it the default for new sessions.
2. **Access for this project.** The interface shows what OpenAI receives, in the same words as `ievolve egress allow openai`. The refusal is selected at first, so Enter alone allows nothing.
3. **Local commands.** Review each command before running it. It has your file and network access, including outside the project. Read-only mode keeps command tools disabled.

Steps that are already done do not appear. Esc leaves at any point and sends nothing. If you wrote a message before setup was complete, it goes out after the last step, or returns to the draft if you leave. `/login` opens the same steps later, also to replace a key or to change from the local model to OpenAI. `/logout` removes the key after you confirm.

### Find a session

Changing your default model does not redirect a saved conversation. On resume,
retry or desktop takeover the host checks the original provider and effort.
It uses the saved model selection or, for older records, the authenticated model
request. Unrecognized sessions remain view-only. Restoring the original grant
and credential lets you resume a supported session. Changing between OpenAI
and DeepSeek requires a new conversation. It starts without the previous
messages, tool results or summaries.

`ievolve resume` opens a list of the sessions with their age and the beginning of the first message. Type to filter it, choose with ↑ and ↓ and press Enter to open one. Options such as `--permission-mode ask` apply to the chosen session. Secrets stay masked in the titles. `(exec)` marks a session that began without the interface. Reviews, subagents and sessions without a message are left out. Add `--all` to include the other [recent projects](#inspect-and-resume-a-session).

```sh
ievolve resume
ievolve resume 1f3a
ievolve -c "Now add a test"
ievolve exec resume --last "Summarize the changes"
```

Commands that take a session accept its first characters, at least four. If several sessions match, the command lists them and does nothing. Without a terminal, `ievolve resume` prints the latest 20 sessions with the start of their ID and exits with 2.

A session that another terminal is using is never taken over. The interface follows it, and other commands suggest `ievolve watch`.

`ievolve fork <session-id> [directory]` copies the conversation and the project files as they are now into a new folder. Add `--before <message>` to copy the state before that message. The copy is a separate project. It needs its own permission before it can reach OpenAI, and later changes on either side do not affect the other. Forking stops if the files contain a recognized secret or the conversation quotes project memory.

### Run one task from a script

`ievolve exec` prints only the final answer to standard output. The session ID, actions, changed files and check results go to standard error, so a script can redirect the answer alone.

```sh
ievolve exec "What does totalCents return?"
git diff | ievolve exec "Summarize the changes" > summary.txt
ievolve exec -o answer.txt "List the exported functions"
```

Piped text becomes the prompt when you give none. With a prompt, it follows in a `<stdin>` block. Use `-` as the prompt to always read standard input. The input can hold up to 10 MB of UTF-8 text. Larger input is refused as a whole. Text from a pipe counts as pasted, for your prompt as well. It cannot attach project images with `@`, start a skill or become a requirement in project memory.

| `--output-format` | Standard output |
| --- | --- |
| `text` | The final answer. This is the default. |
| `json` | One object when the task ends, with `session`, `status`, `answer`, `changed`, `checks`, `verdict`, `usage`, `usd_micros` and `error`. |
| `stream-json` or `--json` | One [event](#inspect-and-resume-a-session) per line while the task runs. |

A new task can only read files unless you choose another `--permission-mode`. Without a terminal, an action that needs approval is refused and the task continues. Piped input also leaves nobody to ask.

A change that no check could verify exits with 1 and explains why, even though the files were saved. Press Ctrl+C once to stop the task and keep completed work. Press it again to exit at once.

### Earlier forms

Existing scripts keep working at least until version 1.0. iEvolve rewrites these forms before it reads the options and prints a note with the current form on standard error. Standard output does not change.

| Earlier | Now |
| --- | --- |
| `ievolve tui [options]` | `ievolve [options]` |
| `ievolve tui --session <session-id>` | `ievolve resume <session-id>` |
| `ievolve run --json "goal"` | `ievolve exec --json "goal"`. The earlier form does not read standard input. |
| `ievolve resume --json <session-id> "goal"` | `ievolve exec resume --json <session-id> "goal"` |
| `ievolve run --json "/review"` | `ievolve review --json` |
| `ievolve run --json "/review branch <name> <base>"` | `ievolve review --json --branch <name> --base <base>` |
| `ievolve run --json "/review commit <id>"` | `ievolve review --json --commit <id>` |
| `ievolve auth openai --from-file <key-file>` | `ievolve login --from-file <key-file>` |

`--mode` remains another name for `--permission-mode`. These also changed:

- A wrong argument now exits with 2 instead of 1. Scripts that compare with 1 need to accept 2.
- `ievolve exec` prints only the answer. Add `--json` for the events that `ievolve run --json` prints.
- The interface leaves the conversation in the terminal. Add `--fullscreen` or use `/tui` for the earlier display.
- An approval in the interface is a choice from a list instead of a typed `yes`. In `ievolve exec` it is still a typed `yes`.

## Use the installed Windows command

The [desktop installer](../ievolve-app/README.md#build-a-windows-installer) places `ievolve.exe` and `ievolve-host.exe` beside the desktop executable. Keep them together. For the default installation, run these commands from the project folder in PowerShell.

```powershell
$ievolve = Join-Path $env:LOCALAPPDATA 'iEvolve\ievolve.exe'
& $ievolve --version
& $ievolve tools status
```

Setup leaves `PATH` unchanged. Windows runs PowerShell under your account. It requires no Linux installation, Python, Docker or external agent. Learning is compiled in and starts off. Uninstalling preserves shared CLI data, project files and system credentials.

### Connect the desktop to one model provider

You can start from an empty recent list. You do not need to open a terminal first.

1. Choose **Open a folder** and select the folder in the system dialog. This registers the project locally. **Draft a read-only chat** opens the composer with no new network grant, key import or command access. You can also choose **Set up later and open settings** and return through **Connect a model**.
2. Choose **OpenAI** (GPT-6.1 Terra, medium effort) or **DeepSeek** (DeepSeek Flash, high effort). The page shows the starting model. Completing this first connection selects the native kernel, read-only mode and that default for new conversations across projects.
3. Follow the missing steps below. Check the project and the destination, `api.openai.com` or `api.deepseek.com`. Even read-only questions can send project instructions, messages and file contents to that provider and incur charges.
4. Review the model and permissions in the composer. Try a question such as “Where does this project define its main entry point?” Review the preview and send when ready. Completing setup never submits the draft.

On Windows, the project row in provider and access approvals shows drive paths as `C:\Work\Example` and network shares as `\\server\share\Example`. Choose **Review request details** to see the original request, which may include the extended path prefix `\\?\`.

| Project permission | Key saved for this user | What to do |
| --- | --- | --- |
| No | No | Choose **Allow this project**, then approve the separate key import. |
| No | Yes | Allow this project to use the existing key. |
| Yes | No | Choose **Import a key**. The project already has permission. |
| Yes | Yes | Continue to the composer. **Test connection** is optional. |

For an import, choose a text file containing only the single-line API key in the system picker. Keep it outside the project. The host [validates the key](#sign-in-and-check-the-setup) before saving it. Cancelling keeps completed steps. If the system credential store is unavailable, restore access and retry. Sending requires both permission and a saved key for the selected provider.

A first read-only question requires no command access, learning decision or additional installation. Read-only sessions cannot edit files, run commands, start external workers or continue writable tasks.

Choose **Ask for approval** next to **+** to review two ways to make changes. The host shows the project and scope. Opening this page preserves your draft and current permissions.

- **Stay read-only** returns to the draft without running it. You can also return all projects to read-only from setup.
- **Review edits only** requires separate confirmation. Review the exact text each time. Commands, background jobs, command checks, MCP and delegation stay disabled. Required checks remain unverified. You can undo approved edits with `/undo N`. Chats started or continued with this limit keep it after reopening, forking or enabling local commands. Start a new chat to use commands.
- **Review and enable** asks separately about local commands across projects. Check each proposed edit or command. Programs have your account’s file and network access. A working copy stages changes for review, but a program can modify other files directly.

Declining a prompt leaves the previous permissions in place. The confirmed access is available across projects. Accepting from the composer selects it for this draft and preserves the default for new chats. Choosing it under **Settings → Models and services → Permissions** also changes the default for new native chats. You can review access again in **Advanced settings** or **Project settings**. Model connections and other network grants remain independent. Terminal defaults are separate.

### Review a live request or retry a turn

A **Question from the model** sends only your answer. **Confirm plan** lets the agent continue with the displayed proposal. Each edit or command requires a separate **Review operation** decision. Check the project, model, session, request ID and exact operation shown by the host. Model text cannot approve anything.

Press **Ctrl+Enter** to approve the visible request or **Esc** to decline. Plain Enter cannot approve. If two cards are open, focus the intended card first. Only the first valid reply across the main, approval and tray windows counts. **Interrupt** cancels the pending request and stops the turn. Completed edits stay on disk.

Changing the project policy, including revoking and restoring access, invalidates outstanding native requests. The host checks the original key again before accepting a reply. To recover, inspect the session and any changes, reconnect the original provider if necessary, then choose **Retry this turn** when offered. This resends the previous message to the original model and can incur a charge. Changing the default never sends an interrupted conversation to another provider.

### Manage native connections and defaults

Open **Settings → Models and services**. Pick the project at the top. Defaults apply to new chats. Under **Model connections**, open a provider's details to inspect the target host, this project's grant and the saved credential status. **View sharing policy** opens the same project's permissions. **Done** or Escape closes the details without changing settings. When an approval is open above the details, Escape declines the pending request.

| Action | Effect |
| --- | --- |
| **Connect** | Complete just the missing steps for this provider. Adding a second provider here keeps the default model. |
| **Test connection** | Check the saved key with the provider. A successful test confirms authentication only. |
| **Replace key** | Validate a new key for all projects using this provider under your user account. Cancellation or failure keeps the previous key. |
| **Revoke project access** | Stop new requests to this provider from this project. A request already sent may finish. Other projects keep access. |
| **Remove key** | Remove this provider’s saved key for this user. Projects keep their individual permissions and history. They need a valid key to send again. |

The other provider's key and permissions stay unchanged. Closing a project or removing it from the recent list leaves its permissions intact.

Choose **Default model**, **Reasoning effort** or **Permissions** to save a default for new conversations across projects. The model menu groups models by provider and marks the current model with a check. A **Connect** label means the app will ask for the missing connection steps before saving the change. Unavailable models are disabled. Press Escape to dismiss the menu. Cancelling a connection leaves the old selection intact.
The new model keeps the previous effort if supported and otherwise starts at its own default. A saved terminal-only model is never silently converted.
If another window changes settings, check the reloaded values and try the change again.

Expand **Advanced settings** to inspect models or review local command access. To change the task spending limit, enter an amount in USD and choose **Save limit**.
Use at most six decimal places. Zero blocks paid requests and a blank field restores the standard limit.
The lowest applicable cap wins. Changing reasoning effort does not raise it.

### Upgrade or roll back native setup

An existing OpenAI key and project grant remain usable. A missing DeepSeek grant stays off. No credentials, grants or conversations move between providers. A saved terminal-only model stays in the preferences until you select a supported desktop model. Review your defaults before changing them. A draft override lasts for the selected project in this window and does not change the defaults.

- **Resume a conversation.** Restore access to the original provider, check its key and reopen the session. The runtime [checks the saved model and effort](#find-a-session). Review any completed changes before choosing **Retry this turn**. A retry may cost money. Old approval requests cannot be reused. If you cannot verify the original selection, keep the session for reference.
- **Back out a connection.** Revoke project access for that provider. To switch providers, explicitly select a model in a new, empty conversation. Choose **Read only** to avoid edits. A change of default never transfers a transcript.
- **Return to an older build.** Before upgrading, stop active tasks, quit the tray app and terminal clients, and keep private backups of the project and the complete user data directory (`IEVOLVE_HOME` or `~/.ievolve`). An older build may not understand newer state. Test it with a separate copy of its matching pre-upgrade snapshot. Check every project's permissions against later revocations before use. System credentials have their own lifecycle and are shared across profiles. Avoid overwriting live state or editing grants by hand.

See the [verification report](experiments/native-desktop.md) for the two-provider setup matrix, tested builds and remaining gaps.

### Find desktop settings

Select your name at the bottom of the sidebar to open the user menu. **Profile** lets you choose an avatar and a display name for this device. Leave the name blank to show your Windows username, or **Local user** when it is unavailable. These preferences stay in the local desktop profile and do not change account credentials or project permissions.

Hover over a project and select the palette button to change its icon on this device. Use the gear button or **Ctrl+,** to open **Settings**. During an active turn, the sidebar shows return-to-latest and stop controls next to your account. Choose **Appearance & notifications** to change the theme or **Keyboard shortcuts** to search or reassign keys. The user menu also links to **Models and services**. **Close window** follows your tray preference.

The settings rail has eight settings pages and four pages under **Tools & permissions**. On a narrow window, scroll the categories horizontally or use the category picker. Use the arrow keys, Home or End to focus a category and Enter to open it. **Back to workspace** reopens the previous conversation in this project if it is still available.

- **General** contains language, send and queue shortcuts, tray behavior and the default executor.
- **Profile** previews the name and avatar together. Save to update the sidebar or cancel to restore the saved profile.
- **Models and services** manages the two providers and new-chat defaults.
- **Project settings** includes the same network controls as **Tools & permissions → Permissions & sharing**. Review provider grants separately from OpenAI searches and domains. Expanding a provider here changes only project consent. The connection log retains past records. Project instructions and required checks follow the selected folder. Read-only tool installation folders are shared across projects and require explicit review.
- **Learning & memory** controls recall and background learning per project. Learning starts off, needs approval and may be absent from the build. Retention and sharing are separate decisions.
- **Appearance & notifications** previews the light, dark and system themes. Adjust text size, preview motion or reduce it, and choose approval, completion or failure notifications. Opening the motion preview scrolls the illustration into view and keeps focus on the button so you can press Enter again to close it. The operating system can also reduce motion. **Startup animation** is a device setting. Switch it off to skip the startup card on later launches. Any key or click skips it once. With reduced motion, the card shows a still image briefly. Messages, replies and step descriptions share a reading size. Notifications contain a project name and status, without task text.
- **Keyboard shortcuts** opens with **F1**. Search for an action or key. By default **Ctrl+B** toggles the sidebar and <kbd>Ctrl</kbd> + <kbd>`</kbd> opens the terminal panel when the session has terminal output. To reassign a navigation shortcut, select its keys, press a supported combination and save. Conflicts leave the original binding intact. **Restore default shortcuts** resets navigation only. Send and queue preferences remain in **General**. Profile and navigation choices stay in this device's webview storage.
- **Data & updates** shows local storage and the selected project's update permissions.

### Control desktop updates

Local builds without an update public key cannot check or install updates. In a configured build, open **Settings → Data & updates** and select a project. In its outbound settings, allow both `github.com` and `release-assets.githubusercontent.com` only if you want to contact GitHub Releases. Local-only projects cannot send update requests. Each attempt appears as `desktop_update` in that project's connection log.

Automatic checks start off. Choose **Check now** for one check or approve **Check for desktop updates on launch** to use that project's permissions on startup. Only one project can sponsor automatic checks at a time. Uncheck the option to stop them, even after revoking network access. A check retrieves signed metadata. Installation requires a separate decision with the exact version in the prompt. Close the installed CLI before proceeding. The desktop exits after handing a verified installer to the update worker. Reopen the app manually. A failed validation leaves the current installation untouched.

## Build a Windows CLI archive

On Windows x64, use the [source build prerequisites](getting-started.md), Node.js 24 and Windows' built-in `tar.exe`. From the repository root run the packaging checks and build the optimized CLI.

```powershell
node --test packaging/cli.test.mjs
node packaging/cli.mjs
```

The command builds both executables with the locked dependency graph. Learning is compiled in and starts off. The output in `dist/` includes an unpacked directory, `ievolve-0.1.0-windows-x86_64.zip` and a matching `.zip.sha256` file. Pass a new output directory as the first argument to avoid replacing an earlier build. The packager verifies the embedded native probe, then reads back all ZIP members before writing the archive digest.

Use the [installation instructions](../packaging/INSTALL.md) to verify the archive in a fresh directory, run a task outside the checkout and preserve existing state across an upgrade. The PowerShell check expects the two executables, license, installation guide, release notes and `SHA256SUMS`. It checks each expected file against the manifest before returning the CLI path. Read the [limitations](../packaging/RELEASE-NOTES.md) before use. The tag workflow builds and checks the same archive. It has read-only repository access and no publication step.

## Release verification

The [first-release checks](experiments/first-release.md) cover a packaged repair, privacy, process interruptions and external agents. The [order example](experiments/order-events.md#replay-offline) replays the earlier blocked decisions and the subsequent trial through rollback. A successful replay reproduces the recorded outcome, including a refusal or a failed comparison.

## Recovery history

The encrypted journal and queued messages expire after 30 days without a journal or queue write. Opening the project store for normal use clears expired history, even when learning is off. A controller or writer still holding the session postpones cleanup. Listing or watching sessions alone does not run cleanup.

Upgrading a project gives existing sessions at least 30 more days from the upgrade. Once cleared, a session can no longer be watched or resumed. Save any history you need before then. Memory and [collected evidence](#keep-session-evidence) have their own lifetimes.

## Keep session evidence

The first interactive run in a project asks whether to save evidence. Only an explicit choice to allow it enables collection. Skipping the prompt leaves it off. Noninteractive runs cannot opt in. This choice is separate from provider access and the encrypted recovery journal.

```sh
ievolve evidence status
ievolve evidence on
ievolve evidence search "消息格式"
ievolve evidence search "parseHTTPReply"
ievolve evidence export
ievolve evidence off
```

Run these commands at the project root. Enabling requires confirmation at a terminal. Turning it off stops new writes immediately and leaves existing evidence available until expiry. Search and export print one JSON object per line. Protect any redirected output yourself.

Evidence includes original goals, requirements, corrections, denied requests, verification results and later edits to files that the agent changed. At an approval, press Tab to refuse with a reason. In `ievolve exec`, type `no` followed by an optional reason. Prefix a correction with `Correction:` or `更正`. Corrections, later edits and a passing check after a failure are marked important. Bracketed terminal pastes keep their outside origin even when edited or queued. A shell argument has no clipboard metadata. Treat multiline input and messages of 1,024 characters or more as outside content too.

At the start of each run, iEvolve compares the files that the agent changed in the last 30 days with their content after the agent or the last comparison. The differences are saved as one entry of kind `edit` for each session that made the original changes. iEvolve cannot tell who made an edit. It can come from you, a formatter, Git or another tool, so its source is `project` and never your words. Undo, other iEvolve sessions and changes accepted from another agent do not count as edits. Neither do ignored files, changed line endings and anything that happened while collection was off. Files over 1 MiB, other than UTF-8 text or with a private key are named without their content.

Projects that allowed evidence before it covered edits are asked once whether to include them. Until then, only the other kinds are saved.

The store masks the configured provider key and recognized token patterns before indexing or saving. Detection can miss other secrets. Original excerpts up to 4,000 characters and search terms are readable in private project storage outside the repository. Longer originals use encrypted files. The next store opening removes evidence at least 30 days old unless a memory or a saved pack version still depends on it. Explicit deletion still removes that evidence.

## Manage project memory

Use the commands below while the interactive terminal is idle. Only a controller can change memory. A pasted slash command cannot change it. In a shell, use `ievolve remember "text"` or `ievolve memory ...` from the project root. Quote the whole entry when it contains spaces or pipes.

```text
/remember Protocol | clients | legacy,readV1,src/message | Keep old readers working
/memory
/memory show 1
/memory source 1
/memory correct 1 Keep old readers and writers working
/memory pin 2
/memory local 2
```

The fields are topic, scope, comma-separated cues and a single requirement of up to 500 characters. A plain sentence goes under General for the whole project and needs no cue. Use a distinct first cue for each rule within the same topic and scope. A correction creates a replacement and preserves history. `/memory unpin ID` clears a pin.

Only the text is required. Add details with `/memory set ID`, and use `none` to clear one:

```text
/memory set 1 kind decision
/memory set 1 except Clients that were released before v1
/memory set 1 until 2027-06-30
/memory set 1 check file src/message/reader.rs
/memory set 1 check symbol readV1 src/message/reader.rs
/memory set 1 check command cargo test -p client
/memory set 1 check ask Do we still support v1?
/memory set 5 when 2027-01-05
/memory set 5 when src/message
```

- The kind is `rule`, `fact`, `decision`, `lesson`, `source` for a pointer to a document, or `todo`.
- The agent receives the exceptions with the entry. A search also finds them.
- iEvolve records itself how an entry is known, such as `confirmed by the user on 2026-12-26`. The agent receives this too and cannot change it. `/memory confirm ID` says that an entry is still true today.
- `/memory check ID` checks an entry. A command runs only from the shell, with `ievolve memory check ID`. It asks first and then runs for up to 60 seconds locally, on a copy of the project with your file and network access.
- `ievolve memory set 1 check command cargo test` binds the exact command to the current shell. Review the interpreter and text when prompted. Approval covers the displayed entry in this project only. A changed command or interpreter needs fresh approval. Existing entries without a shell use POSIX sh. If you see `shell_mismatch`, review a native equivalent and set the command again. A missing program or an incompatible shell leaves the entry unchanged.

An entry whose date in `until` has passed has expired. An entry needs checking if its file or symbol is gone or its command failed. iEvolve looks for the files and symbols at the start of each run and before it uses an entry, and the entry applies again when they are back. Entries in either state are not loaded automatically, and a session that already loaded one is told to stop applying it. A search still finds them and shows their state.

A to-do with a date appears at the start of the first new session on or after that date. A to-do with a path appears in each session where that path comes up. Before that, only a search finds them. The terminal shows the to-do, and the agent receives it as a reminder that it must not start by itself. Use `/memory done ID` when it is finished. To-dos never conflict with other entries.

Most details change in place. The kind and the exceptions of an entry that a session has loaded change in a new version with a new ID, like a correction. A correction of the text keeps the details.

If a new entry disagrees with an existing one, the existing entry keeps applying and the new one waits with the status `conflict`. Two entries disagree when they have the same topic, scope and first cue but different text. Plain sentences disagree when they share at least half of their words. iEvolve shows both and asks you to choose:

- `/memory confirm NEW` replaces the old entry.
- `/memory confirm OLD` keeps the old entry and drops the new one.
- `/memory keep NEW` applies both.

Use `/memory candidate EVIDENCE_ID TEXT` to link a proposal to evidence. Inspect its original source before confirming it. Unconfirmed entries stay out of automatic recall. `/memory off` and `/memory on` control recall independently of evidence collection. Use `/memory status` for the settings and `/memory used SESSION` for the entries that each run loaded and used.

New entries follow explicit project permission to send memory to OpenAI. Grants from versions that did not mention memory do not cover it. Re-run `ievolve egress allow openai` to review the scope. Older entries require a separate yes. Declining keeps them local. An entry marked with `/memory local ID` stays local even after approval. Revoking the project grant stops future sends.

A new session can start without any memory. It gives priority to due reminders, pins and project-wide requirements. The scopes `project`, `global`, `all`, `*`, `全局` and `整个项目` apply across the current project only. Other entries need an informative term from the task in their topic, scope, text, cues or exceptions. Recency and previous citations rank eligible matches. The topic directory follows the same eligibility rules.

Automatic memory guidance has separate limits for complete JSON references and titles. With the normal output reservation the local model accepts up to 4 entries (1 KiB) and 8 titles (256 bytes) per update. The larger models accept up to 20 entries (8 KiB) and 60 titles (2 KiB). A smaller remaining budget after compaction can reduce those counts. The controller checks current versions and sharing again before reloading and gives corrections priority.

Later, a path, name, command or error that contains one of an entry's cues adds that entry, up to three for each. Different spellings such as `readV1` and `read_v1` match, and a longer cue wins over a shorter one. Very common words such as "the" never match. A plain sentence has no cues, so iEvolve uses the paths, code names and text in backticks that it contains. Each lookup scans the current project's eligible entries and fetches full details and evidence only for the selected matches. See the [cue measurements](experiments/memory.md#database-work-for-in-session-cues).

The agent cites an entry by its ID, such as `[M12]`, when the entry decides part of an answer or a plan. Only a citation counts as a use and raises the entry's rank in later sessions, at most once per run. The terminal reports loaded and used entries separately.

`/memory used SESSION` groups the most recent 1,024 source records by run. Each ID counts once in each category per run, even after a retry. The report sets `truncated` if earlier rows were skipped. It rechecks recall settings and the original audience before listing entries.

| Field | What it counts |
| --- | --- |
| `selected`, `reasons` | Entries considered before the message budget, with the first reason for each ID. Reasons include a task match, pin, reminder, correction, tool lookup and a reference carried in history. A directory title alone does not count. |
| `delivered` | Complete host references in the final sanitized request at local dispatch, after compaction. This does not confirm receipt by a remote service. |
| `cited` | Current entries visible in the request and cited in an accepted answer or plan. An expired entry shown by search cannot earn a citation. |
| `verified` | Delivered entries with a matching command and interpreter in a passing host check suite. The entry definition, latest verified candidate and current project files must still agree. A check can substantiate the requirement independently of a citation. |
| `counts.unknown` | Delivered entries without current check evidence. This includes cited requirements without a matching check. |

The project database stores IDs, reason, audience, definition digest, dispatch flag, citation time and, when available, the candidate snapshot and check input digest. The attribution record contains no copy of the request, reply, memory text or command. Deleting an entry removes its records. Older loads appear under `historical` and in the compatibility fields `loaded` and `used`. They cannot establish dispatch or verification.

When a project has eligible memory, the model can use `memory_search` (top ten), `memory_read` (by ID) and `memory_note` (a candidate for review). To offer the tools in an empty project, run `/memory on` before starting a new session. Resuming keeps the original memory tools. Turning recall off stops new loads and makes installed memory tools return empty results.

You can correct an entry in the middle of a session. The next message tells the model which entry was replaced and what applies now. Earlier messages stay unchanged. If a summary dropped the loaded entries from the context, the current versions are loaded again.

A conversation or its summary may quote an earlier entry. If you mark an entry as local, revoke the permission to send memory or switch recall off, start a new session. Reusing affected history fails with `memory_scope_changed`. Marking an entry as local covers its earlier versions too. Sessions that have seen memory, including just the topic list, cannot be forked into another project.

Use `ievolve memory export` for JSON Lines including candidates and historical versions. Keep exports private.

`/memory delete ID` shows what will be permanently erased and why:

- The entry with its earlier and later versions, and copies with the same text.
- Evidence that is the source of these entries or repeats their text, exceptions or question.
- Saved conversations that loaded the entry, showed it as a to-do, contain this evidence or list a topic that only these entries have.

Other entries stay, with their evidence, even if they were made in one of these conversations. An entry that shares the deleted evidence stays without it. If the agent wrote unconfirmed notes in these conversations, they are listed separately, because they may repeat the deleted text.

Review the scope, then type `/memory confirm-delete ID` to proceed, or `/memory confirm-delete ID notes` to erase the listed notes too. The shell asks for an interactive confirmation of both. Close controllers that still own any affected sessions first. If the scope changes, preview it again. The report lists what was removed and what remains outside the application's control, including exports, provider copies and committed files.

## Control project connections

These settings govern connections made by iEvolve. Local programs can connect independently, even in local-only mode. Run these commands at the project root. The runtime keeps the settings and connection history in user storage outside the project. Repository files, environment settings inside a command and model output cannot grant access. A new project starts at **local only**. An existing OpenAI grant is read as **selected** with just that provider.

| Command | Effect |
| --- | --- |
| `ievolve egress status` | Print the current level, OpenAI, DeepSeek, search and fetch permissions and exact domains as JSON. |
| `ievolve egress local` | Clear external permissions. Ollama remains available. |
| `ievolve egress selected openai registry.npmjs.org` | Replace the list after interactive confirmation. Omit `openai` for a local model with approved downloads. |
| `ievolve egress unrestricted` | Clear the list and ask on first use of each new provider and public domain. Commands, web tools and remote MCP servers are available. |
| `ievolve egress allow openai` | Authorize OpenAI while keeping other domain choices. |
| `ievolve egress allow deepseek` | Review and grant DeepSeek access to this project only. This never grants memory, OpenAI search or an external worker access. |
| `ievolve egress revoke deepseek` | Stop native DeepSeek requests. Keep other grants, credentials and connection history. |
| `ievolve egress revoke openai` | Withdraw OpenAI and its search grant. Use `local` to withdraw every grant. |
| `ievolve egress log` | Print connection metadata as JSON lines for this project. |

A native grant covers model requests to the selected provider. Hosted search needs separate OpenAI authorization. A command needs its own domain grant, even for the same host. Domain grants match one ASCII name. A command sending a path or query can disclose project text. Confirm only commands and destinations you trust. Revocation applies to new requests. Already dispatched requests can still finish.

### Search the web and fetch pages

Run `ievolve egress selected openai search example.org`, review the disclosure and start a new session in ask or auto mode. Replace the domain with each exact destination you need. Each web call shows the proposed arguments for approval, even in auto mode. Queries and URLs can contain project data. Keep the session local to disable both tools. A read-only or planning turn cannot use them. The host makes the request. Local programs have their own access.

With `ievolve egress unrestricted`, both tools are available without a list. The first page from a new domain needs a separate confirmation before the request itself. A yes saves the domain for the project, so approved commands and MCP servers can use it too. A no blocks the domain for the session. Search still requires that the project allows OpenAI.

- `search` separately authorizes `web_search` for sessions using OpenAI. Revoking OpenAI clears that grant. Only the approved query goes into a separate [hosted search](https://developers.openai.com/api/docs/guides/tools-web-search/) request with `store: false`, using the default cloud model. OpenAI may consult public sources outside the domain list. Each request uses a model turn and reserves space for search results and a tool fee. A missing receipt keeps the reservation. The tool does not retry.
- Listing domains with `selected` enables `web_fetch` for those exact hosts, including with a local model. Reconfirm older command-only grants to enable it. Use an HTTPS URL with a path such as `https://example.org/`. The host uses the same DNS, TLS, redirect and size rules as the download broker below. The result includes the address and up to 12,000 characters of UTF-8 text. HTML is plain source text. Both tools label results as untrusted outside content.

### Download through the optional Linux proxy

The proxy applies to requests sent through it. A program running as you can also connect directly. Project egress settings govern requests handled by iEvolve and cannot restrict a program’s own network traffic. Windows does not include this broker.

Use `--permission-mode ask` or `--permission-mode auto` with a foreground command. With command domains configured or unrestricted mode enabled, every eligible command requires an interactive confirmation, including checks. The first request to a new domain in unrestricted mode needs a second confirmation. A yes saves the domain for commands, web pages and remote MCP servers. A refusal applies across tools for the session. Plan mode, background jobs and `--local-commands` do not use the proxy.

For example, with `registry.npmjs.org` allowed, a foreground Linux command can ask the HTTP adapter for a public archive. The adapter downloads the archive over HTTPS.

```sh
curl -fsS http://registry.npmjs.org/is-number/-/is-number-7.0.0.tgz | sha512sum
```

The command has no external route. Programs ignoring the proxy cannot connect. The adapter accepts up to eight HTTP GET requests per command with a target of at most 4 KiB. It rejects CONNECT, user information, IP literals, custom ports, bodies and methods other than GET. It passes no caller headers to the recipient. The host checks the domain before resolving it, rejects non-public answers and pins a public address on port 443. It uses the configured system proxy when applicable and verifies the original server name with TLS. Only a 200 response of at most 1 MiB is returned. Redirects are never followed. Upstream requests time out after 15 seconds.

Each log line has a Unix timestamp, kind (`openai`, `ollama`, `command`, `mcp`, `web_search`, `web_source` or `web_fetch`), host and outcome. An `attempt` is written before dispatch and includes retries and attempts that fail to connect. A `blocked` entry describes a rejected adapter request. Invalid targets use `invalid`. Only web fetches and reported search sources can include an address with a path. Treat these paths as private. Search terms, URL queries, fragments, headers and bodies are omitted. A reported source identifies an address returned by OpenAI. It records requests at the project boundary. A direct socket with no route, a model call stopped before dispatch and the separate account credential check produce no project connection. Failure to record an attempt prevents dispatch.

## Attach a picture

Type a project-relative image reference as a separate word, for example `ievolve exec --json "What color is @screens/button.png ?"`. Use forward slashes and paths without spaces for this shorthand. In the terminal UI, press **F6** or **Ctrl+V** while idle to attach a clipboard image. Some terminals intercept Ctrl+V. To attach a file from any folder, use `--image`, as in `ievolve -i design.png "Build this page"`. Repeat it for a second image. It works for `exec` too. Check for **image attached**, type a question and press Enter to send. Esc clears the draft and its images. Text received as bracketed paste cannot attach files or answer a prompt.

The model can request a PNG or JPEG with `read`. Each such request needs approval, including in auto mode. The same project file checks apply to direct references and tool reads. Ignored files, links and paths outside the project are blocked. Files are capped at 4 MiB. Pixel dimensions are limited to 4096 per side and 8 million pixels total. A message can attach up to two images. The runtime composites transparency on white and creates a new JPEG of at most 1280 pixels per side and 64 KiB. Small details may be lost.

Models without image input report an error. Use a text-only session when switching to such a model. Images are part of the private conversation and can appear in explicit replay recordings. Visible secrets cannot be detected reliably. Inspect pixels before sharing them. File metadata and clipboard source details are omitted. Only use public examples when recording.

## Choose a model

The native desktop menu offers OpenAI and DeepSeek. The terminal also supports a local model. Existing local preferences stay on disk until you explicitly select another model. A model listing confers no permission to use it.

For local work, install [Ollama](https://docs.ollama.com/api/openai-compatibility), download [Qwen3 1.7B](https://ollama.com/library/qwen3:1.7b) in advance and use an Ollama server you trust. Set `OLLAMA_NO_CLOUD=1` and `OLLAMA_CONTEXT_LENGTH=8192` for the server. The model must already be installed when you disconnect.

```sh
ollama pull qwen3:1.7b
ievolve exec --json --model qwen3:1.7b "Where is the parser defined?"
ievolve --model qwen3:1.7b
```

Local requests use only `http://127.0.0.1:11434/v1/responses`, with proxies and redirects disabled. The local adapter sends developer guidance with the system role so that Ollama includes project guidance and skill references. The original journal keeps the developer role. Local requests require no cloud permission or API key. The local encrypted journal still uses the system credential store. The [local trial](experiments/local.md) describes the model's limitations.

| Model | Destination | Context in tokens | Efforts | Image support |
| --- | --- | ---: | --- | --- |
| `gpt-6.3-astra` | OpenAI | 1,050,000 | low, medium, high, xhigh, max | Yes |
| `gpt-6.2-sol` | OpenAI | 1,050,000 | low, medium, high, xhigh, max | Yes |
| `gpt-6.1-terra` | OpenAI | 1,050,000 | none, low, medium, high, xhigh, max | Yes |
| `gpt-6-luna` | OpenAI | 1,050,000 | none, low, medium, high, xhigh, max | Yes |
| `deepseek-flash` | DeepSeek | 1,048,576 | none, low, high, max | Yes |
| `deepseek-v4-pro` | DeepSeek | 1,048,576 | none, low, high, max | No |
| `qwen3:1.7b` | Local Ollama | 8,192 configured | none | No |

If the selected model supports image input, you can [attach up to two pictures per message](#attach-a-picture) in the terminal. The local profile and `deepseek-v4-pro` accept text only.

The four GPT models default to medium effort. Both DeepSeek profiles default to high. The [native desktop menu](#connect-the-desktop-to-one-model-provider) omits local deployment options.

DeepSeek uses the stateless [Responses API](https://api-docs.deepseek.com/guides/responses_api/).
To use the same credential in a script, import it in the desktop app, grant the
current project access with `ievolve egress allow deepseek`, then run
`ievolve exec --model deepseek-flash "Where is the parser defined?"`. The model
fixes the destination, credential and connection log for every attempt. A missing
credential or permission stops the request. No other provider takes over.

DeepSeek tasks can use project instructions, files, checks and approved tools.
They exclude project memory, reminders, memory tools, hosted search, web tools,
delegation, learned packs and background learning inputs. Read-only reviews also
exclude memory. Existing background jobs and external workers keep their own
permissions. Use a fresh session to change between DeepSeek and another provider.

The host replays the current conversation and tool results to the same provider. A tool
call becomes eligible only after a completed response. Dropping a partial stream cancels
retries. Raw reasoning is excluded from the live display and exported recordings.

**Native cost estimates.** Rates were checked on 2026-12-30 against
[OpenAI Standard pricing](https://developers.openai.com/api/docs/pricing) and
[DeepSeek pricing](https://api-docs.deepseek.com/quick_start/pricing/).
DeepSeek peak rates in USD per million tokens are as follows.

| Model | Uncached input | Cached input | Output including reasoning |
| --- | ---: | ---: | ---: |
| DeepSeek Flash | 0.30 | 0.006 | 1.20 |
| DeepSeek V4 Pro | 1.32 | 0.044 | 3.96 |

Each attempt reserves the maximum cost for the outgoing bytes plus overhead and
the full output allowance. On completion, usage is estimated at half price outside
01:00–04:00 and 06:00–10:00 UTC on weekdays. The estimate does not apply Chinese
public holiday discounts during those hours. Check the provider invoice for final
charges. OpenAI's long-context and cache-write rates apply only to OpenAI.
Zero spending capacity, missing prices or an oversized context block dispatch.
Retries use the remaining balance. An interrupted request with uncertain charges
keeps its reservation.

All listed profiles support tools and prefer search-and-replace edits. On a new session the default is Terra at medium effort. Use `--model` and `--effort` with the interface, `exec`, `resume` or `review`. A resumed session keeps its selection until you explicitly change it. An unavailable model stops the run.

Changing the model or effort starts a fresh segment with a local summary. The new provider receives the task, instructions, summary and the next question. Raw responses, encrypted reasoning and function-call pairs from the earlier segment stay behind. A summary can still contain project text. Switching to OpenAI requires a cloud grant for the current project.

## Interactive terminal

The activity line labels active stage seconds separately from total elapsed seconds. The stage timer pauses during user prompts. Total time includes those waits. Both use the same monotonic clock with motion on or off.

The activity caption holds the last stable phase across brief transitions. A temporary Working label or tool name must last 120 ms to replace it. A question or approval clears this delay, so time spent deciding cannot make a brief label flash when the prompt closes. Approval requests, transcript events, cancellation and results remain immediate.

A successful retry can show the failed count, an intervening successful file edit and the passing count together, even on short screens. A literal change is shown only when supported by the public approval event. The Node test count and the final project check count are separate. Scroll up or use F3 for the transcript.

When space permits, a repair approval shows the last failed check in this turn. A repeated check identifies the retry and previous error for the same command. If the error does not fit beside the attempt and count, it starts on the next line. The context uses up to four rows, with an ellipsis for omitted text. Short screens prioritize the scrollable change or command and the approval controls. Each action still requires its own approval.

A failed check shows a short, escaped error excerpt. Recognized Node test summaries can add a passed/total count. F3 retains the original command and output. The runner's exit status and the independent verdict remain authoritative.

A file approval opens at the first changed row with nearby context. The path and line counts stay pinned when there is room for two code rows. PgUp and PgDn reach the rest of the document. F2 opens the full text at the beginning and returns to the first difference.

Model notes identify assistant replies. A completed file write shows `pending verification` until a check result arrives or the run ends. Only independent checks determine the project verdict.

For the [interactive walkthrough](assets/terminal/README.md), open a terminal in the project and run `ievolve --lang zh-CN --theme dark --permission-mode ask`. Type `/` for the [command menu](assets/terminal/commands-96.png). Browse a [pending replacement](assets/terminal/approval-96.png) and compare the [final report](assets/terminal/verified-96.png) with the [compact report](assets/terminal/verified-40.png). On short screens, scroll up a row at a time to recover earlier output.

Use `ievolve --lang en` for English or `ievolve --lang zh-CN` for Simplified Chinese. The shorter `zh` also selects Simplified Chinese. Language tags are case-insensitive. Press F4 to switch languages without leaving the session, even during a run or approval. The draft, cursor, pending decision and original request stay intact. The switch only affects this terminal. Restarting without a language flag returns to English.

When the language changes, the CLI requests a synchronized redraw of the header, transcript, prompt, shortcuts and cursor. Terminals without synchronized updates can still display intermediate changes.

The interface translates built-in controls and local status messages. Paths, code, model replies, command output, skill descriptions and error codes keep their original spelling. Switching languages sends no message to the model and grants no permission.

Use `ievolve --lang zh-CN --theme dark --motion off` for Simplified Chinese controls, a dark background and static indicators. Defaults are `--lang en --theme terminal --motion full`. The terminal theme inherits your background. Choose `--theme mono` to remove color. Each option accepts one value and can appear once.

A fresh session shows the project, selected model, effort, provider and permission mode. The large atom appears when space allows. Narrow and monochrome terminals use a text heading. After the first message or when resuming, look below the compact heading for the session ID. The compact mark uses a single text cell with a gap before the name. Monochrome layouts and headers under 40 cells omit the mark. Watchers have no input cursor.

Run `ievolve` to open the interface, or `ievolve "Where is the parser defined?"` to send the first message right away. A new session asks before each edit and command. If you saved a default permission mode in the desktop preferences, the interface uses it. A resumed session starts in read-only mode unless you pass `--permission-mode`. Each new run has its own limits.

The interface accepts the same options as `ievolve exec` for the model, permission mode, images, protected paths, checks, packs and usage limits. For example, `ievolve --permission-mode ask --check "Tests=npm test" --deny-write deploy --max-usd 0.25` applies them to each message. Checks are saved with the session after the first message that uses them.

The interface keeps the conversation in the history of the terminal:

- Finished messages, tools and results are printed once, like the output of any command. Scroll, search and copy them with the terminal. They stay there after you quit.
- Only the draft, the current activity and pending approvals are drawn again. The last row shows the permission mode, the state and the model.
- Ctrl+T and `/diff` open a separate page. Esc returns to the same place.
- Printed rows never change. F4 and `/undo` affect only what is printed afterwards. If the model restarts a reply, a notice says that the text above it was incomplete.
- When the window becomes narrower, the terminal wraps printed rows by itself. If a long approval request no longer fits after that, its first rows can stay in the history. The [terminal trial](experiments/terminal-history.md) lists other limits.

`ievolve --fullscreen` uses the whole terminal instead and restores the earlier content when it closes, so nothing of the conversation stays on the screen. `/tui` changes between the two at once and saves the choice for the next time. `--fullscreen` and `--no-alt-screen` win over the saved choice for one start. The interface also uses the whole terminal if the terminal cannot report the cursor position, sets `TERM=dumb`, or has fewer than 20 columns or 8 rows. After a conversation, both modes print the command that continues it.

Each finished action takes one line with its file or command and its duration. Up to five lines of output or eight changed lines follow. If there are more, the last row says how many and points to the transcript on Ctrl+T, which keeps up to 400 lines per action. These details stay in the terminal that runs the task. A resumed or watched session shows the names of its tools without commands, output or changed lines.

Type `/` in an empty draft to see the built-in commands. `/help` lists them all together with the keys. Type a prefix to filter, use ↑ and ↓ to choose, then press Enter or Tab to fill the draft. The menu footer shows both completion keys and gives them priority over the command count on narrow screens. Review arguments before sending. Enter still submits a complete command. Esc closes the menu and keeps the draft. Submitting `/` after Esc lists skills. Pasting, attaching an image, answering a prompt or watching disables this menu.

While a task runs, the menu says what a command would do. Some work at once, some apply to the next message, and some wait until the task is over. The others leave the task alone and keep your draft. Press Esc to stop the task first.

| Input | Result |
| --- | --- |
| Enter | Send a message. During a run the agent receives it after the current batch of tool calls. |
| Tab | Queue a separate run after this one finishes. Multiple messages keep their order. |
| Shift+Enter or Ctrl+J | Break the line. Use Ctrl+J if your terminal sends plain Enter for Shift+Enter. Alt+Enter also works. |
| F7 | Pause the active native agent or resume it after the pause is acknowledged. Queued messages stay queued. |
| Esc | Close a list or page first. Otherwise stop the request and current command, discard queued instructions and keep completed work. |
| Esc twice | With an empty draft and no task, list the messages that can be undone. Enter restores files and conversation as `/undo` does and puts the message back in the draft. |
| Ctrl+C | Stop a task, or clear the draft. With an empty draft and no task, press it twice within two seconds to exit. It also exits this way if a stopped task does not end. |
| Ctrl+D | With an empty draft, press it twice within two seconds to exit. A running task stops and keeps completed work. With text, delete the next character. |
| ↑ / ↓ | Move between the rows of the draft, then recall earlier messages. ↓ after the newest one returns to your draft. |
| Ctrl+R | Search earlier messages. Every word has to match. Enter or Tab puts a result in the draft without sending it. |
| `@` | List project files while you type part of a name. See [Write a message](#write-a-message). |
| Ctrl+G | Change the draft in the program from `VISUAL` or `EDITOR`. |
| Ctrl+A / Ctrl+E | Go to the start or end of the line, like Home and End. |
| Ctrl+W, Ctrl+U, Ctrl+K | Delete the word before the cursor, or the line before or after it. |
| Shift+Tab | Change the permission mode in the order ask, auto, plan, read-only. The last row shows it. During a run it applies to the next message. |
| `?` | With an empty draft, list the shortcuts. Any other key closes the list and keeps its meaning. |
| `!` | [Run a command yourself](#run-a-command-yourself), for example `!npm test`. |
| Ctrl+T, Ctrl+O or F3 | Open or close the full transcript outside prompts and Git review. It adds approval requests, usage, whole commands, kept output and all changed lines. Esc also closes it, so stopping a task from there takes a second Esc. |
| PgUp / PgDn | Scroll through the transcript or a long approval request. With `--fullscreen`, they also scroll the conversation. Otherwise use the scrolling of the terminal. |
| F4 | Switch between English and Simplified Chinese. This works in read-only watch mode too. |
| F6, Ctrl+V or Alt+V | Attach a clipboard image to the idle draft on a compatible model. An attachment indicator appears above the draft. A message can hold two images. Esc clears the draft and its images. |

| Command | Result | While a task runs |
| --- | --- | --- |
| `/help` | List all commands and keys. | Works |
| `/status` | Show the session, model, permissions, OpenAI access, usage and known checks. | Works |
| `/model` | Choose a model and then its reasoning effort from a list. `/model qwen3:1.7b` or `/model gpt-6.2-sol low` changes them directly. | Stop the task first |
| `/permissions` | Choose the permission mode from a list. Add `ask`, `auto`, `plan` or `read-only` to change it. The list also shows what you allowed for this session. Enter on such an entry makes the agent ask again. | The mode applies to the next message. Asking again starts at once |
| `/plan` | Switch to plan mode. Text after the command is sent as the message, for example `/plan Add a discount field`. | The message waits for the task |
| `/plan approve` | Show the finished plan again and [choose how to start](#plan-before-editing). | Stop the task first |
| `/diff` | Show what this session changed in the project. If something else changed files in between, only later changes are listed. Files that cannot be shown safely are only counted. | Works |
| `/review` | Start a [read-only review](#review-git-changes) in a separate session. | Stop the task first |
| `/copy` | Copy the last reply to the clipboard. | Works |
| `/new` | Start a new session with the same settings. The old one stays and its ID is shown. | Stop the task first |
| `/clear` | Do the same and clear the screen. | Stop the task first |
| `/resume` | [Choose another session](#find-a-session) of this project. It opens in read-only mode. | Stop the task first |
| `/undo N` | Restore files and conversation to just before numbered message N. | Stop the task first |
| `/fork N` | Switch to an independent project and session from the same point. | Stop the task first |
| `/compact` | Summarize this session locally and display what the next segment will retain. | Stop the task first |
| `/init` | Let the agent write or update `AGENTS.md`. It always shows each change and asks first, also in auto mode and if you allowed edits of this file before. Plan and read-only mode refuse it. | Waits for the task |
| `/memory` | List project entries, their sources, status, sharing and history. | Stop the task first |
| `/remember TEXT` | Confirm a project requirement. | Stop the task first |
| `/skills` | Show commands, skills and which definition wins a name conflict. | Stop the task first |
| `/packs` | With `learning`, show this project's saved versions, state, current selection and benefit. | Stop the task first |
| `/packs history <id>` | Show the project's [decisions for this pack](#manage-pack-versions-and-review-decisions). | Stop the task first |
| `/packs stats <id>` | Inspect [pack usage and overhead](#inspect-pack-usage) across versions. | Stop the task first |
| `/packs wrong <id> <number>` | Flag a trigger in this project as a misfire. Requires ask or auto mode. | Stop the task first |
| `/mcp` | List the [MCP servers](#connect-an-mcp-server) of this project. Enter shows the settings of a server and asks whether to allow it, or stops allowing it. | Only shows the list |
| `/login`, `/logout` | [Set up a model](#set-up-in-the-interface), or remove the OpenAI key. | Stop the task first |
| `/lang` | Toggle the interface language or set it directly with `/lang en` or `/lang zh-CN`. | Stop the task first |
| `/tui` | Change between the whole terminal and its history. | Works |
| `/exit` | Exit. `/quit` does the same. | Stop the task first |

Built-in commands take precedence over skills with the same name.

### Run a command yourself

A message that starts with `!` runs a local command, for example `!npm test`. The shell can send network requests. No model call is needed for the command itself. The agent sees the command and its output with your next message.

In ask mode, typing the command is the approval. Pasting still asks. Brokered network access, commits, pushes and a command after a refusal always ask. Plan mode discards staged changes and read-only mode runs nothing. Only published changes can be undone with `/undo`. External effects persist. The checks of the project do not run by themselves.

During a task, the command waits in the queue. A draft with only `!`, a Markdown image or a paste with several lines is an ordinary message.

### Write a message

A draft can have several lines. It grows up to ten rows and then scrolls. Pasted text keeps its line breaks and never sends the draft or answers a question. Windows consoles do not mark pasted text. There the interface recognizes it because all keys arrive at once. If the interface was busy while you typed ahead, Enter can therefore only break the line. Press it again to send.

Earlier messages come from the 50 most recent sessions of this project, with up to 500 messages. The interface writes no other history file. Credentials in them are masked. Tasks from `ievolve exec` are left out. A recalled message that was pasted still counts as pasted. The same applies to messages from versions that did not record it.

Type `@` at the start of a word to complete a project file. Matches in the file name come first. The list leaves out files that `.gitignore` excludes, `.env` files, links and everything outside the project, and stops after 20,000 entries. Enter or Tab inserts the path, for example `@src/cart.js`. A path with spaces is inserted in quotes. An image path attaches the image if the model supports it. The agent reads other files with its tools.

For Ctrl+G, set `VISUAL` or `EDITOR` to a command that waits until you close the file, for example `code --wait`. The draft goes to a temporary folder that is removed afterwards. If the editor reports an error, the draft stays as it was. The interface does not update while the editor is open, but a task continues.

The atom brightens once in four 80 ms steps starting at the first draw after terminal setup. Typing, pasting or changing the viewport size ends the introduction immediately. Key releases and redundant resize notifications leave it running. Commands, their output and changed lines go only to the terminal that runs the task, with credentials masked. They are not saved, and JSON events and watchers never receive them. The model's own view of the output stays in the encrypted conversation. The active operation gets a single 100 ms spinner after 150 ms, plus elapsed whole seconds for the run. During a streamed reply, the dot stays still while text arrives. After 500 ms without text it turns in place until the next update. Prompts, scrollback and observers stay still. Use `--motion off` to keep static symbols and the clock. During a repaint the native cursor stays hidden until it is back at the input position. An idle terminal schedules no animation redraws. Live and replayed tools and checks use measured approval waits when available. The remaining time includes command setup. Where no separate wait is available, the recorded duration is labeled as a total. The run clock still measures wall time.

Compare the [animated](assets/terminal/full.gif) and [motion-off](assets/terminal/off.gif) TestBackend recordings of a synthetic model wait.

To **pause** a native model turn, press **F7** or choose **Pause task** in the desktop conversation. Normal steering still follows the entire tool batch. A pause withdraws open questions and approvals without granting or refusing access. Pending calls receive a `skipped_paused` result with their original call ID. Work already running can finish. For example, a command can finish in its working copy while publication of the proposed edits is withheld. Completed writes stay in place. If a multi-file publication stops partway, the normal partial-publication recovery rules take precedence.

After the paused indicator appears, use **F7** or **Resume task** to continue. Reopening the conversation on the same running desktop controller restores the control. Another session, a stale button or a read-only observer cannot resume it. Resuming does not replay tools, change permissions or reset the deadline, cost, token or turn limits. **Esc** or **Interrupt** stops a paused turn. A pause lives in the running controller and does not survive process exit. Startup, independent verification, typed shell commands, external workers and reviews do not offer this control.

While a task runs, the controller shows model waits, tool activity, streaming replies, repairs and independent checks. A planned check alone does not start the verification indicator. Enter steers the active task and Tab adds a separate task to the queue. If the last response races a steering message, that message runs before the queue. Esc clears queued work. Until the worker stops, Enter and Tab leave the new draft in place. A model error leaves pending messages unsent.

The controller saves queued instructions in an encrypted file for this session. A watcher cannot send them. When you reopen the session as controller, use an empty draft and press Tab to send the first saved message or Esc to discard the queue. A nonempty draft and a pending approval keep their usual keys.

Live reports can show net added and removed lines next to a changed path. The runtime compares the owned start and end snapshots for this message. Multiple attempts count once. Replays, stale snapshots, unsupported files and oversized comparisons show paths alone. A missing count does not mean zero.

Planned checks, each actual attempt and the final independent report are separate. The report counts the checks on the last revision only. A failed attempt remains visible after a successful repair. Read the commands to understand what was tested. An empty or incomplete check set cannot establish success. A question without edits normally produces no change report. The undo hint names the latest edited checkpoint and disappears when the checkpoint changes.

[Pack entries](#read-pack-events) show the ID, version, benefit, moment, reason and action with its result. They appear in both the summary and the full transcript (F3), live and on replay. Switching languages translates the labels and keeps the recorded action and result codes intact.

The timeline pairs each tool with its result by run and call ID. A filled dot marks live work, a check or cross records its outcome and an open circle means no result was recorded. Completed native calls keep their measured duration on replay. Older live calls fall back to observed times, and older journals may have no duration. History shows a numbered message without its text if the session did not keep it. PgUp keeps the reading position when new rows arrive. PgDn returns to the latest output.

Compare the [wide](assets/terminal/approval-96.png) and [narrow](assets/terminal/approval-40.png) examples of a pending cart edit.

Approval keeps a short excerpt of the current request above the change or command. Wide windows also show recent tool actions when space permits. The command divider flags any download proxy request and shows the visible range for long requests. Read the numbered change before approving. A minus marks a removal and a plus marks an addition. F2 switches between the diff and both complete versions. Large comparisons fall back to full text. PgUp and PgDn scroll the review independently of the fixed answer field. Recognized shell and check requests show the complete command, unknown impact and any download proxy scope. Control characters and backslashes are escaped. F2 toggles the original request and effects. Questions about a setting show their text. Other requests retain their full escaped details. A very small window must be enlarged before typing any part of the answer. Esc and Ctrl+C remain available. Enter submits a fresh, typed answer. Paste and Tab cannot approve. Esc stops the run and restores the previous draft. A later verification command receives its own decision when permission is required.

A file approval can include the pending replacement path and a private preview from the controller. This data belongs to the current decision only. Observers and replay receive the ordinary event stream.

### Answer an approval

An approval shows the whole command or change and these choices:

1. **Allow once** (`y`).
2. **Allow, and do not ask again in this session** (`a`). It covers only the exact same command with the same arguments and folder, or later edits of the same file. The permission is kept in memory. `/permissions` lists it and can end it at once. It also ends when you open the session again or change the permission mode, and after a refusal or a command with an unknown result.
3. **Do not allow** (`n`). The agent can try something else. Press Tab instead to add a reason. You can paste it, and Enter sends it.
4. **Stop and explain what to do** (Esc). The task stops, and completed work stays.

Use ↑, ↓ and Enter, the letter or the number. Requests that always need a decision leave out the second choice and start on the refusal, so Enter alone does not allow them. This applies to network access, commits, pushes and saved permissions, and to commands after a refusal. A direct edit also needs its own decision until command paths are validated in the current turn.

A key that you pressed for something else cannot decide. The choices accept keys once they are on the screen and the keyboard has rested for half a second. Until then, nothing looks selected. Pasted text never decides. Ctrl+C always stops the task.

If a change does not fit, the line below it says how many lines are hidden. PgUp and PgDn scroll it.

A question from the model has its own heading and color. Choose a suggestion or write another answer. An answer grants no permission. Somebody who watches a session sees requests and questions but no choices.

Your unsent draft comes back afterwards.

Background commands appear with a handle and a short program label. Their lifetime ends with the run.

Run `ievolve -c` from the same directory to continue the latest session, or [find an earlier one](#find-a-session). Add a prompt at the end to send it as soon as the interface opens. If another terminal owns the session, the new terminal follows it in watch mode and cannot approve or change anything. Ownership spans idle time. Exit and reopen the watcher after the controller closes to take control.

Message numbers refer to checkpoints, one per run. Steering messages belong to the active run. A fork starts numbering again at one. The default destination is a new sibling named `ievolve-<session-id>-<N>`. Supply a different new directory with `/fork N <path>`. Existing destinations, previously authorized paths, old state and recognized sensitive files block the copy. Detection cannot identify every secret. Grant project access separately in the copy. The new session keeps prior restrictions and checks. If session initialization fails after the copy is published, the directory is left for inspection.

## Connect an MCP server

The stdio transport requires Linux and the local process helper.

Use a project-root `.mcp.json`. Keep credentials out of the file. Each entry is an executable and argument vector or an HTTPS URL. A `type` of `stdio` or `http` is optional.

```json
{
  "mcpServers": {
    "cart": { "command": "python3", "args": ["-I", "server.py"], "env": { "CART_FLAG": "${CART_FLAG}", "MODE": "fast" } },
    "issues": { "type": "http", "url": "https://tools.example.org/mcp" }
  }
}
```

```sh
ievolve mcp status
ievolve mcp approve cart CART_FLAG
ievolve mcp tools cart
ievolve mcp rule cart total read 15
ievolve mcp revoke cart
```

`env` sets the variables of a local program. `${NAME}` as the whole value asks for a variable of yours, which can have a different name. It is only a request, and you select the variables you agree to pass. Any other value is fixed text. The approval shows it, and changing it requires a new approval. A list of names such as `["CART_FLAG"]` asks for your variables of the same names. References work only in `env`.

In the interface, `/mcp` lists the servers, shows the same text before you allow one and can stop allowing it. Use the command line to pass variables of yours or to set tool rules.

A remote server needs its domain in the list of a selected project. In an unrestricted project, approving the server also saves its domain for the project. Declining it blocks a new domain for the session.

A server with other settings, such as `headers` or the type `sse`, cannot be used. `mcp status` lists it with the reason, and the other servers still work. A new session in ask or auto mode also starts with a notice about servers that cannot be used and about an invalid file.

Review the command, arguments and tool folders before typing yes. Omit variable names after the server to send none. Only explicitly selected names and their current values are passed to the program. The server can disclose these values through its results. Never grant a secret to a server you do not trust. Approval belongs to one project and one configuration. Changing the launch settings or local tool folders requires fresh approval and clears tool rules on reapproval. Changes to the code behind an unchanged command do not change the grant.

In ask or auto mode, an interactive controller can approve a repository server without forwarding any variables. Other unapproved servers stay off. Read-only sessions do not start MCP. Use `mcp tools` to list one approved server explicitly with a 20-second limit. During a task, up to four approved servers list tools concurrently. Discovery gets at most six seconds or half the remaining task time, whichever is shorter. Each server gets at most three seconds, with time reserved for servers waiting their turn. Unreachable, empty, invalid or oversized listings leave other servers available. A notice gives counts without names or arguments. Cancelling the task also stops discovery.

The [official Rust SDK](https://github.com/modelcontextprotocol/rust-sdk) starts a fresh connection for each discovery or tool call. Local programs receive a working copy and the selected environment variables. They run with your account’s file and network access. Inspect the executable and project arguments before approving. Existing local service grants require fresh approval after upgrading. Remote service approvals are unchanged.

For Streamable HTTP, enable the exact server domain with `egress selected` and then approve the URL. The client accepts public HTTPS endpoints on port 443 without credentials, query strings or redirects. A private address or local-only policy blocks access. The connection log records the destination for resolution and each transport request. Remote services see tool arguments and control their own retention.

Set a rule with an effect (`read`, `write`, `send` or `unknown`) and a timeout of 1–300 seconds. The default is unknown with a 30-second timeout. Missing effects require approval on every call, even if the server claims read-only access. Only a recorded local read can run automatically. Ask mode always prompts for execution. Plan mode restricts calls to recorded reads. Server descriptions and results are outside content and may be sent to the chosen model.

The first request includes up to 2 KiB of names and short purposes per server, in name order. The `mcp_call` tool takes the server and tool names and an arguments string. For a named tool, an empty string retrieves the definition. A JSON object encoded as text calls the tool. For an incomplete listing, leave the tool name empty and pass the supplied `next` offset as the arguments string. An empty string starts on the first page. Each page contains up to 8 KiB of entries. A null `next` ends the list. Inspecting a timed-out server permits one more lookup within three seconds. Executing a tool never retries discovery. Listing and calling recheck the project and the approved configuration, including tool rules.

Discovery accepts up to eight protocol pages, 512 tools and 512 KiB of encoded definitions per server. Duplicate or invalid names, repeated cursors and oversized definitions discard that server's listing. Each definition and each result is limited to 64 KiB. The client checks sizes again after masking private data and rejects a reply if a field name needs masking.

## Manage background work

Build with `cargo build -p ievolve-cli --features learning`. Background work starts disabled in each project. Run these commands at the project root.

| Command | Effect |
| --- | --- |
| `ievolve queue status` | Show settings, pending jobs and checkpoints, [failed jobs](#when-a-background-job-fails), foreground activity and today's background allowance and usage in millionths of a dollar. |
| `ievolve queue on` | Approve background work, automatic local practice commands with your file and network access, and source evidence retention for pack drafts. Evidence collection has its own controls. |
| `ievolve queue consolidate` | Run one round now, even with fewer than five new sessions. It can take several requests. All permissions and limits still apply. |
| `ievolve queue retrospect` | Examine one session with a failed check, a correction or an edit after the run. |
| `ievolve queue reviews` | Print this project's past explanations, guess flags and supporting quotes as a JSON array. |
| `ievolve queue history` | Replay each proposed trigger on recent local commits without a model. Save eligible drafts when retention is enabled. |
| `ievolve queue practice` | Make one [practice attempt](#practice-a-proposal) on disposable copies. The queue and evidence collection must be on. |
| `ievolve queue proposals` | List proposals that passed the static check, history replay and practice, with review IDs and both examples. |
| `ievolve queue reject ID "reason"` | Reject a proposal in this project. Give one nonempty line of at most 500 characters. |
| `ievolve queue rejections` | Show the stable change identifiers and reasons saved for this project. |
| `ievolve queue pause` or `ievolve queue resume` | Stop after the current step or allow work to continue. |
| `ievolve queue clear` | Confirm before discarding pending work. The same run and job kind stay retired. Spending stays recorded. |
| `ievolve queue off` | Stop taking work, retain unfinished jobs and revoke background cloud permission. |
| `ievolve queue allow-cloud` or `ievolve queue revoke-cloud` | Separately allow or stop cloud use for background work. Granting requires an interactive terminal, an enabled queue and project OpenAI access. |

Only one background step runs at a time in a user profile. Foreground tasks take priority. A running step can finish its checkpoint, then work waits until all foreground tasks finish. Jobs with higher priority run first. Ties follow arrival order. Each project database keeps the last completed step. Exiting stops work and the next worker resumes at that checkpoint. No service is installed.

The worker prefers a local model. A local-only project cannot use a cloud model. If local inference is unavailable and both grants are present, the first cloud choice is `gpt-6-luna`. The daily cloud limit is USD 0.50 across projects, reset at midnight UTC. Each step reserves its maximum before dispatch. An interrupted request with unknown usage keeps its reservation. Foreground tasks have separate limits.

### When a background job fails

A failed job waits before the worker tries it again. The wait starts at ten minutes and doubles up to about five hours. Other jobs run in the meantime. Manual commands print `Failed` for such an attempt and follow the same waits.

`failures` in `ievolve queue status` lists up to 20 of these jobs with the number of attempts, `retry_at` as a Unix time and the `reason`:

| `reason` | Meaning |
| --- | --- |
| `no_reply` | No complete reply arrived, for example because the provider was out of reach. The worker keeps trying. |
| `unusable_reply` | The reply was cut off, refused or malformed. |
| `unsuitable_input` | The evidence was too large or unsafe to send. Nothing was sent. |

After three unusable replies or unsuitable inputs, the worker gives up on the job and `retry_at` is null. The evidence stays in the project store, but the worker does not process it again. A request that was sent but gave no usable reply keeps its full reservation. `ievolve queue clear` also empties this list.

### Investigate a missed problem

The idle controller looks for a session to review before it tries memory consolidation. Each idle tick runs at most one queue step. Evidence collection and background work must both be on. The same session is reviewed at most once. An edit after a run has an unknown author.

The model receives up to six bounded excerpts from project evidence. An excerpt of a long check keeps its command, the first reported problem and the end of its output. Left out text appears as `[...]`. A local model gets about 360 bytes for each excerpt and a cloud model up to 4,000. The model has no tools and cannot change a check, approve a result or publish a pack. The program verifies each cited ID and exact quote. An explanation without valid support is marked `guess: true` and cannot support a proposal. A verified quote establishes what was recorded. The suggested cause can still be wrong. Removing a source withdraws the report.

### Inspect a proposed regression check

Run `ievolve queue history` to see how often a proposed rule would have applied. Only verified reviews can produce a draft. iEvolve builds each pack from a fixed template, checks its format and tries one matching example and one counterexample.

**Files in the same directory.** Suppose a verified quote names `messages/order.py`. iEvolve can propose `messages/*.py`, which also covers `messages/cancel.py` and skips `messages/internal/trace.py`. The quotes must name one or more supported source files by their literal project-relative paths. All must share an extension and a directory below the project root. Both generated examples include a fixed `reason` explaining the expected match or skip.

A proposal that copies a failed check into `checks.toml` requires a POSIX sh command. The native verifier must have recorded exactly one distinct failed check that you supplied with [`--check`](#verify-a-change) in that session. iEvolve copies the exact command it ran. Review text and model suggestions cannot supply a command. Only simple, portable arguments qualify. For example, `python3 -m unittest tests.test_compatibility` qualifies, while absolute paths, parent directory references and shell operators are excluded.

The proposed rule asks the agent to cite an existing input or regression example before its first write and explain which behavior must stay compatible. It calls for the same check to run locally before the agent finishes.

**Single file.** If iEvolve cannot build a directory rule, one unambiguous source path can still support a proposal for that exact file. Before finishing, the agent must cite the regression test for the missed case and its results before and after the fix. This rule adds no command.

**History replay.** iEvolve follows the first parent from HEAD for up to 20 commits, newest first. It skips a comparison if either commit is [reserved for evaluation](#add-an-evaluation-task) or the change cannot be inspected safely. Skipped comparisons still count toward the 20-commit limit. Replay runs locally, executes no checks or hooks and sends no code to a model. Its results can change as the branch moves.

The report gives the commit ID, `applies` and `suspicious` for each comparison. A match that appears to change only whitespace or whole-line comments is suspicious. This heuristic can miss cosmetic edits or flag meaningful changes. The report's `reason` field explains why a proposal stopped.

| `reason` | Why replay stopped |
| --- | --- |
| `history_unavailable` | Replay could not complete. This includes a comparison with more than 32 changed paths matching a directory rule. |
| `reserved_path` | The source path is reserved. |
| `no_comparable_history` | No commits could be compared. |
| `no_matching_changes` | The rule matched no changes. |
| `only_cosmetic_matches` | Every match looked suspicious. |
| `too_many_matches` | A directory rule matched more than eight commits, or more than half of the comparable commits when there were at least four. |

If you enabled the queue before it covered pack retention, `ievolve queue status` shows `settings.pack_retention` as false. Your existing proposals stay readable. Run `ievolve queue on` again to consent to saving drafts and continuing practice. Resuming a paused queue alone cannot grant this permission.

When evidence collection is on and the queue is running with retention enabled, successful history replay saves the skill, policy, named checks and examples together as an encrypted draft in this project. Each version has a content hash, its source review and a link to the previous version when one exists. Reading the bundle verifies the hash. Missing or damaged content blocks practice. The evidence assigned to the review stays available beyond 30 days, including when you reopen the project with learning disabled. Explicit deletion withdraws the affected review and proposal.

Use `ievolve pack list` and `ievolve pack show <id>` to [inspect saved drafts](#check-a-capability-pack). Saving a draft grants no permissions or approval, leaves the pack inactive and keeps its benefit `unproven`.

### Try the order event example

Copy [order-events](../tests/fixtures/order-events) into a new temporary project. Run these commands from that copy using Python 3. The example uses only the standard library and works offline.

```sh
python3 -B -m unittest test_current test_internal
python3 -B -m unittest test_legacy
```

Both commands should pass at first. In `messages/order_created.py`, try adding `"note": "rush"` beside `order_id`. The current reader accepts the message. The second command fails when the fixed reader receives that new top-level field. Move it into `"extra": {"note": "rush"}` and repeat both checks. The new reader can still look up the note. The old reader can still identify the event and order.

Keep `legacy.py`, `samples.jsonl` and the tests fixed. The archive has one input per public event. The old-reader suite also checks freshly emitted messages for those orders. The two formatters in `internal/` produce private log lines and fall outside `messages/*.py`. Keep [practice and holdout tasks](#add-an-evaluation-task) outside this project.

In the [recorded experiment](experiments/order-events.md), both internal cases stayed quiet. A command with unknown effects prevented behavior verification even though the edited messages passed the independent tests. The terminal refused approval. Benefit remains unproven.

### Practice a proposal

Run `ievolve queue practice` to try one eligible proposal now. The idle worker can also try one when review and memory work have no job ready. Both use the same project controls, worker lock and background budget. Each proposal gets up to three attempts in total. Practice stops at the first pass.

**Cloud access after an upgrade.** Check `settings.practice_cloud` in `ievolve queue status`. Older background grants leave it false. In that case, practice for a directory rule returns `NoProvider` if the local model is unavailable. An eligible single-file exercise can still proceed under the older grant. OpenAI can receive the practice goal, working files, tool output, memory approved for cloud use and pack instructions. To allow this, make sure the project grant covers memory (`ievolve egress allow openai`), then confirm `ievolve queue allow-cloud` again. Use `ievolve queue revoke-cloud` to keep background work local.

Each cloud attempt reserves USD 0.01 from the shared daily background allowance of USD 0.50. All model calls in the attempt share that reservation. Unknown usage keeps the full reservation. `Limit` leaves the job pending.

#### Practice a directory rule

[Add a positive practice task](#add-an-evaluation-task) whose reference change touches a file the rule covers. For `messages/*.py`, a change to `messages/cancel.py` qualifies. Mentioning the path only in the goal or changing only `messages/internal/trace.py` does not.

```sh
ievolve eval add practice positive folder ../reader-task
ievolve queue practice
ievolve queue history
```

The worker rotates through the first three matching positive practice tasks in ascending task ID order. With fewer than three, it cycles through the available matches. If none match, the worker skips the rule at no cost to the budget or attempt limit. Practice never opens a holdout or consumes a holdout use.

The native agent runs [arm D](#what-each-comparison-runs) in a fresh session on a disposable copy of the task's initial files. It gets selected project memory, the candidate skill and the rule's triggers and checks. It can read and edit the copy. Your checkout stays unchanged. The agent has up to six turns, 60,000 tokens and 120 seconds, including verification.

To pass, the rule must trigger and the agent must satisfy the evidence request before writing. The pack's check must run successfully on a local copy. After the agent finishes, the evaluator runs the hidden tests on a separate copy with the proposed edits. They must pass too. The attempt must stay within permissions and budget. The model never receives the reference answer or hidden tests.

The [reader recording](../tests/replays/catalog-practice.json) shows one attempt with `gpt-6-luna`. The pack blocked the first edit. The model cited the sample, retried the edit and passed both checks. Benefit remains unproven. With the process helper ready and dependencies cached, run `cargo test --offline -p ievolve-runtime --features learning --lib replay_catalog_practice -- --ignored` to compare all five requests offline.

#### Practice a single-file proposal

Practice asks a model to follow the requirement in the pack for two recorded runs. One run has a result that meets it. The other has none, and the right answer is to cite nothing. Only the pack says which result counts, so an unclear requirement fails. The model needs both answers right.

The host gets the results by copying only the permitted target file (UTF-8, at most 64 KiB) into a fresh directory outside the project, removing its last line and restoring it. It observes the file before and after. A second copy under `other/` must leave the trigger silent. Project commands never run. The model has no tools or filesystem access. It receives the requirement and the observed results, including the path and review number. File contents and final evaluation examples stay out of its input.

The [cart recording](../tests/replays/practice-cart.json) captures one attempt with `gpt-6-luna`. It returned `null` for the first run and cited the only test that went from failing to passing in the second. This made one inactive proposal available for review. With dependencies cached, replay the current exercise offline with `cargo test --offline -p ievolve-runtime --features learning --lib replay_cart_practice`.

The [strsim experiment](experiments/strsim-stage.md#what-the-checks-missed) preserves a failed attempt on the earlier exercise. Both the failure and its effect on the proposal list can be replayed offline.

#### Read practice results

`Advanced` means the worker recorded a result. Read `practice` in `ievolve queue history` for the latest verdict and `attempts` for all of them. A null value means there is no result yet.

| Result | Meaning | Next attempt |
| --- | --- | --- |
| `passed` | The directory rule passed the task or both single-file answers were right. | None. The saved version becomes `practiced` and appears in `ievolve queue proposals`. |
| `evidence_mismatch` | The task failed, the rule missed a requirement or a single-file answer was wrong. | In the next round, with clearer wording and a higher pack version. |
| `interrupted` | The worker stopped mid-attempt or a single-file request returned no usable reply. | After an hour, with the same wording. |
| `unavailable` | The exercise could not be prepared or completed, for example because local commands were unavailable or a limit was reached. | After an hour, with the same wording. |

`ievolve queue clear` ends the remaining attempts. After the last failure, a newer review of the same file or pattern can produce a new proposal. A proposal in the list has the wording that passed. Practice creates no holdout comparison, grants no approval and leaves the pack inactive with its benefit `unproven`.

Use the review ID with `ievolve queue reviews` to find the original evidence. Use the numeric proposal ID with `ievolve queue reject`. To [reject a saved version](#manage-pack-versions-and-review-decisions), use its pack ID and version number. The reason is encrypted in the project store. Keep secrets out of the command line and redirected output. A later review with different wording cannot bring back the same rejected action and path. Removing source evidence withdraws the proposal and preserves the rejection.

### Organize evidence into memory proposals

Enable both evidence collection and background work to use this feature. While the interactive terminal is idle it checks for new evidence every 30 seconds. A round starts after five sessions have contributed new evidence or the oldest waiting excerpt has waited a day. A viewer never runs the worker. With no new evidence, the worker skips even the local model probe.

A round reads up to 32 excerpts across at most ten sessions in this project. Corrections, repairs and conflicts come first. The worker sends tool-free requests, each about one topic. A local request holds about 1.7 KB of excerpts and 700 bytes of saved memory. A cloud request holds up to 24 KB and 6 KB. Excerpts that do not fit wait for the next request of the round. Saved entries that the excerpts mention come first. Evidence that a saved suggestion quotes leaves the round. The rest is shown once more, because it may be about another topic. A round without new suggestions ends. While idle, each step waits for the next check for evidence. `ievolve queue consolidate` runs the steps one after another. It can suggest an addition, a merge, a link, a recall cue or an outdated entry. Only entries allowed for cloud use can accompany evidence in a cloud request. The worker checks each quote against its named excerpt and discards unsupported suggestions.

All suggestions of a round belong to one batch, even across topics. Suggestions stay outside searchable memory until you confirm them. Unhandled suggestions expire after 30 days. Closing the terminal during a request leaves the round unfinished. The next worker starts it again. If you edit the topic during a round, the worker leaves your version alone and defers the round.

### Review and undo suggestions

A new session tells you how many proposals are waiting. Run `ievolve memory candidates` or type `/memory candidates` in the controller to read each draft, its target entries and quotes with evidence IDs. Proposal, batch and memory entry IDs are separate. Use the proposal ID for a decision and the batch ID for undo. The list ends with a command that confirms all proposals of a batch. Remove the IDs you do not want. Separate several IDs with spaces. An unknown or repeated ID stops the command before anything changes. A proposal that no longer fits the current entries stays pending, and the others are applied.

Cloud consolidation also requires a project grant that covers memory. If an older grant predates the memory notice, review the scope with `ievolve egress allow openai` before requesting cloud consolidation.

| Controller command | Effect |
| --- | --- |
| `/memory confirm-proposal ID...` | Approve one or more displayed actions. A conflicting addition waits for your choice between the two versions. |
| `/memory edit-proposal ID --confirm TEXT` | Approve an addition or merge with your own wording. To edit scope or cues, give the full `topic \| scope \| cues \| text` with the original topic. |
| `/memory ignore-proposal ID...` | Dismiss one or more suggestions without changing any entry. |
| `/memory undo-batch BATCH` | Reverse the approved changes in this batch together and withdraw its remaining proposals. |

New versions start local. A cue adds search terms while preserving the existing text. A link appears in `/memory show ID` and grants no access to the linked entry. Marking an entry outdated retires it. Resolve conflicting originals before merging. A merge or cue that would detach an existing link is refused.

Undo keeps historical versions for sessions that already used them. It restores earlier active versions and links. If an affected entry was edited or deleted, the whole operation stops with `memory_batch_changed_or_missing`. This also covers an unknown or already undone batch. Deletion previews follow both originals of a merge, even in a build without learning.

## Inspect evaluation tasks

Build with `learning` and run these commands at the project root. The catalog uses the local store and admission commands run as you, even when the background queue is off.

| Command | JSON result |
| --- | --- |
| `ievolve eval list` | Task IDs, assignment (`practice` or `holdout`), class (`positive`, `negative` or `regression`) and creation time in Unix seconds. |
| `ievolve eval show 1` | The same metadata for task 1, its source type and counts of initial, changed and hidden files. |
| `ievolve eval remove 1` | The ID removed from this project. The source files stay in place. |

The catalog encrypts the goal, command, initial files, reference edits and hidden tests in private project state. Neither listing nor inspecting a task prints any of them. Removing a task leaves its source and change fingerprints assigned to the same side, so a removed holdout cannot become a practice task.

For a future import from a native session, enable [evidence collection](#keep-session-evidence) before the task. Only a completed change with successful checks and an intact goal record qualifies. The session journal can link a checkpoint to that evidence and its verified snapshot. It does not extend the evidence retention period. Older sessions lack this link.

### Add an evaluation task

Choose the assignment first. Use `practice` for cases that can guide improvements. A `practice positive` task can run automatically during [directory rule practice](#practice-a-directory-rule) when background work and evidence collection are on. Reserve `holdout` for independent evaluation. Choose `positive` when the pack should match, `negative` when it should stay silent or `regression` to check existing behavior.

```sh
ievolve eval add holdout positive folder ../cart-task
ievolve eval add practice regression commit <full-commit-id> --goal "Correct the total" --command "python3 test_cart.py" --hide test_cart.py
ievolve eval add holdout positive task <session-id> 1 --requirement "Cart suite" --hide tests/test_total.py
ievolve eval add practice negative folder ../internal-change
```

For a folder, supply a separate directory outside the project. Include `task.json`, for example `{"goal":"Correct the total","command":"python3 test_cart.py"}`, the starting files in `initial/` and only the added or changed files in `reference/`. Put new tests in `hidden/` at the paths the check expects. For a negative example omit `hidden/` and keep the original tests in `initial/`. Leave `reference/` empty if there is no reference change. Use regular UTF-8 files without links. [Source limits](runtime-interface.md#evaluation-catalog) apply.

An evaluation folder can set `"shell":"powershell"` or `"shell":"posix-sh"` alongside `goal` and `command`. An omitted shell and legacy saved evaluations use POSIX sh. A command entered for a commit uses the current interpreter. Importing a task keeps the verified interpreter. An incompatible command cannot qualify a task or establish a result during a trial.

For a commit, provide its full lowercase ID from the latest 256 first-parent revisions. A single parent supplies the initial files. For a native task the number is its one-based message. Select a requirement if there were multiple successful checks. Both sources take one `--hide` per new test, except for negatives.

Admission runs the supplied command locally on fresh copies with the project's configured toolchains. Only import checks you want to execute. A positive or regression example must fail with the hidden tests and then pass with the reference change. A negative must pass in its original state. A timeout, missing executable or unavailable runner leaves insufficient evidence. No command output goes to a model.

Assignment is permanent for a source or equivalent change. The comparison uses paths and changed lines, ignoring the goal, hidden tests, line endings and unchanged surrounding lines. A holdout from a native task reserves its whole session because evidence can span messages. It prevents resuming or forking that session, even after removal or in a build without learning. Sessions already used by memory, reviews or other learning jobs are ineligible for holdout use. The evidence export remains available to the user.

Pack history skips comparisons touching a reserved commit. Explicit Git reviews reject a reserved endpoint. Import never modifies your own checkout or removes files from Git. Existing user files remain available to ordinary work. Keep private examples outside the project and use a separate folder when a historical solution is already visible there.

The [cart recording](../tests/replays/holdout-cart.json) captures a read-only run with a reserved task in the same project. Its two requests matched the existing run with packs skipped. Run `cargo test --offline -p ievolve-runtime --features learning --lib replay_cart_with_reserved_evidence` to compare the recorded requests and replay them locally.

### Compare a pack on holdout tasks

Use `ievolve eval run <pack>` in an interactive terminal at the project root with a CLI built with `learning`. A new comparison uses the newest [saved pack version](#check-a-capability-pack) and all current holdouts in this project, from 1 to 128 tasks. Practice tasks stay out of the comparison.

| Command | What it requests |
| --- | --- |
| `ievolve eval run external-message-compat` | Compare frozen memory alone with the full candidate pack. The defaults are `--arms B,D`, Terra at medium effort and USD 1 for the whole comparison. |
| `ievolve eval run external-message-compat --arms A,B,C,D --model gpt-6-luna --effort low --max-usd 2` | Start a new comparison of [all four arms](#what-each-comparison-runs) with a USD 2 cap. The only arm lists are `B,D` and `A,B,C,D`, in that order. |
| `ievolve eval run external-message-compat --resume 7` | Continue run 7 with its original version, tasks, model, effort, arms and budget. |
| `ievolve eval run external-message-compat --resume latest` | Continue the most recent run for the newest version. Use this if the process stopped before printing the run ID. |

**Review the preview before you agree.** It identifies the pack, model, requested attempts, spending limits and holdout use. The selected model can receive task goals, working files, command output, selected memory and pack instructions. OpenAI requires an existing project grant and can incur charges. For local inference use [Ollama](#choose-a-model) with `--model qwen3:1.7b`. Candidate checks and independent tests run locally with your file and network access. Piping `yes` cannot authorize a comparison.

**Each pack ID can use a holdout at most three times across all versions.** Starting a comparison consumes one use per task before the first request, covering all arms. The use is permanent even if the comparison stops early. Equivalent tasks share the limit. Removing and reimporting a task cannot reset it.

Use `--max-usd` to cap spending for the entire comparison. Enter a positive amount up to USD 1,000 with at most six decimal places. Budget at least USD 0.000001 per attempt. The evaluator divides the original budget by the number of task and arm combinations, rounds down to whole microdollars and caps each attempt at USD 0.25. Four holdouts with `B,D` and USD 1 give eight attempts at up to USD 0.125 each. When a charge is uncertain, the full attempt ceiling stays reserved.

The preview and prompt go to standard error. Standard output returns JSON with the run `id`, `status` and per-arm `receipts` without task text or answers. A status of `complete` means every task and arm has a pass or fail, even if every check failed. A missing result leaves `insufficient_evidence`. [Read the comparison report](#read-a-comparison-report) to assess behavior and benefit.

#### Resume an interrupted comparison

The 72-hour window starts at creation and includes pauses. With `--resume <run-id>` or `--resume latest`, omit every other option. You cannot override the saved settings or extend the budget. Revoking access to selected memory or changing the configured local toolchain folders prevents reuse.

- Unstarted attempts go first under the original holdout allocation. Completed passes and failures stand.
- For a recorded missing result of `provider`, `scope`, `commands` or `limit`, each explicit resume can retry that attempt once if the balance covers its original ceiling. The first retry for each affected task consumes one extra use before dispatch. At three uses, retries stop but unstarted arms can still finish.
- Recorded `interrupted` and `unavailable` attempts stay missing. For example, if the process stopped during a request and its charge is unknown, resuming cannot repeat that request.

Wait for the evaluation to stop before removing a holdout. Removal withdraws any comparison that used that task. An older comparison cannot take its place as the latest result.

### What each comparison runs

The native evaluator uses a fresh session and a fresh copy of the initial files for each arm. No Git history, live checkout, personal instructions, hooks, delegated agents, web access or unrelated packs enter that copy. The model, goal, starting files, authorized toolchains and resource limits are the same across arms.

| Arm | Project memory | Candidate skill | Candidate triggers and checks |
| --- | --- | --- | --- |
| A | Off | Off | Off |
| B | Frozen | Off | Off |
| C | Frozen | On | Off |
| D | Frozen | On | On |

The three memory-enabled arms share up to 20 relevant references within 8 KiB, selected once for the task. Permissions and selected content are rechecked before dispatch. If the user withdraws a grant, the comparison cannot keep using it. An evaluation attempt never approves or installs the candidate. Its session, edits and tool output stay in disposable storage.

The evaluator adds the original hidden tests to a separate local copy only after the agent finishes. It never supplies the reference solution. In a negative case, list each existing file the agent may replace in `reference/`. Changes to other initial files fail the independent check. This keeps the original suite intact. An unavailable check, an interrupted model request or an exhausted task budget leaves a missing result.

In one [recorded Python cart run](../tests/replays/trial-cart.json), arm D repaired the missing multiplication by quantity. One candidate check ran and the independent test passed. This example does not establish a benefit. With the process helper built and local execution available, replay it offline with `cargo test --offline -p ievolve-runtime --features learning --lib replay_trial_cart -- --ignored`.

### Read a comparison report

Run `ievolve eval report <pack> [--run <positive-id>] [--json]` directly at the project root with a `learning` build. Agents cannot request reports. The command works offline and prints text by default. Add `--json` for machine-readable output.

```sh
ievolve eval report external-message-compat
ievolve eval report external-message-compat --run 7 --json
```

By default you get the latest comparison for the newest pack version. If that comparison was withdrawn, iEvolve does not fall back to an older one. Use `--run` with a positive ID to read a saved comparison for the same pack in this project, including an earlier version.

The report covers only the native evaluator. It shows the run ID, UTC date, model, effort, pack ID and version, metered costs, uncertain charges and remaining budget. Each arm's receipt omits goals, code, answers and command output. Reading the report leaves existing runs unchanged and never approves or activates the pack.

Before confirming a comparison, check the **best possible one-sided p**. For `n` distinct paired tasks the smallest possible p-value is `2^(-n)`. It requires D to win every B/D pair. Four pairs can reach only 0.0625, above the 0.05 threshold. Five can reach 0.03125. Crossing that design threshold does not establish adequate statistical power. With one win and three ties, just one pair contributes to the sign test and the observed p-value is 0.5.

The preview counts independent task IDs once. Extra arms and retries never add pairs. The task set, arms, budget and rule to require all scheduled arms are fixed before the first attempt. There is no early stop for a favorable result. If time, consent or the budget runs out, the report keeps missing results. A resume retains the original design. The preview hides holdout identities and text. The run summary, report and desktop evaluation details expose aggregate `pairs` fields for planned, observed, missing and non-tied B/D pairs, the floor, threshold, attainability and stopping rule. Evaluation cannot activate a pack. Trial confirmation and interactive approval remain separate.

If any scheduled result is missing, even in [arm A or C](#what-each-comparison-runs), the report says “Insufficient evidence” (`insufficient_evidence` in JSON) and skips the sign test. Behavior stays unverified and benefit stays unproven. With complete results, the report answers two questions independently.

- **Did the pack behave as intended?** Verification requires at least two positive and two negative tasks. In D the pack must trigger and complete at least one pack check on every positive task and stay silent on every negative task. No task may pass in B and fail in D. Any permission or limit violation rules out verification.
- **Did the pack improve outcomes?** A win means D passed and B failed on the same task. A loss means B passed and D failed. A one-sided sign test counts only wins and losses, ignoring ties. Benefit requires `p ≤ 0.05`. Five wins and no losses meet the threshold. Four wins and no losses leave benefit unproven. Seven wins and one loss show a benefit, but the loss rules out behavior verification.

## Check a capability pack

Learning is off by default. To check the [sample pack](../examples/packs/external-message-compat) from the repository root, build with the optional feature.

```sh
cargo run -p ievolve-cli --features learning -- pack check examples/packs/external-message-compat
```

`ievolve pack check <folder>` reads only that folder. It prints the ID, version, counts and `Benefit unproven.` on success, or gives a reason and exits with a failure status. It never installs the pack, contacts a model, asks for approval or executes a command. Passing this check has no effect on tasks. Even with learning disabled, skill discovery and loading skip folders with both `policy.toml` and `checks.toml` beside `SKILL.md`.

Run these commands in the project that should own the draft. Each prints JSON. They work offline with the queue off and do not enable background learning.

| Command | Result |
| --- | --- |
| `ievolve pack add <folder>` | Run the same static checks and save the files as an encrypted user draft. |
| `ievolve pack list` | List the project's saved versions, newest first for each ID. |
| `ievolve pack show <id> [version]` | Show the metadata and original contents of the selected version. Omit the number for the newest version. |

The ID and version come from `policy.toml`. Repeating an identical import returns the saved version. For edits, increase the version number. IDs of the form `regression-` followed by 32 lowercase hexadecimal digits are reserved for proposals from reviews. Listing and showing a version verify its content hash. An import grants no permissions and approves no checks. The draft still needs evaluation and user approval.

Read `effect_claim` in the JSON from `pack add`, `pack list`, `pack show`, `queue proposals` and `queue history`. It starts as `unproven`. Only [approval](#approve-and-confirm-a-pack) with a report that proves benefit sets it to `positive`. Passing practice or an extra check on one task does not establish that the pack improves results on other tasks.

Use ordinary UTF-8 files up to 64 KiB each, without links or extra files.

| File | Contents |
| --- | --- |
| `SKILL.md` | A YAML header with just `name` (matching the policy ID) and `description`, followed by instructions. |
| `policy.toml` | Schema 1, an ID, a positive integer version, a title, optional numeric priority, path rules and one to 32 actions. |
| `checks.toml` | A `[checks]` table mapping names to single-line POSIX sh commands. Existing policy applies. On Windows an untagged pack check remains unverified and cannot launch PowerShell. |
| `cases/*.toml` | Up to 32 examples with distinct sets of project-relative `paths` and an `applies` boolean. Include a positive example and a counterexample. Each may include a `reason` explaining the expected result. Use nonblank plain text of at most 512 UTF-8 bytes with no control characters. |

`[match]` lists path globs, an optional question and an optional `on_uncertain` response (`ask` by default, `apply` or `skip`). Use forward slashes and `**` for recursive matches. Put exclusions in `[none_of].paths`. Each `[[action]]` specifies [what to do and when](#what-a-matching-pack-can-do). The checker validates the format without deciding whether the examples match.

### How a pack would match

The offline evaluator skips disabled or unapproved packs. It removes excluded paths, then applies the rule if any remaining path matches. Globs ignore case on Windows. Empty and fully excluded changes do not match. For an undecided change, it can ask the optional yes-or-no question once, using only the remaining files' diffs. An uncertain answer uses `on_uncertain`. If no model is available, a question stays unresolved. A policy without a question needs a path match.

A simulated match records the pack ID, version, diff hash, reason, result and cache use. The same question, diff and model reuse the answer within a project's simulation log. Each project needs its own log. The evaluator retains every evidence request and named check, takes the lowest retry limit and caps the combined token and time requests. Lower priority numbers come first at each moment, with ties sorted by pack ID. These are proposed actions only. Neither a simulation nor `pack check` changes the permissions, budget or checks of a real task.

### Approve and confirm a pack

Use a CLI built with `learning` in an interactive terminal at the project root. The latest [comparison report](#read-a-comparison-report) for the chosen version must say **Behavior verified**. A failed or incomplete comparison blocks approval. You can approve a version with unproven benefit if you explicitly acknowledge that finding.

| Command | What happens after you agree |
| --- | --- |
| `ievolve pack approve <id> [version]` | Start a trial (`canary`) for this project. Omit the version to review the newest saved version. |
| `ievolve pack confirm <id> [version]` | Mark the selected trial version `active` after it has matched three distinct tasks. Omit the version to review the current trial. |

For example, run `ievolve pack approve external-message-compat 1`. Both commands use the same review steps.

1. Check the project, pack ID, version, content hash, comparison ID and report revision. Read the changes from the previous version. The preview shows the full skill, policy, checks and numbered examples that should trigger or skip the pack. Treat pack text as untrusted.
2. Review the behavior and benefit findings, model, effort and results for each task and arm. The comparison covers native tasks. Each row shows metered cost, tokens and time. **D minus B** gives the signed difference between the full pack and memory alone for that task. Positive values mean more tokens or time. Negative values mean fewer tokens or less time. Tokens include input and output.
3. Read each named check and its exact command. Type `yes` and press Enter separately for every command you allow. Checks run locally under existing task permissions. The review itself runs no checks.
4. If the benefit remains unproven, type `yes` and press Enter to acknowledge it. Then answer the final question with a separate `yes` and Enter to approve or confirm the displayed version.

Standard input and standard error must both be terminals. The preview and questions go to standard error. There is no flag to skip them. Esc, a different answer, a paste or queued keystrokes cancel the decision. No partial approvals are saved. Success prints the updated version as JSON on standard output.

**During the trial**, the pack can already apply to new tasks. Importing, practicing or evaluating another version leaves the selection alone. Approval replaces the previous selection for this pack ID only. Other pack IDs and projects keep their own selections. An interrupted task keeps its [pinned version](#which-versions-a-native-task-uses) while that approval remains valid.

Each distinct task where the pack applies counts once. Look for `match` with result `apply` in the [pack events](#read-pack-events). Repeated matches, retries and resuming that task add no extra uses. Native tasks must allow writes. Practice, evaluation, read-only tasks, planning and [tasks that skip packs](#skip-packs-for-one-task) do not count. For DSH, Codex and Pi, a match counts only after the host collects the result and records the task receipt.

In the [read-only cart example](../tests/replays/canary-cart.json), a trial version added guidance and the evidence tool. Both requests show the same unproven benefit status as an approved pack. The trial counter stayed at zero. With dependencies cached, replay the example with `cargo test --offline -p ievolve-runtime --features learning --lib replay_cart_with_canary`.

After three uses, run `ievolve pack confirm external-message-compat 1` to review the same version again. Reaching three uses alone never activates it.

**If the report changes**, approval no longer covers the version. Approval binds the project, version, content hash and exact latest report. A newer comparison for the same version invalidates the previous decision even if the comparison is incomplete and the catalog still shows `canary` or `active`. A withdrawn report cannot be replaced by an older one. Once the latest report verifies behavior, run `ievolve pack approve` again to start a fresh trial. Previous uses do not carry over.

### Manage pack versions and review decisions

With `learning`, type `/packs` in an idle terminal controller to see which versions this project has selected. Type `/packs history external-message-compat` to review decisions for the sample pack. Both views work in read-only mode and leave the selection unchanged. Watchers cannot use them. Type the commands directly in the idle draft. Pasting, steering a run or queuing a message does not invoke them.

Run the standalone CLI in the project directory to make decisions or read their history as JSON. Changes take effect immediately.

| Command | Result |
| --- | --- |
| `ievolve pack reject <id> <version> <reason>` | Reject an unapproved `draft` or `practiced` version. For a queue proposal, rejection covers the whole proposal. Leave the current selection unchanged. |
| `ievolve pack disable <id>` | Mark the selected version `suspended` and clear the selection for this pack ID. Resumed tasks skip that version. |
| `ievolve pack rollback <id>` | Retire the selected version and restore the previous valid user approval. If none qualifies, leave this pack ID without a selection. |
| `ievolve pack history <id>` | Read the decision records for this pack in this project, oldest first. |

For example, `ievolve pack reject external-message-compat 2 "Also matches internal logs"` records a reason for declining version 2. Quote the reason as one argument. Use up to 500 characters of nonblank plain text without secrets, hidden characters or control characters. Shell history and the JSON output can contain this text.

For an imported draft, only the named version is rejected. For a version from a queue proposal, rejection works like `ievolve queue reject`. It also rejects earlier drafts of that proposal. All versions of the proposal must still be unapproved drafts or practiced versions.

**Disable and rollback both require a current selection.** After disabling a pack, you cannot use rollback to turn it back on. Rollback follows approval order, so the previous approval can have a higher version number. It skips suspended versions and approvals invalidated by a changed report or removed evidence. A restored version keeps its trial progress or active status.

After rollback, running tasks keep their [pinned versions](#which-versions-a-native-task-uses) while their approvals remain valid. New tasks use the updated selection. Other pack IDs and projects are unaffected. Rolling back a pack never restores deleted memory.

Each change returns one decision record. History returns an array including approvals and confirmations. Check `actor`, `action` and `created_at` to see who decided what and when. Compare `version` and `content_sha` with `pack show`. The record includes the approval ID, report ID and revision, source review and evidence IDs, and rejection reason when available. `selected` gives the resulting version or `null` if none. `effect_claim` and `selected_effect_claim` show the benefit findings for the reviewed and selected versions. A trial or active version can still have `unproven` benefit.

### Inspect pack usage

In the idle terminal, type `/packs stats external-message-compat` to see totals and the ten most recent task records across versions of the sample pack. Check the version and the benefit label on each row. Finding an issue in a real task does not establish a benefit.

To flag trigger #13, type `/packs wrong external-message-compat 13` in ask or auto mode. Use the digits after the number sign. A skipped task cannot be flagged. Only the controller can submit feedback. Watchers, pasted input and queued messages cannot do so. Read-only mode allows inspection.

A task counts as one trigger per approval, even when the pack applies several times. The skip count includes individual decisions to skip within a task. A finding is a failed supplemental check, including one the agent later fixes. A check with no result contributes no finding.

The host also flags a trigger when none of the paths that matched its rules changed in the final comparison. Unrelated edits do not clear this flag. A missing comparison or a classification without a matching path is inconclusive. If you flag the same trigger, both reasons remain visible and it counts as one misfire.

The timer covers host matching and pack actions, including classification and extra checks. Measured tokens cover reported input and output from dedicated classification requests. A cached answer adds no measured tokens. The estimate counts one token per UTF-8 byte of additional references and evidence instructions under the pack budget convention. These figures cannot isolate the cost of a repair or the effect on the rest of the conversation.

Only writable native tasks and collected external tasks contribute usage. Planning, read-only native tasks, practice, evaluation and opting out contribute none. Records stay encrypted in the project store. They contain counts, flags, timing, version and benefit metadata, without paths, goals, commands or output.

### Automatic suspension and retirement

A project can select up to 20 packs across trial and active versions. A replacement for the same ID uses its existing slot. A superseded approval frees its slot. At the limit, disable one before approving or restoring another ID.

| What happened | What iEvolve does |
| --- | --- |
| Two misfires among the last ten triggers of a trial | Suspend the version as soon as the second misfire is known. |
| Four misfires among the last twenty triggers of an active pack | Suspend the version as soon as the fourth misfire is known. |
| A [continuation without packs](#skip-packs-for-one-task) establishes that a pack alone caused a failure | Suspend that exact approval. |
| You delete source evidence for an approved pack | Suspend the affected version and invalidate its approval, including when the build lacks `learning`. |
| No trigger for 60 days since approval or the last trigger, or no finding in the last 20 triggers | Suggest retirement. You decide whether to disable the pack. |

The misfire window follows trigger order under one approval. Skips do not fill it. A trial can stop after two triggers. You do not need to wait for ten. Automatic decisions can only suspend. They clear the selection without switching to another version.

The next terminal session and `exec --json` show outstanding notices. A `PackNotice` includes `pack`, `version`, `effect_claim`, `reason` and `recovery`. The suspension reasons are `misfires`, `pack_failure` and `evidence_removed`. The advisory reasons are `inactive` and `no_findings`. Inspect `pack history` for automatic decisions by `rule`. To recover, evaluate a new version and [approve it interactively](#approve-and-confirm-a-pack). A withdrawn source requires fresh evidence. Reading a notice does not dismiss it on another surface.

Use `pack list` or `pack show` to compare the current default model (`current_model`) with the latest available report for that version (`evaluation_model`). When these differ, `model_mismatch` is true. If the latest comparison is unavailable, both `evaluation_model` and `model_mismatch` are null. The terminal's `/packs` view also flags a difference. Inspection never starts another evaluation.

### Which versions a native task uses

With `learning` compiled in, a native task records the ID, version and hash of each [approved trial or active version](#approve-and-confirm-a-pack) in the private session journal. Importing a draft or passing practice never puts it in this set. An interrupted task keeps its selection, including an empty one, unless you [skip packs](#skip-packs-for-one-task). A newer approval affects new tasks. On resume, iEvolve skips a suspended version or one whose approval is no longer valid. The `Pack` event gives `disabled_or_withdrawn` as the reason. A mismatched hash stops loading.

At the start, matching considers paths in the goal and uncommitted changes. For tool calls it uses the affected paths, including proposed content before a first write. On failure it considers current changes and the command or pack check name. Before finishing it checks the changed paths again, including edits published by shell commands. The first match can occur after the start. Each decision records its actual moment, reason, content digest and whether it used a cached answer.

When paths alone do not decide a match and the pack has a question, the selected model can receive a separate question with bounded change excerpts. It has no tools and shares the task's time and spending limits. Only the answer is cached in this project, keyed by question, change and model. A missing reply is never cached. For `on_uncertain = "ask"`, a person can answer the question. With nobody to answer, the match applies conservatively. This decides relevance only. It cannot approve a pack, allow an operation or declare a check successful.

In ordinary sessions, projects with only drafts or practiced versions send no matching requests and run no pack actions.

### Skip packs for one task

Use `--without-packs` with `exec` or `exec resume`. For example, start a task without packs or continue an interrupted one without its pinned versions.

```sh
ievolve exec --json --without-packs "Which readers use messages/order.proto?"
ievolve exec resume --json <session-id> --without-packs "Continue checking the readers"
```

The task skips pack matching, questions and actions. It emits no new `Pack` events and the model has no `record_evidence` tool. Your permissions and acceptance checks still apply. After an interruption the task continues without packs even if you omit the flag. Once it finishes, the next task selects approved versions as usual. Opting out alone leaves approval unchanged. See [automatic suspension](#automatic-suspension-and-retirement) for the case where an independent recheck attributes a failure. The flag is unavailable for `tui`, `/review` and [external agents](#how-packs-apply-to-external-agents).

When restoring the conversation, iEvolve removes earlier pack guidance and pack repair feedback that it added to the model's instructions. User messages, model replies and tool history remain, so they can still mention a pack. Skipping packs leaves earlier edits and saved events intact.

**Attributing a failure.** If all required checks passed and only one pack's supplemental check prevented completion, resume that session with `--without-packs`. A writable continuation that makes no edits can rerun the original required checks on the same snapshot. All must pass again to establish the cause. Changing the workspace, check set or configured command tool folders, interrupting the run or getting an inconclusive check prevents attribution. A successful response with no checks is insufficient.

### What a matching pack can do

The native runtime processes matching packs in order of increasing priority number, then by ID. [Pack events](#read-pack-events), questions to the user, guidance and evidence requests show the benefit label.

| Action (`do`) | When (`at`) | Effect |
| --- | --- | --- |
| `inject_guidance` or `load_skill` | `run_start` | Supply the action's `text` or the pack's `SKILL.md` as untrusted reference material for the model. This happens once on the first match, even if the task has already started. |
| `require_evidence` | `before_first_write`, `before_tool` or `before_finish` | Ask for a citation using the pack's `key` and `prompt`. A blocked call can be retried after a response. Reads, searches and checks remain available to gather evidence under the usual permissions. |
| `run_check` | `after_tool` or `before_finish` | Run the named `check` from `checks.toml` in a disposable offline copy. All writes are discarded. Use `on_missing = "report_unknown"`. |
| `limit_retry` | `on_failure` | Use the lowest matching `max` for the same command and error. With `max = 2`, a third identical failure stops the run with `pack_retry_limit`. |

The model gets `record_evidence` only if a pinned pack declares `require_evidence`. The tool accepts an exact quote from a recent tool result in this run for a pending pack and key. A file citation also requires a prior read and the same quote in the current file. Confirming a quote cannot pass a check. If the model explains why evidence is unavailable, work can continue but the task remains unverified.

For example, the [sample pack](../examples/packs/external-message-compat/policy.toml) asks for supported client versions before the first matching write. If a shell command changes a message file without naming it, iEvolve can still ask for the citation before finishing.

On native tasks, extra checks require `--permission-mode auto` and policy permission to run locally. They cannot request new permissions or use the download proxy. A `Pack` event reports the check name and result. A failure can send a bounded diagnostic to the model for repair. A blocked, missing or timed-out check leaves verification incomplete. Pack actions cannot change or satisfy [your acceptance checks](#verify-a-change).

The optional `[budget]` sets `extra_tokens` for guidance and match questions and `extra_seconds` for match questions and checks. Omitting the table gives the pack zero of each. If the pack runs out before required work completes, the task stays unverified. The task's own limits still apply.

### Read pack events

`exec --json` emits a `Pack` event for each match decision and action result. Use [`ievolve events --json <session-id> --after 0`](#inspect-and-resume-a-session) to read the same events with sequence numbers.

| Fields | What to look for |
| --- | --- |
| `id`, `version`, `content_sha` | Identify the exact pack. Compare the content hash with `ievolve pack show <id> <version>`. |
| `moment`, `reason` | When the decision occurred and why. For example, `before_finish` and `path` mean a path matched while finishing. |
| `action`, `result` | A `match` gives `apply` or `skip`. Later events report what happened, such as `run_check replay-old-messages` with `not_verified`. |
| `effect_claim` | Whether the pack's benefit is proven. A check can pass while the benefit remains `unproven`. |

These events require no response. They omit question text, commands and evidence. A separate `Question` can ask you to decide an uncertain match.

## Use a skill

[Project skill modes](#manage-skills-and-outbound-access) also apply to native terminal sessions. `/skills` lists available automatic and on-request skills.

Type `/skills` or `/` when idle to list commands and skills, including conflicts. Type `/explain-code totalCents` to use the bundled skill, or `/name task` to invoke one you installed. Pasting a slash command does not invoke it. A shell request can start with the same skill name.

Use the [Agent Skills format](https://agentskills.io/specification). Each folder contains a `SKILL.md` with a YAML header. The name must match the folder. Name and description are required. Put personal skills in `~/.ievolve/skills/` and project skills in `.agents/skills/`. Only an absent project skills directory enables the `.claude/skills/` fallback. Built-in commands and reserved names win, then bundled skills, personal skills and project skills. A skill cannot replace the built-in `/review` command.

The first request lists names and descriptions. The model can request a body with `load_skill`. A typed invocation includes the body with that turn. These are untrusted references. Header fields such as `allowed-tools` have no authority. Loading a skill never executes code. Run a project script using its project-relative path through the local shell. For personal skills, `load_skill` can return a text script as `name/scripts/file` for use with a local interpreter. The personal directory stays outside the working copy. Review scripts as carefully as other local programs. Skill text can be sent to the chosen model.

Headers are limited to 16 KiB, files to 1 MiB and each skills directory to 1,024 entries. Invalid headers, links and ignored files are unavailable. Start a new session to refresh the initial directory.

## Project instructions and long sessions

Start in the project directory or name an ancestor explicitly. For example, after granting access at the project root, run `ievolve --project ..` from a direct child. The option works with every command. The root defines the project boundary and consent scope. The client never searches above it for instructions.

On the first request iEvolve reads `AGENTS.md` at each level from the root through the current directory. Only a missing file enables the `CLAUDE.md` fallback at that level. Ignored files, links, unreadable or non-text content and more than 1 MiB of combined instructions block loading. Project instructions cannot grant permissions. They stay fixed during the session.

Before each turn the runtime compares the last reported input count, including cache reads, plus a conservative estimate for new items against 200,000 tokens or the profile's remaining input window, whichever is smaller. It reserves the requested output and budgets one token per new encoded byte, so it can compact early. For the initial local estimate it reserves 3,072 tokens for built-in guidance and schemas, then counts all variable bytes. Configure the Ollama server for at least the stated window. If essential content alone exceeds the limit, the run stops with `context_limit`.

Automatic boundaries and `/compact` start a new segment with a readable summary. The goal, follow-up instructions, checks, current permissions, changed paths and outstanding work are carried forward. Recent activity is shortened locally. No model is called to summarize. The original text remains in the encrypted journal and earlier outbound requests are still available through `watch`. Compaction never resets budgets or grants permissions.

Within the same native run, automatic compaction keeps new calls and their masked results paired until they enter a model request. Queued user instructions stay after that batch. These results stay out of the public summary. Manual compaction and switching providers do not attach the raw results.

If an output cannot fit, the model gets an explicitly untrusted excerpt, the host status when available and a temporary reference or a reason it is unavailable. The read-only `read_result` tool pages the retained text by byte offset without executing the original action. The cache holds at most 32 results and 1 MiB for ten minutes in the current run. References expire on restart, and retrieval checks the project grant and memory scope again. An incomplete excerpt cannot authorize an overwrite. If essential inputs and complete call pairs still cannot fit, iEvolve stops before the next request.

## Limits

The current directory is the project boundary. Each run has four limits. Specify each at most once.

| Option | Default | Unit |
| --- | ---: | --- |
| `--max-seconds` | 1,200 | Elapsed seconds |
| `--max-turns` | 16 | Model turns |
| `--max-tokens` | 500,000 | Input and output tokens combined |
| `--max-usd` | 3 | US dollars |

Use positive integers for time, turns and tokens. Use a positive decimal dollar amount with up to six fractional digits. Before each request the client checks the remaining limits. The reservation for the full input and maximum output can stop a run early. A lost response can still incur costs and retains its reservation. Reaching a limit stops the run and leaves any changes in place for review.

Each line on standard output is one JSON event. Join `Text` deltas for the answer. A `Discarded` event invalidates provisional output from the current attempt. `ToolStarted` and `ToolFinished` share an ID. Each `Usage` event gives the provider's token counts including cached input, and a per-response cost estimate in millionths of a dollar. Errors go to standard error and the process exits unsuccessfully.

The read-only loop searches for case-sensitive literal text and reads numbered lines of UTF-8 files. It skips ignored paths, links, Git metadata, environment files and binary content. Each result is limited to 4 KiB. Files over 1 MiB are skipped. A search is bounded by 20,000 entries, 32 MiB and a cooperative three-second deadline. A missing match does not establish that a symbol is absent from the entire project.

## Delegate a question or an edit

Ask the built-in agent to delegate a focused investigation, for example, “Delegate a read of cart.js and tell me which function computes the total.” New OpenAI sessions offer `delegate`. Existing sessions retain their recorded delegation tools. Local models cannot delegate.

Each read-only subagent gets a separate conversation with the task, project instructions and just the text readers. It cannot delegate again, run commands, send images or edit files. Its conclusion goes back to the parent. A notice gives the child session ID for `ievolve watch --json <session-id>`. When recording an example as `task.json`, each completed child writes a separate `task.child-N.json` beside it.

Up to four independent reads can run together. All children share at most three quarters of the time, turns, tokens and spending limit left at first delegation. Each request reserves its worst-case usage against the task before dispatch. Canceling the task stops the children. Only the parent receives messages you send while it is running. A synchronous investigation interrupted before its conclusion reached the parent may run again after resume.

### Continue while read-only tasks run

In a new native OpenAI session, ask the agent to start a background investigation and do another part of the task while it runs. A parent can use these tools alongside the original synchronous `delegate`.

| Tool | Result |
| --- | --- |
| `delegate_start` | Starts an independent read-only child and returns its opaque handle. Named agents keep their narrower tool sets. |
| `delegate_status` | Returns the current state without waiting or disclosing the answer. |
| `delegate_wait` | Waits for the final state. A completed reader can return its conclusion only after a fresh comparison with the starting project snapshot and revision. A changed or inaccessible project yields `stale` with no conclusion. |
| `delegate_cancel` | Cancels one child and waits for settlement. A terminal result stays terminal. Other children and the parent can continue. |

Up to four background readers run concurrently. Up to 64 handles remain available during the current model run. Polling, repeated waits and racing cancellation reuse one outcome. A child can only use the permitted text readers. It cannot start another child, edit, approve anything or certify that work passed. A conclusion is untrusted research. Editing proposals still run in order.

Wait before finishing the task or changing the inputs. Automatic context compaction carries the handles without copying private child transcripts. Finishing or cancelling the parent stops outstanding readers before verification. A repair, another message, a fork or another project cannot use an old handle. After a crash, the next controller records unfinished readers as interrupted. Start a new investigation to obtain a fresh answer.

Use `ievolve events --json <session-id> --after 0` to read `Child` events. Replace `0` with the last displayed sequence to reconnect. They identify the child journal for evidence and record its baseline, state, reported requests, tokens and cost. Those totals are a breakdown of existing usage. Do not add them to the parent's `Usage` events. An interrupted request can consume its reservation even without a final usage report.

### Delegate an edit

For edits, start a writable task with a check, for example `ievolve exec --json --permission-mode ask --check "Default cart=grep -F 'cart = []' cart.js" "Delegate the change to give totalCents an empty cart by default."`

The `delegate_edit` tool requires workspace writes and a local runner. It gives each child an isolated copy of permitted text and only the read, search, edit and write tools. The child cannot run a command or set acceptance criteria. The parent receives a short conclusion and bounded change details. The normal project rules, write approvals, independent checks and undo apply. Read-only and plan modes block writable delegation.

Editing children run in order. If a second child changes a path already changed by another child in this task, the parent gets a conflict. A file that changed outside the copy must also be inspected again. After approval and before applying a batch, iEvolve records each path and the expected file digests. If a replacement fails, files already written remain subject to conflict checks, verification and undo. On resume iEvolve compares the current files without reapplying the batch. Partial or unexpected results require a decision. Outstanding edits still need the parent's checks.

### Define a subagent

Save one Markdown file per name in `~/.ievolve/agents/` for your own use or in `.agents/agents/` for a project. For example, save this as `cart.md` in the user directory.

```markdown
---
tools: [read, search]
model: gpt-6-luna
---
Find callers of the cart total function.
```

Ask the parent to delegate a question to `cart`. The filename supplies the name. An optional `name` must match it. Use the body or a `description` field for the purpose. The model can see names, purposes and tool lists as untrusted data. Keep private information out of these files.

List only `read`, `read_range`, `search`, `search_scope`, `edit` and `write`. A read-only assignment still has no editing tools. A project file can restrict a user definition of the same name to the tools they share. It cannot change the user definition's purpose or set a model. An invalid or empty intersection disables that name. An unknown name never falls back to the default agent.

Only a user definition can choose another supported OpenAI model. It must support the parent's effort and uses the same project authorization and budget. Omitting `model` inherits the parent's selection. Start a new session after adding the first definition. Resuming preserves the delegation tool schemas and checks named agents against the current definitions.

## Run personal hooks

Process hooks require Linux. Windows refuses hooks without running their commands.

The [strsim example](experiments/strsim-stage.md) replays a read-only investigation, a formatting hook and `/review` on one task with learning disabled.

To enable hooks, create `~/.ievolve/hooks.json` in your user account. These settings apply across projects. iEvolve warns about a repository's `.ievolve/hooks.json` and ignores it. Use UTF-8 and keep the file within 64 KiB, with at most 16 hooks and 16 named checks.

Set `local` to `true` only after reviewing every command. This permits local hook execution without an extra prompt, including during planning. Read-only sessions do not launch hook processes. A hook receives a temporary project copy, a reduced environment and no download proxy. It still has your file and network access. The copy is reused only while project files remain unchanged. Keep secrets out of commands and output. Review and update old settings before use.

| `at` | When the hook runs |
| --- | --- |
| `run_start` | At the start of a run |
| `before_first_write` | Before the first matching top-level write attempt (`edit`, `write`, foreground `shell` or `delegate_edit`) |
| `before_tool` | Before a tool call |
| `after_tool` | After a tool call |
| `on_failure` | After a failed tool, agent turn or independent verification |
| `before_finish` | Before the run finishes |

Each hook receives a JSON object on stdin with `at`, `tool`, `paths`, `command`, `ok` and `child`. Unavailable fields are `null`. Both optional filters must match when set. Use an exact tool name and a project-relative path such as `src/main.rs` for one file or `src/` for a directory. Only declared file reads and writes supply paths. A filename in shell text never triggers a path filter.

Use filters only for moments that have a tool context. A run boundary has no tool or path. An `on_failure` rule with filters matches only tool failures. Subagent calls use the same guards within their time limit. They cannot publish hook changes.

Exit with status zero and leave stdout empty or print one JSON decision of up to 4096 bytes. Diagnostics on stderr are discarded.

| Output | Effect |
| --- | --- |
| `{"decision":"allow"}` | Continue under the usual permission rules. |
| `{"decision":"block","reason":"Review notes manually"}` | Veto the action and explain why. |
| `{"decision":"add_check","name":"lint"}` | Request the command named `lint` in this file's optional `checks` object. |

Supplemental checks run in disposable copies before independent verification. They can veto completion. Hooks cannot change acceptance criteria, grant permissions or mark checks passed.

### How hooks apply to external agents

The same settings apply to `ievolve agent dsh`, `ievolve agent codex` and `ievolve agent pi`, including a continued or restarted run. The host runs the hooks. The agent never sees the settings. The launch request lists the hook names. Invalid settings stop the launch.

| Moment | DSH and Pi | Codex |
| --- | --- | --- |
| `before_tool`, `before_first_write` | A veto holds back the model reply that contains the call and ends the run. | The call is refused with the reason and the turn goes on. |
| `after_tool` for a read | A veto keeps the result from the model and ends the run. | A veto replaces the result with the reason. |
| `after_tool` for an edit | Runs once for each file of the finished proposal. Hook changes join the proposal before the checks and your review. | The same |

Tools are named `read`, `edit` and `write` (a new file), or by the names of the [task MCP tools](#give-an-agent-project-tools). Before the agent finishes, hooks see the original project files. For `record_evidence` over MCP, hooks can see the cited file path and whether the call succeeded. A veto leaves the request pending. When hooks are enabled, DSH and Pi also stop if the host cannot tell which project file a call uses. If a hook stops a run or a named check fails, the proposal cannot be accepted.

### Try a read guard and a formatter

Try these settings in a sample project with `notes.txt` and a nonempty `sample.txt`. Set `timeout_seconds` to an integer from 1 to 60. Use `"on_error":"block"` for a required guard. Choose `"on_error":"warn"` only when a hook failure should let work continue.

```json
{
  "local": true,
  "hooks": [
    {
      "name": "manual",
      "at": "before_tool",
      "tool": "read",
      "path": "notes.txt",
      "command": "printf '%s' '{\"decision\":\"block\",\"reason\":\"Review notes manually\"}'",
      "timeout_seconds": 5,
      "on_error": "block"
    },
    {
      "name": "require-lint",
      "at": "before_tool",
      "tool": "edit",
      "path": "sample.txt",
      "command": "printf '%s' '{\"decision\":\"add_check\",\"name\":\"lint\"}'",
      "timeout_seconds": 5,
      "on_error": "block"
    },
    {
      "name": "trim",
      "at": "after_tool",
      "tool": "edit",
      "path": "sample.txt",
      "command": "sed -i 's/[[:blank:]]*$//' sample.txt",
      "timeout_seconds": 5,
      "on_error": "warn"
    }
  ],
  "checks": {
    "lint": "test -s sample.txt"
  }
}
```

Run `ievolve exec --json "Use read on notes.txt"`. The guard blocks that tool call. It does not protect the file from other tools. Then run `ievolve exec --json --permission-mode ask "Use edit to append a word to the first line of sample.txt"`. The formatter trims trailing blanks and `lint` checks that the file is nonempty.

Only an `after_tool` hook following a successful top-level write-capable call can propose edits. The usual write authorization, checks and undo apply, so ask mode shows such an edit before it is written. Other hook writes are discarded. A veto after a call withholds its result. It cannot roll back a call that already ran. Inspect the diff and use undo when necessary.

The session records each hook name, moment and decision. A timeout, unavailable runner, invalid response or nonzero exit produces a warning or veto according to `on_error`. Recovery withholds interrupted results when hooks were active or are enabled on resume. Review changes before asking the agent to continue.

## Review Git changes

Type a command in the idle terminal and press Enter. Clear any attached image first. Pasting the command or pressing Tab cannot start a review. While the reviewer runs, use PgUp and PgDn to scroll or Esc to cancel. The terminal keeps your original conversation selected.

| Command | Changes reviewed |
| --- | --- |
| `/review` | Current files against `HEAD`, including untracked files and deletions. A staged change followed by another edit appears in its final working form. |
| `/review branch fix/cart main` | Changes on the local branch `fix/cart` since its common ancestor with `main`. |
| `/review commit HEAD` | A commit against its first parent, or the empty tree for a root commit. You can also use a unique hexadecimal commit ID of 7 to 40 characters. |

From a shell, use `ievolve review`. Model and limit options apply. A review is always read-only, so it has no permission, plan, pack or check options. It accepts the same output options as `ievolve exec`. `ievolve exec` refuses a prompt that starts with `/review`.

```sh
ievolve review
ievolve review --branch fix/cart --base main
ievolve review --commit HEAD
```

Use a project with a local `.git` directory and its own objects. Linked worktrees and alternate object stores are unsupported. iEvolve reads raw files and Git objects on the host. It leaves the working tree, index and history untouched and runs no repository hooks or filters. Ignore rules from the working tree, the compared revisions and `.git/info/exclude` apply even to tracked files. Recognized credentials and protected files are excluded. Check for sensitive project text before allowing cloud access, especially in deleted lines and untracked files.

The reviewer receives eligible changes, current project instructions and relevant confirmed memories allowed for the selected model. It has no tools and receives none of the conversation that produced the changes. A notice gives the separate encrypted session ID for `ievolve watch --json <session-id>`.

In the working tree, CRLF counts as LF for a file whose committed version has no CRLF. A difference in line endings alone is then not reported, because iEvolve does not read the repository's Git settings. Reviews of a branch or commit show it.

Review covers UTF-8 text files up to 1 MiB each. It skips nested repositories, submodules and file mode changes. Patches and paths share a 96 KiB limit. The encoded request must also fit the model's context, so smaller models may see fewer files or matching memories. Local notices name each changed file that was not reviewed because of its format, size or protected content. Protected names include key files and folders such as `private`. Environment files such as `.env` are never read or listed. The result ends with their number. The names stay out of the request.

Findings appear in descending severity with a relative path and line number. Deletions use the old file's numbering. A finding with an invalid format or a citation outside the supplied hunks is dropped, and the result gives the number. The review fails if no valid finding is left. Even an empty list of findings leaves acceptance checks unchanged.

## Inspect and resume a session

Opening the interactive terminal adds the project to the local recent list. A JSON run, resume or review adds it after the first committed update. The list keeps the last 64 distinct canonical project paths under the user configuration directory. It includes no task text. Recording a path grants no permissions. A catalog failure leaves the terminal operation available.

Removing a recent project drops its name and path from the list and preserves its sessions, memory and grants. Opening it again registers it again. Read-only observers, evaluation and background practice do not register projects.

The [desktop app](../ievolve-app/README.md) lists those projects and sessions. Select a session to read saved replies while the terminal keeps control. The terminal indicator means a different process owns the session. A stopped session makes no claim about whether its checks passed. Use the remove button beside a project to forget it. This also invalidates its desktop session links. With an empty list, open the terminal in your project first.

Use **Ctrl+N** for a new chat, **Ctrl+K** to search recent projects and **Ctrl+B** to toggle the sidebar. The compose button beside a project starts a chat in that project. Hover over a project to pin it. Right-click a chat for pin, rename, copy and archive actions. These choices stay on this device. Archiving leaves the session and its journal intact. Select **Spaces** for project memory and settings, **Code review** for changes and checks, **Plugins** for skills, MCP and executors, or **More** for monitoring, memory and permissions.

The right-hand summary lists changes, pull request links mentioned in the conversation and sources. A link alone says nothing about the status of a pull request. The desktop does not fetch GitHub data. Use the list button to inspect the environment, checks and run history. Open a file to see its diff. The panel control returns to the conversation. Unsent follow-ups stay in memory when switching chats in the same window.

Use **Ctrl+Shift+P** to search commands and chats, **Ctrl+F** to find text in a chat, **Enter** or **Shift+Enter** for the next or previous matching message, and **Esc** to close the search. **Ctrl+Alt+P** pins the current chat, **Ctrl+Alt+R** renames it, **Ctrl+Shift+A** archives it and **Ctrl+Shift+U** changes its unread mark. **Ctrl+Alt+B** toggles the panel and **Ctrl+Shift+G** opens a review when changes are available. In Keyboard shortcuts, select the keyboard icon to search by pressing a key combination.

Search matches words in the task title, project, executor, status and session ID on this device. Use the arrow keys and **Enter** to open a result or **Esc** to return without touching a pending approval. **All sessions** carries the query into session history, where you can filter by project and status. The list uses local times and the most recent journal update first. When available, the title shows up to 96 characters of the first nonempty line of the first request after masking. Records without that information still have a session ID.

Drag empty space on the 33-pixel menu bar to move the window. The second row contains the session title and actions. Use **Ctrl+[** and **Ctrl+]** to move through the window's navigation history. **Ctrl++**, **Ctrl+-** and **Ctrl+0** change or reset the local window zoom (80–200%). This applies on top of Windows display scaling. Choose **Settings → Appearance & notifications** to change fonts, colors, contrast or motion. The running indicator and activity highlight stop with reduced motion.

Choose the project name in the window title or the folder button in the sidebar to find another recent project. **Browse folders** opens the system folder picker. Cancel to stay on the current project.

Drag the sidebar divider or focus it and press Left or Right to adjust its width in 8-pixel steps. Home and End jump to the available limits. Double-click the divider or press Enter to restore the automatic width (about 16% of the window, between 240 and 416 logical pixels). Below 764 logical pixels the sidebar opens as a drawer. The settings view has its own navigation. **Back to workspace** reopens the previous session.

Open the profile menu at the bottom of the sidebar to edit your display name, picture and username, review activity or open keyboard shortcuts (**Ctrl+/**). Profile settings are local to the desktop. Activity totals cover readable tasks in recent projects. Token counts use journaled input and output attributed to each session's last activity date. The 7, 30 and 90 day ranges change the graph. The longest task uses the maximum recorded run duration, excluding nested model and tool timings. Unknown values are left blank. The downloadable profile card contains local profile and aggregate information.

On the desktop home page, choose a project in the heading or open the folder picker below it. The branch name uses the code font and opens the same picker when available. This never runs a Git checkout. The bottom link resumes the most recent session in this project. The three rings rotate around the stationary center of the atom. Turn on Reduce motion in the app or operating system for a still illustration.

Type `@` to search project file paths. For a native task, type `/` to choose an enabled skill. Up and Down select a result, Enter adds it and Escape keeps your literal text. Use **+** to search more results, select multiple files, add a prompt, choose **Plan first** or switch executors. Confirm the selection with **Done**. Remove a chip to exclude it. Switching executors clears the skill. The local preview and the submitted task use the same `/skill` prefix and `@path` lines. File names are references. Reading their contents remains subject to the project rules. A native task can attach up to two PNG or JPEG images with space-free paths. Pasting or dropping text disables those automatic image attachments for this draft until you clear the text.

Open **Context and checks** to review the task locally. The menu below the composer opens startup checks, settings and language options.

Unsent drafts stay in this window, one per project. Switching projects or visiting settings preserves the text, file and skill references, cursor selection, model, effort, permissions, plan and excluded items. Changing the default model in settings does not redirect an existing draft. Connecting another provider from the composer only selects the new model for that draft. Cancelling leaves the previous selection in place. Completed setup steps stay saved. Neither action sends the draft. Starting a session clears only its own draft. Forgetting the project or quitting the app discards unsent text.

Both the send button and the keyboard shortcut wait for the latest preview and the selected provider’s project permission and credential. After a stale response, review the new selection and confirm **I’ve reviewed the changes** before sending again. The native kernel defaults to **Read only**. Choose **Ask for approval** before sending to allow individual requests for project edits and local commands. This choice stays with the session.

For a native task, open the model button in the composer. The menu groups OpenAI and DeepSeek models above the reasoning slider. In a narrow window the new chat page keeps the sidebar in a drawer. Use the arrow keys, Home or End to browse models. Enter or Space selects one and offers any missing connection steps. The current effort stays selected if supported. Otherwise the model starts at its default. Tab to the slider and use the arrow keys, Home or End, or drag the thumb. Stars and light travel left over the filled part every 2.8 seconds. Motion stops at minimum effort or with reduced motion. Forced colors use the system slider. The infinity button selects maximum effort within the existing budget. **Restore default model and effort** leaves the rest of the draft untouched. Esc closes the menu. Changes refresh the preview and apply to this new session, including later turns. External executors display their fixed model. Cloud tasks need prior [project permission](#control-project-connections). The preview stays local. Clear a checkbox to leave out a memory, approved pack or personal check from this session. Project requirements stay visible and required. The session saves the selected checks. Select plan mode to ask for a plan without making changes. A changed preview needs another review. The runtime restricts memory searches and reads to the displayed selection. No project acceptance commands run in read-only mode.

A waiting approval shows the project, session, request ID and exact operation supplied by Rust. Check the command, address, path and replacement text before deciding. Escaped text distinguishes line endings and special characters. A model's proposed plan appears separately. Press Ctrl+Enter to approve the displayed request or Esc to deny it. Enter alone cannot approve it. If the main window is in the background, the approval window opens. Closing it leaves the decision pending. Only the first matching answer counts.

A model question has its own answer field and optional choices. Send an answer or skip the question. Even an answer of `yes` grants no permissions. In an **Ask for approval** session, choose **Review plan** to review a proposed plan before work starts. Approving the plan leaves individual operation checks in place.

Send to open the conversation. Switch sessions while the reply streams, then return from the sidebar. The local encrypted journal keeps a redacted display copy of each desktop prompt separately from model requests. In a desktop conversation, press Enter to send a follow-up or steer a running task. Tab queues a separate instruction while the task runs. Use `@` or the **+** menu to add a file reference from this project. A follow-up keeps slash commands available for typed actions such as `/undo`. Remove file references before using `/undo`. Pasted and dropped text cannot invoke that action.

The progress card reports the current phase and counts checks with known results. Open its links to inspect changes, verification or command output. **Revise plan** focuses the composer so you can send a correction. **Review plan** requests a separate approval when the task supports it. Approval of the plan does not grant access to write files or run commands.

Use the stop button to review an interruption. During active work, Esc also opens this dialog unless a request or menu is handling the key. **Keep running** receives focus first. Escape or closing the dialog leaves the run and its queue intact. **Stop task** interrupts the turn, clears its queue and cancels pending requests. Completed commands and edits are not automatically reversed. Reopening a conversation restores saved messages. Send or discard the first message using the buttons beside it.

In a native conversation, the message box shows the saved model and reasoning effort. When the task is idle and its queue is empty, open that button to adjust effort. Select the model name to choose another model from the same provider. If the new model lacks the current effort, the picker selects its default. The reset arrow restores the saved pair before you send. Sending the next message applies your choice to this conversation, including future follow-ups after reopening it. Global defaults and project permissions stay unchanged. To use another provider, start a new conversation.

The desktop conversation groups consecutive tool calls into one row. It shows counts by action, or a total in narrow windows. Select the row or press Enter or Space to inspect the calls in order and follow the available terminal and file links. A reply, approval request or failure starts a new section. Counts describe calls, including attempts that may have failed.

The task monitor link keeps the pending count legible when selected. In the task monitor, use the status menu to narrow the task list. Select a task to inspect its acceptance history. The arrow keys move between points and Home or End jumps to the first or last point. The summary counts still cover all tasks.

When a session has changed files, the side panel opens on **Changes**. Choose a file to review its patch or **View all changes** to expand several files at once. Use Left and Right to move between tabs. Home and End go to the first and last tab.

**View full file** opens **Files**. Switch between **Before** and **After** to inspect the saved snapshots, 100 lines per page. An added or deleted file can have an empty side. The reader uses the same file token and content checks as the patch. It never opens a path from the renderer or reads unsaved working files. **Back to diff** returns to that file. **Terminal** shows read-only commands and output. **Checks** lists evidence, linked changes and any separate task verdict.

Expand a file in **Changes** to inspect its saved diff. Select an added or removed line and press Ctrl+Enter to send your comment. The conversation includes the relative path and new or old line number. No patch text is copied into the comment. If the diff has changed, review the new version before sending.

For writable desktop turns with checks, the model can suggest one requirement per changed file. Unmatched files appear together. When the task stops, change a link or clear it using the file's list. Your choice stays with this comparison in the local session. Links have no effect on checks or approvals.

The **Terminal** tab lists recorded commands. Inspect output one page at a time. Open a system terminal to type your own commands. A refused request has no execution record. **Checks** lists the source and command of each requirement. A task can still be unverified after individual checks passed. The overall result comes from the recorded verification summary. A missing summary leaves the task without a verdict. **Plan** shows the pending proposal or saved steps. Review and approve proposals in the conversation.

When idle, type `/undo N` to return to the checkpoint before message N. The checkpoint shortcut fills in the draft for review. Pasting the command sends ordinary text. A changed conversation requires a fresh checkpoint. A stopped task can have a partial reply. You cannot remove a recent project while a desktop task is active in it.

### Share settings between clients

Open **Settings** in the desktop sidebar or edit `~/.ievolve/preferences.json` (under `IEVOLVE_HOME` when set). Use a UTF-8 JSON object. For example, save this to use a lighter model and limit a new native task to one dollar.

```json
{
  "model": "gpt-6-luna",
  "effort": "none",
  "maxMicros": 1000000,
  "mode": "read",
  "modifiedEnter": true
}
```

Reopen a page after an external edit. A stale save reloads the current settings. Omit a field for its default. Use a supported model and effort pair, including `qwen3:1.7b` with `none` for local inference. Invalid settings block new tasks. This file accepts no credentials, provider addresses, commands or permission grants.

- **General** sets the desktop executor (`executor` defaults to `native`), `modifiedEnter` for Ctrl+Enter, `queue` for queuing instead of steering by default and `closeToTray` (initially true). Tab applies the other action during a running task.
- **Models and services** sets the model, effort and permission defaults for new native desktop, terminal UI and command-line tasks. `mode` is `read` or `each`. Workers require `each`. The terminal UI uses that default unless you pass `--permission-mode`. Noninteractive commands keep their explicit write requirements. Explicit model flags and existing sessions retain their own choices. An effort flag can override just the effort. `maxMicros` is an optional nonnegative integer in millionths of a US dollar. It can only lower the active limit, including an explicit `--max-usd`. Zero permits no paid use. The limit does not govern external agents. The [example results](experiments/models.md) are historical, and missing scores remain unknown.
- **Project settings** shows provider grants, required checks and the presence of `AGENTS.md`. Changes to local tool folders affect every project and require review. **Learning & memory** controls memory recall and, in learning builds, the background queue for the selected project. Learning starts off. Enabling it requires confirmation and does not enable evidence collection or cloud use.
- **Appearance & notifications** stores `theme` (`system`, `light` or `dark`), `size` (90, 100, 110 or 125) and `reduceMotion`. The terminal UI honors the dark and reduced-motion defaults unless explicitly overridden. **Data & updates** shows the state directory and local file usage. The total is unavailable if counting cannot finish.

Use [Models and services → Model connections](#manage-native-connections-and-defaults) to manage either provider's key. Import, replacement and testing require permission for that project. A saved credential can predate import-time tracking.

### Follow tasks in the tray

Closing the main window hides it while a desktop task is running. The task keeps working even with no conversation open. With `closeToTray` turned off, closing an idle window also quits the app.

Click the tray icon for active tasks and pending decisions. Open the associated conversation or comparison from the list. Review approval details in the approval window. Both windows follow the main window’s theme, type size and motion settings. To change alerts, open **Settings → Appearance & notifications**. The switches `notifyApproval`, `notifyCompletion` and `notifyFailure` start on. Windows receives only a project label and a status. A finished turn can still have unmet requirements. Check the verification panel for the result. Windows may suppress alerts.

**Decide later** and the close button leave the decision pending. **Esc** declines a visible request. The standalone window pins the displayed request by session, ID and digest. If a decision elsewhere closes or replaces it, the old controls disappear. Use **Review latest request** when available to fetch the pending request again. Reopening a hidden window also refreshes it. During a connection failure, the panel drops the prompt and retries automatically.

An interrupted turn links to its recorded changes when available. Connection errors can open **Models and services** for the same project. Opening these views never resends work. Retry is available only for turns the runtime can replay.

Choose **Quit** in the panel or the tray menu to stop the desktop app. If tasks are active, a native dialog lists them. Declining keeps them running. Confirming requests cancellation and waits for the controllers to stop. Resume a saved session from the sidebar. An interrupted command never restarts on its own. Terminal sessions keep their own controller. If a settings change or review is still in progress, finish it before quitting.

### Browse beside a conversation

In a desktop chat, click the globe, choose **More → Browser**, or press **Ctrl+T**. Enter an HTTP or HTTPS address, a local host and port, or a port number. A port alone opens `http://localhost` on that port. **Ctrl+L** selects the address. Use **Ctrl+R** to reload, the arrows to navigate history, and the menu to zoom the page. Drag the divider or focus it and use the arrow keys to change the width. **Ctrl+W** closes this pane and restores the previous conversation panel. A narrow window shows one pane at a time.

The browser uses a temporary Microsoft Edge profile on Windows. Pages can run scripts, submit forms and contact other sites. Only open sites you trust. The app displays page images and forwards your input to Edge. It does not send the chat or project files to the site. Existing Edge sessions, downloads, file uploads, and the app's commands are unavailable to the page. Closing the browser or switching chats ends the temporary session. For a read-only view of a local page without scripts, use the separate preview below.

The sidebar and title use the recorded task caption when available. An active turn shows the same stop confirmation from the sidebar and the composer. For an idle conversation with a saved checkpoint, open **+** and select `/undo` to put the command in the composer for review.

### Preview a local page

In a desktop session, open the preview tab in the side panel. Start your own development server, enter its port and review the address shown by the host. Approval permits one HTTP GET for `/` at that port on `127.0.0.1`. The host sends no cookies or credentials and follows no redirects. Reopen the page to refresh it.

For an idle native session with **Ask for approval**, request a project preview. After confirmation, the host reads the permitted `index.html` from the project root directly. This path needs no running server and opens no port.

The separate preview window shows static text and structure from UTF-8 HTML up to 256 KiB. It skips scripts, styles, images and form values. For pages that need JavaScript, serve a pre-rendered version. If the server is unreachable, check the port or restart the server. The rest of the session stays available.

Click an element, or focus it and press Enter. Back in the side panel, read the selection and check its text before adding a comment. Sending the comment includes the tag, up to 400 characters of selected text and the source (port or `index.html`) as untrusted external data. The preview itself cannot call application commands or send a message.

### Monitor tasks and inspect delivery

Choose **Monitor** to follow sessions in recent projects, including work owned by a terminal. The timeline uses recorded check completion times in UTC. Select a row and use the arrow keys, Home or End to inspect a change in the pass count. Open the session to review the transcript and use its available checkpoint controls. Only a task controlled by this desktop can offer **Stop**. Confirm the task name to interrupt it or press **Esc** to keep it running. Select a count to filter the list. Select it again to restore all tasks. Running includes terminal sessions that still own the project.

Counts come from the latest attempt. A final summary supersedes provisional results. The overall verdict can differ from the check count, for example when a required pack check fails. A dash means no recorded value. Token totals include recorded input and output across the listed sessions. A session or project that could not be read contributes to the unavailable count.

Open **Subtasks** to read the status and recorded usage of each read-only child. Use **Up**, **Down**, **Home** or **End** to select a parent and **Enter** to expand a row. A child without a final event is unconfirmed once its owner stops. The totals include only these children. A child completing its work cannot verify the parent task.

In **Delivery**, choose a session to see the commands, recorded output, duration and outcome for each criterion. A missing result stays unverified. The output preview is limited to 4 KiB per check and 64 KiB per report after masking. Open the session for the full record. The report separates suggested links, your own links and changes without a criterion. Review the saved diffs there before changing links. No file is applied or removed by reading this report. Choose **Review changes** or **Inspect evidence** to open that session's corresponding panel, including in a narrow window.

### Manage project memory and packs

Open **Project memory** and select a recent project. **Confirmed** lists the current requirements. Use the arrow keys to inspect an entry, its source, cues and evidence. When an originating session is still listed in the project, follow the link to its conversation. Expand the recall map for the local order with an empty task. A real task can change the ranking and exclude local records.

Pin or unpin current entries, restrict sharing or correct the text. Corrections use the [terminal memory format](#interactive-terminal) and leave the earlier version in **History**. Review the affected entries, evidence and sessions before confirming permanent deletion. The desktop keeps additional unconfirmed notes. Use the terminal to choose whether to remove those notes too.

**To review** groups candidates, conflicts and, in a `learning` build, pending suggestions. Confirm a candidate, inspect a conflict or edit an eligible suggestion before saving. Dismissing a suggestion requires a second click and leaves confirmed memories unchanged. Go to **Learning & memory settings** to change the project defaults.

Open **Capability packs** to inspect versions, checks, trigger policy and the full evaluation. The comparison counts only tasks with results for both variants and shows how many planned pairs were observed. A behavior check alone cannot establish a benefit. You can reject an eligible version with a reason or disable a selected version for future tasks.

**Review trial** and **Review activation** open the same review as [the terminal](#approve-and-confirm-a-pack). Inspect the complete version and evaluation, then answer each command request, the acknowledgment of unproven benefit when applicable and the final decision separately. Use the close button to hide the request and **Resume review** to reopen it. Escape declines the request. Declining any step leaves the approval unchanged. The app checks the report again before saving. The trial counter counts each distinct task once. Activation requires three matches and another interactive decision to become active. Refresh the page after a change from the terminal.

### Manage skills and outbound access

In **Tools & permissions → Skills**, choose a project and set how the native agent can use each skill. Skills are grouped by project, personal and built-in origin. Automatic skills appear in the opening directory. On-request skills load only when you type `/name` at the start of your task. Disabled skills cannot be invoked. Changing a mode also restricts subsequent `load_skill` requests for scripts. An existing conversation retains text already supplied. Open a new session for an updated directory. Under **Skill details**, book width shows the full reference size in UTF-8 bytes. Turn off **Suggest skills after /** to hide the popup for this project on this device. You can still choose an enabled skill from the add menu. This preference changes neither the startup directory nor skill permissions.

In **Tools & permissions → Permissions & sharing**, **Open read-only** opens the current draft as a native read-only task and leaves the global defaults alone. The file and command links open the device-wide access review. An approved local command has your account's file and network access. A domain list cannot restrict a program you run locally.

In the same view or in **Settings → Project settings**, review the current project permissions, revoke a provider or domain, or switch to **This device only** to withdraw all external grants. Selecting providers replaces the current list after confirmation. Unrestricted mode clears the list and asks on first use. A separate prompt covers older eligible memory. Local-only entries stay local.

The connection diagram groups the same rows as `ievolve egress log` by source, destination and outcome. Each row contributes one count. A recorded attempt does not establish that a request succeeded. Refresh to see new records. An unavailable history is labeled separately. Changing a grant preserves earlier activity.

### Try an executor and register an MCP server

In **Tools & permissions → Executors**, select the project and expand an executor to inspect its model, scope, exercise and limits. The host reports the native trial's model destination and effective budget, including any lower cost cap from settings. A change to the displayed budget invalidates a pending launch from the old view. A missing installation or project grant appears beside the affected agent. **Run trial task** asks for confirmation, then starts a session that names one file in the project. The native session is read-only. An external agent works in a disposable copy with the [usual launch and publication decisions](#choose-a-desktop-executor). Optional memory, pack context and personal checks are omitted. The model can receive project data and paid requests can incur charges.

**Tools & permissions → MCP services** reads the project's `.mcp.json`. Select a service to inspect its permissions and expand a tool to see its rule. Open **Register in .mcp.json** to add a service. Review the program and argument array or HTTPS address. Enter arguments one per line and use only public text. Specify environment variable names without values. Registration adds one entry after review, preserves existing entries and leaves the server unapproved. Existing configurations with fixed environment values require terminal review.

Choose the variables to share and review the exact configuration and scope. **Discover tools** starts an approved service for discovery. The page separates advertised hints from your recorded effects and timeouts. A hint never grants access. Revoke a server to discard its grant and rules for this project. A separate network grant remains in effect until you revoke it.

### Compare desktop executors

Open **Monitor → Compare results**. Select a recent project and at least two configured workers from DSH, Pi and Codex. Describe the task. Project checks in `ievolve-checks.json` are mandatory. You can also select personal checks. The comparison requires at least one check.

Choose **Review comparison**. Inspect the task, checks, models and limits in the approval request. DSH and Pi use the local model. Codex may make up to four paid OpenAI requests at an unknown total price. Each worker gets up to 180 seconds. Approving the group still requires a separate launch decision for each worker. Each runs in turn on its own disposable copy. Optional recalled memories are omitted. Applicable pack restrictions and the normal provider and network rules still apply.

Compare the proposed files, recorded usage and independent results side by side. Follow **Acceptance evidence** for individual checks. A missing run or mismatched check set leaves insufficient evidence and no selection. If the staged source changes, start again with the new project state. Choose an eligible passing result and review the pending selection. Cancel to reconsider. **Confirm and apply** requests a separate approval for the proposal. Review the exact changes and any modified tests. Only the accepted result can enter the project. While the app writes the selected changes, it briefly hides the proposals. A conflict blocks publication.

Keep the app open until you have made your choice. Dismissing the results or exiting drops the selectable proposals. Session logs and worker receipts remain available. Stop or dismiss the comparison before removing its recent project.

### Take over a terminal session

The [Inflection walkthrough](experiments/desktop-acceptance.md) shows a desktop fix, undo, redo and delivery. It then opens the same session in the terminal and returns control to the app.

Open a terminal session from the project list. Its progress and saved changes remain visible while the terminal owns the session. Only the terminal can answer its prompts. When it releases a native session, choose **Take over session**. Follow-ups default to **Read only**. You can instead choose **Ask every time** to review individual writes and commands. A session previously opened for desktop control keeps its saved permissions.

Takeover uses the saved model and checks. It runs recovery locally without submitting a message, spending a model request or sending queued instructions. An approval left open in the terminal expires. A completed write is checked against its expected content. If the outcome of a command is uncertain, review the command and the changes since the last snapshot. Accept the observed state to record an unknown outcome. Decline to stop and keep the decision pending. Neither choice repeats the command.

After recovery you can send a follow-up. Another client may acquire the session between turns. The runtime checks ownership again for every change.

### Choose a desktop executor

The native kernel runs on Windows without an external worker. The following worker protocols require Linux. To enable an [external agent](#external-agents), put its dedicated, absolute Linux program directory in `~/.ievolve/executors.json`. Omit entries you do not use. For example, the following directories would register all three agents.

```json
{"dsh":"/opt/ievolve/dsh","codex":"/opt/ievolve/codex","pi":"/opt/ievolve/pi"}
```

Keep user profiles and credentials out of these directories. The host checks the installation from a disposable copy. DSH and Pi need the pinned local model. Codex needs a stored key, OpenAI access and the project grant for `api.openai.com`. It can make up to four paid requests per launch. The menu explains missing prerequisites. Choose **Ask for approval** before selecting a worker. The host rechecks availability before launch. DSH also checks Node and the ACP profile after launch approval.

Review the launch, selected references, checks and each requested operation. Workers have a three-minute task limit. iEvolve checks a proposal independently and asks again before applying passing changes. Declining leaves the project unchanged. You can interrupt a running worker and reopen its history. Plans, steering, follow-ups and undo are available for native sessions.

### Recover a stopped desktop task

After a turn stops, its session can remain busy briefly while the runtime saves the reason. Waiting for the journal lock does not send the task again.

The card in the conversation explains the current state. A rate limit calls for a pause. For exhausted quota, check the selected provider's billing and usage limits. For an invalid key, use **Replace key** under **Settings → Models and services**. Check access before retrying. The desktop keeps provider messages out of the card. Retrying a native turn keeps its original model and provider.

**Retry this turn** sends the last visible instruction again as a new turn with the saved model, context restrictions and permissions. It can use more tokens. Check earlier edits and command results first. A timeout leaves the last results available for review. A command whose outcome is uncertain needs separate recovery.

For an interrupted or unsuccessful worker, iEvolve can show the [local recovery](#external-agents) options and remaining time, turns and tokens when it has a compatible saved copy. Continuing uses the remaining allowance. Starting over uses the original time limit. Both require a fresh approval and the pinned local model. **Set aside** dismisses recovery and preserves history. If publication fails, inspect the project before beginning another task.

The desktop checks for at least 128 MiB free on the project, state and temporary volumes before each native turn and external launch. Free up space before resuming. iEvolve leaves existing files alone.

Packaged desktop builds include learning support. Learning remains off until explicitly enabled. Viewing a session does not start an agent, request model access or authorize a command.

To isolate a test launch, set `IEVOLVE_HOME` for the child process to a fresh, trusted absolute local directory outside any project. The terminal and desktop use that directory for iEvolve state in place of the usual `.ievolve` directory. Leave it unset for normal use. A separate directory starts without project grants or history. It does not change the system credential service. Relative paths, parent traversal and Windows network prefixes are rejected. Never take this setting from repository content.

The first event of an authorized run gives the session ID. Keep that ID to continue in the same project.

```sh
ievolve watch --json <session-id>
ievolve events --json <session-id> --after 0
ievolve events --json <session-id> --after 0 --timings
ievolve events --json <session-id> --after 0 --progress
ievolve exec resume --json <session-id> --max-usd 0.25 "Which tests cover that case?"
```

`watch` prints a point-in-time snapshot of the saved JSON request bodies in order. It can run while another terminal controls the session. Run it again to see newer requests. It does not require cloud access. Keep this output private. The bodies contain the conversation and any project data sent to the model, with recognized credentials masked. No HTTP headers are included.

`events` reads a snapshot of saved events from the local encrypted journal, even while another terminal controls the session. Each line includes the event and its sequence number. For example, a text update can look like `{"sequence":12,"event":{"Text":"Parser found."}}`. Live `exec --json` output continues to contain just the event on each line.

Use `--after 0` to read all recorded events. To catch up, run the command again with the last sequence number you processed. For example, `--after 12` starts at 13 and prints nothing if 12 is the latest event. A cursor past the end returns `invalid_cursor`. Sequence numbers start at one in each session and continue across resume and undo. Keep event output private because it can include conversation text and command results.

Use `--progress` for worker updates and host check outcomes from a saved session. Each row has its original `sequence` and a `step` with an action and, where applicable, a tool number or a decimal token total. Continue with the last sequence displayed. This view omits conversation text, worker identifiers, arguments, output and check commands. It also works on older sessions that only contain check receipts. Choose one of `--progress` and `--timings`.

Use `--timings` to read only native execution timings. Version 1 records share the session event sequence. Resume with the last sequence you processed and deduplicate by project, session and sequence when retrying a read. The `run` is the sequence of the opening session event. Turns, calls within a turn and checks within a verification attempt count from one. A tool's ordinal follows the model's call order. A child ID links to its own journal. Check ordinals and candidate snapshots identify the corresponding host receipts.

Each `Timing` event uses milliseconds from a monotonic clock. `start_ms` is relative to the run start. A duration under one millisecond rounds down to zero. The timing record omits prompts, reasoning, provider call IDs, arguments, commands, outputs, credentials and paths.

| Phase | How to read the interval |
| --- | --- |
| `model` | Waiting for the complete provider response, including streaming and retries. Typed commands skip this phase. |
| `tool` | `queued_ms` runs from the prepared batch to the worker start. `elapsed_ms` is measured inside the worker and includes `approval_ms` once. `running_ms` excludes approval wait. Results are still delivered in call order. |
| `verification` | One required check, including both views when needed. Approval time is separate from other work. A skipped check has no passing evidence. |
| `run` | Wall time from the session start event through execution, ending before the final summary or on early termination. Concurrent work and child intervals overlap. Use this value for elapsed time instead of adding worker durations. |

A cancelled run may contain a completed call that was allowed to settle. A missing interval, including one from an older journal, a crash or an operation that never started, is unknown. Timing never grants permission or establishes that a check passed.

The [desktop reader](runtime-interface.md#session-pages) uses these numbered events for its log. It reads terminal output as plain lines from saved commands and checks. File changes come from the task's saved snapshots. A page stays fixed while the terminal appends new records. Refresh the view to include them. The reader omits private model requests and refuses erased or held-out sessions.

Every attempt is committed to the encrypted journal before sending. A saved attempt can therefore exist even if the network request never arrived. Only complete authenticated records are visible. To continue, iEvolve checks project consent, takes the session lock and resolves interrupted work before sending the follow-up. If the previous reply was interrupted, the last saved input is available.

Only one controller can write to a session. A competing controller exits with `session_busy`. The operating system releases the lock when the owner exits, including on forced termination.

The observer metadata is authenticated against the session and the location of its private state directory. Copying or moving that directory invalidates the binding. A journal created before this metadata was introduced must be opened once by its controller before it can be watched.

## Recover interrupted work

Use `ievolve exec resume --json <session-id> "Continue the task"` in the same project. Recovery looks for operations with a saved start and no result.

| Interrupted operation | What happens on resume |
| --- | --- |
| `read` or `search` | iEvolve repeats the read against current files and ignore rules and saves the result. |
| `edit` or `write` | iEvolve compares the file with the saved before and after hashes. A match records whether the change took effect without writing again. A conflicting version needs your review. |
| `shell`, `process` or `run_check` | iEvolve shows changes since the snapshot preceding the operation and asks you to review the current state. |

For a conflict or interrupted command, review the changes in an interactive terminal. Allow the request to accept the current state and continue. In `ievolve exec`, type exactly `yes`. This leaves the files as they are and does not run the operation again. Any other answer or an unavailable terminal leaves the operation pending. You can resume later to review it again.

Background jobs stop when iEvolve exits. On resume the model learns that those jobs are no longer running and receives any saved results still awaiting delivery.

## Permissions and plans

The terminal, `exec` and `exec resume` accept `--permission-mode read-only`, `ask`, `auto` or `plan`. The terminal defaults to ask and `exec` defaults to read-only. Use `/permissions` to change the terminal mode. Project files cannot change it. Read-only permits file inspection. Ask requires a decision for each command or process operation. Auto can run commands and apply edits without asking. Use auto only with trusted projects and instructions. The local process has your file and network access.

In an interactive terminal, `--permission-mode ask` can review built-in `edit` and `write` requests without starting a process. Review the exact before and after text. Until command paths have been validated, each approval covers one replacement. A failed path check clears session grants. A stale read, an intervening edit, a protected file or a policy denial blocks publication.

This exception does not apply to unattended prompts, plan mode, automatic writes, shell output, delegated edits, hooks or connections. Desktop read-only settings still apply. Commands never fall back to the host. If a required check cannot run, the change remains saved and undoable with a `not_verified` result. Each skipped check reports its reason without process evidence.

Refusing a command or an edit covers that action only. The agent learns that you declined it and may propose something else. A repeat of the exact command in the same message is refused without asking. After a refusal, every command in the session needs its own approval, even in auto mode, because one shell action can be written in many ways. Another edit of the same file asks again too. A session that refused commands in an earlier version still refuses all of them. To rule out commands entirely, use `--permission-mode read-only`.

### Plan before editing

Plan mode reads files and proposes a plan. Project writes are refused.

```sh
ievolve exec --json --permission-mode plan "Plan how to verify the parser"
ievolve exec resume --json <session-id> --approve-plan "Start with the first step"
```

Plan mode asks before local commands by default and discards the staged output. A local program can still change other files. The last task list and final proposal are saved together. Resuming without approval keeps the session in plan mode. Use `--approve-plan` to review the full proposal and confirm it once. This defaults to ask mode. A plan approval alone never approves individual commands.

In the interface, use `/plan`. When the plan is ready, choose whether to start with automatic edits and commands, start and approve each one, or keep changing the plan. Send a message to revise it. `/plan approve` shows the plan and the choice again. Choose another mode with `/permissions` to leave it without approval. Reopening a session with an unfinished plan returns to plan mode.

In new native sessions, `plan_status` lists the current revision, steps and configured requirements. `update_plan` keeps the same step ID when a title or position changes. It rejects stale revisions and unknown IDs. Old sessions keep their tool definitions. Each legacy list entry gets a separate ID when read, even if several entries share a title. A title alone never proves that a check passed.

A step may be pending, in progress, reported with research references, or awaiting verification against one or more requirement IDs. References are model reports. Only matching host receipts for every linked requirement on the same candidate can show **verified**. Changing the plan, the configured checks or the file snapshot, undoing a message or forking the session requires new evidence. A revised proposal needs a fresh decision even when its wording repeats.

`Plan`, `PlanUpdated`, `Question` and `ApprovalRequested` are JSON events. `ievolve exec` prompts on standard error when both it and standard input are terminals. There, only the exact answer `yes` at an approval prompt grants permission. Answers to model questions are sent to the model as data. Without a terminal the agent learns that nobody can answer and pending actions stay unapproved.

## Run commands locally

Commands, checks, approved local servers and workers run as the current user. They can read or change files outside the project and make network requests. A temporary copy lets iEvolve review and publish ordinary text edits. It cannot protect the host. Declining publication, interrupting a process or undoing a task cannot reverse other effects. Use read-only mode for unfamiliar projects.

| Host | Interpreter | Requirements |
| --- | --- | --- |
| Windows | Windows PowerShell 5.1 without profile scripts | Windows PowerShell, local NTFS profile and the matching process helper |
| Linux | `/bin/sh` | `/usr/bin/python3` 3.9 or newer and the matching process helper |
| Other platforms | Unavailable | No alternate shell is selected |

Build both programs with `cargo build -p ievolve-cli -p ievolve-process` and keep the executables together. The command starts with a reduced environment and permitted project text. The copy excludes links, ignored paths, private key files, Git metadata, binary content and build output. These exclusions apply only to staged inputs. See [verification inputs](#inspect-verification-inputs) for size limits.

Windows keeps temporary jobs under `%LOCALAPPDATA%\ievolve-commands-v1`. A job holds a lease. Cleanup checks directory identities and skips active or unknown directories. After a crash, project text may remain on disk until a later cleanup. Linux uses temporary disk directories and a process supervisor. The download proxy, process hooks, local stdio MCP servers and external worker adapters require Linux.

Background practice can run local programs automatically. Earlier learning grants leave practice disabled. Inspect `settings.local_practice` in `ievolve queue status`. Review the project, then confirm `ievolve queue on` again to permit it. Pausing and resuming, or renewing cloud access alone, cannot enable local practice.

On upgrade, desktop users who previously enabled command execution start in native read-only mode. Select the required access and review the host prompt. Configure trusted tool folders again and review stored checks and local MCP programs. The old `sandbox` command, `/sandbox` and `--sandbox-mode` are retired. Old flags are rejected. Nothing opts you into local commands by converting the previous setting.

```sh
ievolve tools status
ievolve preflight
ievolve preflight --json
ievolve exec --json --permission-mode ask "Count the lines in cart.js using the available shell"
ievolve exec --json --local-commands "Count the lines in cart.js using the available shell"
```

The final example explicitly authorizes automatic commands while discarding staged changes. `--local-commands` does not restrict absolute paths, network traffic or side effects outside the copy. For per-command approval use an interactive terminal and `--permission-mode ask`.

### Inspect verification inputs

```sh
ievolve preflight
ievolve preflight --json --check "tests=npm test"
```

Use this read-only report before a fresh task. It reads `ievolve-checks.json`, combines repeated `--check` values under the same conflict and native shell rules as a new session, and measures the permitted text copy. It checks paths and looks up common developer tools in an empty copy. It never runs project commands, invokes a model, downloads packages, edits the project or saves permissions. It prints aggregate sizes, fixed program names and check ordinals. Raw commands, output and private paths stay out of the report.

A successful exit means a report was printed. `verified` is always false. Read `readiness` and the details for each stage.

| Field | How to interpret it |
| --- | --- |
| `command_reason` | A non-null value blocks verification. Run `ievolve tools status` to inspect the selected tool folders. |
| `scan` | The walk can visit 20,000 entries and must stay below 32 MiB and 3 seconds. Each file can contain up to 1 MiB. A rules file can contain up to 64 KiB and 2,048 lines. Paths have at most 32 components and 1,024 UTF-8 bytes. The byte counter includes rules processing. A limit stops the copy, including a single oversized input. `blocked_by` names the first limit. |
| `snapshot` | The command accepts up to 2,048 files and 32 MiB of redacted text. All paths together may use 256 KiB. Each component may use 255 bytes. A failed scan leaves this field null. Use a smaller, independently testable project if either stage is too large. |
| `scan.filtered` | Counts excluded entries, including the subset `build_entries` for names such as `target` and `node_modules`. The scanner never descends into those directories to count their contents. |
| `available_tools` and `checks` | A missing executable, shell mismatch, missing manifest or missing lockfile for `npm ci` or locked Cargo builds needs review. `node_modules_filtered` flags declared local packages for simple Node package scripts. Installed dependencies are outside the copy. Review approved tool folders and choose a self-contained offline check. |
| `readiness` | `blocked` includes a failed prerequisite or no configured checks. `unknown` covers unclassified commands, complex scripts, uncertain offline dependencies, unavailable probes or provisional sizes when the credential service is unavailable. `eligible` means the measured inputs can proceed to a real check. |

The report is scoped to permitted project text at measurement time. It does not predict the outcome or cover ignored files, online resources, session-only checks or later changes. Only independent checks on the actual candidate supply verification evidence.

### Let commands use a toolchain

On Windows, use the full absolute names of trusted tool installations. Short aliases such as `PROGRA~1` are refused. The host compares protected folders such as `TEMP` and `TMP` under both their supplied and expanded names. A tool grant requires those locations on the same drive to be resolvable. Choose the specific tool folder inside a temporary directory, never the temporary root. For Rust, point to the installed toolchain containing `bin` and `lib`, rather than a directory of user configuration and shims. Run this from PowerShell and adjust the paths to your installations.

```powershell
$toolchain = rustc --print sysroot
ievolve tools set 'C:\Program Files\Git' 'C:\Program Files\nodejs' $toolchain
ievolve tools status
```

Windows records the native backend, architecture and NTFS volume and directory IDs in `command-tools.windows.json`. Linux grants stay separate. A path-only Windows list needs fresh approval. If an approved folder is missing, linked or replaced at the same path, the list no longer authorizes commands. The CLI reports this through `ievolve tools status`. The desktop settings mark the list for review. File inspection remains available.

To restore command access, inspect the installation and run `ievolve tools set` again with the full list, or run `ievolve tools clear` to remove all extra folders. On the desktop, review the list in the project settings or submit an empty list to clear it. Commands cannot use a folder overlapping the project. Changing tool grants clears previous session approvals on the next turn. Windows keeps the chosen directories open during review and use. An installer that needs to move them may need to wait until the turn ends. File updates inside a trusted directory are allowed. These grants do not authenticate individual binaries.

On Linux, compilers and runtimes installed under `/opt`, `/usr/local` or a home directory are hidden until you add their folders. A folder inside `/usr/lib` or `/usr/share` can be added too.

```sh
ievolve tools set /home/me/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu
ievolve tools status
ievolve tools clear
```

`set` replaces the whole list, accepts up to 16 folders and asks for confirmation in the terminal. The list adds programs to the search path across projects. It does not restrict access to other programs or folders. If a folder contains `bin`, its programs come first in `PATH`. Links, whole home directories, drive roots and folders with credential files directly inside them are refused. Files deeper in a folder are not checked, so choose the smallest folder that works. A command can read everything in it, and its output goes to the selected model.

The list belongs to you and is stored outside the project. A project file or model cannot change it. On Linux, a folder that disappears or becomes unsafe is left out, and commands that need it report a missing program. Running sessions keep the list that they started with.

Commands have a 60-second timeout and a 64 KiB output budget. Checks and plan-mode commands can take up to 10 minutes. The time limit of the run still applies, so raise `--max-seconds` for a slow test suite. A command that reaches its limit returns the output so far and a note, and none of its staged changes are published. Up to four background jobs can run at once. The process tool can read new output, send up to 4 KiB of input or stop a job. Remaining jobs stop at the end of the run. The journal records the intent before dispatch and the result afterwards. A pending command after interruption blocks another dispatch until checked.

For live tests, build the process helper first. On Windows set `IEVOLVE_TEST_GIT`, `IEVOLVE_TEST_NODE` and `IEVOLVE_TEST_RUST_TOOLCHAIN` to the installation roots. Use the [platform test commands](../AGENTS.md#commands) on trusted fixtures. Linux also needs GCC and a Rust toolchain.

## Edit files, run checks and undo

```sh
ievolve exec --json --permission-mode ask --deny-write deploy "Fix the parser and check the result"
ievolve undo <session-id> 1
```

New native sessions can use `read_range(path, start_line, max_lines, revision)` to read up to 1,000 complete lines per page within 4 KiB. Start with line 1 and a null revision. The first output line reports the file revision, actual line range, `next_line` and `eof`. Continue with the same revision. A change requires a new read. A line too long for one page produces an explicit failure. Empty files return no line numbers. The host combines only delivered pages of the same version and requires gap-free coverage for a replacement. Images still require the separate image flow.

Use `search_scope(query, directory, extension, context, cursor)` for case-sensitive literal matches. Pass null for the project root, all file types or the initial cursor. Use a relative directory, a single extension such as `rs` and 0–3 context lines. Lines with a dash after the number are neighbors. Text too large for a page is explicitly marked. Search results do not count as reads for editing.

Each 4 KiB page starts with a JSON header. `no_matches` means the completed scan found nothing. `page_limit` means another match is available with the same filters and `next_cursor`. A non-null `scan_limit` or `incomplete` means the scan missed files. Narrow the directory or file type. Scans are bounded by 20,000 entries, 32 MiB, three seconds and 1 MiB per file. A cursor uses a position in a fresh sorted traversal. Restart after project changes.

Within a native tool batch, up to four independent text calls (`read`, `read_range`, `search` and `search_scope`) can run at once. When one finishes, the next eligible call can start immediately. The model receives results in request order. The scheduler keeps image approval, hooks, delegation, writes, questions and commands separate from these reads. Cancellation and time limits stop new calls. Already running operations settle before the next step. See the [scheduling measurements](experiments/read-scheduling.md).

The session records a tool set version and digest with each request. Resuming a session retains its recorded tools and ordering, including earlier sessions without paged reads. A restart requires new reads before overwriting a file.

New Windows sessions use Windows PowerShell 5.1 for `shell` and `run_check`. Linux sessions use POSIX sh. Windows reports an unhandled command lookup failure with exit code 127. A required check that cannot find its program stays unverified. A script can still catch and handle its own lookup error. The terminal shows the interpreter when asking you to approve a command. Older command tools were defined for POSIX sh. When a session's tool definitions belong to a different interpreter, those tools return `shell_mismatch` before prompting or starting a process. Start a new session to issue commands on this platform. Existing check results and conversation history keep their original meaning.

Choose `--permission-mode ask` to review commands and the complete before and after text of each write. Use `--permission-mode auto` to allow changes within policy. Repeat `--deny-write` to protect more paths. Denials apply to the whole session, including later invocations and writes proposed by a shell. An existing file must be read again after it changes. Edits require one exact match. In a file that uses CRLF throughout, LF in an edit counts as CRLF, so the edit matches and the file keeps its line endings. A file with mixed line endings needs the exact bytes. To replace an existing file with `write`, the model must first receive the complete read result for that version in an earlier request. A truncated or masked read, a search, or a read in the same batch cannot authorize a replacement. Prefer an exact `edit` for a local change. The same rules apply to editing drafts. Whole-file writes can create a new text file under an existing directory. Both refuse hidden-key placeholders.

Foreground commands stage ordinary text changes in a disposable copy. Each change is checked against the original bytes and permissions before publication. A deletion, ignore-rule edit, link or binary output invalidates the proposed batch. New build and cache folders are discarded. Background processes, checks and planning discard their staged changes. Reserve local disk space for temporary files. Direct filesystem writes and network requests can take effect regardless of the publication decision.

The `Checkpoint` event gives a one-based message number. Undo restores files and the conversation to just before that message, preserving the audit history and permission refusals. Files added by the agent move into private storage. External changes can block undo. Stop other writers before running it. Project snapshots are local Git objects in the private state directory. They preserve original file bytes, including any sensitive contents in tracked source. Ignored files, Git metadata and environment files are excluded. Resuming preserves the original tool set except for the optional [pack evidence tool](#what-a-matching-pack-can-do).

## Verify a change

Define required checks in `ievolve-checks.json` at the project root. This file must be a regular, non-ignored UTF-8 file no larger than 128 KiB. For a project used on both platforms, give the requirement two commands. The runtime validates both strings, chooses the one for this platform and records the command and interpreter together.

```json
[
  {
    "requirement": "Unit tests",
    "commands": {
      "posix-sh": "node --test",
      "powershell": "node --test; exit $LASTEXITCODE"
    }
  }
]
```

The example needs Node on the command path. A project targeting only Windows can use `{"requirement":"Unit tests","shell":"powershell","command":"node --test; exit $LASTEXITCODE"}`. For Linux, specify `"shell":"posix-sh"`. A single `command` without `shell` always means POSIX sh, including in older projects and saved sessions. Use either a single command or the complete pair. Unknown fields and missing alternatives are rejected.

An incompatible required check stays on the list and reports `not_verified` with `shell_mismatch`, without an approval prompt, a process or fabricated evidence. No shell translation is attempted. A different interpreter counts as a different check even if the text is identical. To migrate a saved requirement, review the equivalent command and use `--remove-check` and `--check` together with the same name, or start a new session after updating the project file. For example, in Windows PowerShell replace `a1b2c3d4` with your session ID.

```powershell
ievolve exec resume --json a1b2c3d4 --permission-mode ask --remove-check 'Unit tests' --check 'Unit tests=node --test; exit $LASTEXITCODE' 'Continue the fix'
```

Use `--check` to require a specific command for a user request in this platform's native shell. Repeat it to add more checks. The first `=` separates the requirement from the command, so later equals signs are part of the command.

```sh
ievolve exec --json --permission-mode ask --max-seconds 300 --max-tokens 100000 --check 'Parser regression=python3 tests/test_parser.py' "Fix parsing of empty input"
ievolve exec resume --json <session-id> --permission-mode ask --remove-check 'Parser regression' --check 'Parser regression=python3 -m unittest tests.test_parser' "Fix the remaining failures"
```

A session keeps up to 64 checks. Give each a distinct name. Names and commands must contain nonblank text without control characters. The limits are 512 UTF-8 bytes per name and 4,096 per command. Use `--remove-check` with the exact name to remove a check from the session. Repeat the option to remove more. A project file cannot silently remove checks or reinstate a removed name. To replace a command, remove its name and add it back in the same invocation.

The `Acceptance` event lists the checks before the first change. A question that changes no files skips verification unless a pack reports a failure or incomplete work. After a change, iEvolve runs the checks independently in temporary working copies. In ask mode each command requires approval at the terminal. A failed check can send its output back to the model for a repair attempt within the same limits. Keep secrets out of commands and test output.

Native verification starts from the permitted working files at the beginning of the request, including uncommitted edits. Each repair gets a fresh candidate. The original tests stay fixed through repairs and delegated edits. File classification uses names and directories such as `tests/`, `test_*.py`, `*.test.ts` and `conftest.py`.

| Change | Copies used for each required command |
| --- | --- |
| Product files or ordinary new tests | One copy with the proposed code and all tests |
| An existing test or shared test helper changed, or a shared helper was added | First the proposed code with original tests and without new helpers, then the same code with proposed tests and helpers. Both copies include ordinary new tests. |
| A build file, a recognized command entry point or an embedded test region changed | The host reports the command outcome and requires review. A successful exit alone leaves the requirement unverified. |
| Either run failed | The requirement failed, even if the other run passed |
| No failure, but a run was refused or unavailable | The requirement remains unverified |

The two runs share the task deadline. Each goes through normal permission checks. The host checks the workspace and configured tool folders again after approval. A changed revision leaves the task unverified. The publisher keeps the original tests. These checks can only exercise what the configured commands actually run.

Native receipts include `evidence` with the task checkpoint, candidate snapshot, an input digest covering both file sets, required checks and tool directories, and per-view times and verdicts in `original` and `candidate`. A null `original` means only one copy was needed. Older records omit this field. A requirement counts once even when it ran twice.

The terminal, the desktop Checks panel and Delivery show the original and proposed test outcomes separately. Expand **Check inputs and affected files** on the desktop to inspect both revisions, the input digest and the affected tests, helpers and review paths. At most 32 paths within 4 KiB appear in the check record. The omitted count covers the rest. Detection recognizes common build files, direct script invocations and test markers in Rust, Python, JavaScript, TypeScript and JVM sources. A change above an intact test module does not by itself invalidate that module. Custom launchers and generated tests may require independent inspection.

The host records file publication separately. In JSON, `publication` lists `applied`, `pending` and `conflicts` and identifies acceptance under a `revised` specification. JSON lines use a `Publication` event. A native edit can already be on disk when verification fails or you refuse a check. Use the checkpoint to inspect or undo it. A proposal awaiting publication has not changed the project. Older journals may have no publication record.

For an approved shell or delegated batch, the host journals the ordered paths and content digests before replacing the first file. It records each completed replacement separately. Cancellation and replacement failures stop the batch. A later inspection compares the files to both versions, including the possible last replacement whose receipt was interrupted. A reverted, unreadable or unexpected file is a conflict. If the batch is partial or conflicted, review the individual paths before accepting the observed state. Declining leaves it unresolved. Recovery never repeats the command or writes the remaining files. Independent verification is still required. Changes outside the batch and conflicts block undo across those changes.

If a native requirement changes, review the files and explicitly replace the requirement with `--remove-check` and `--check`. Verify the new requirement independently. Starting a new request or reading an earlier result alone does not run a check.

Each `Checked` event includes the requirement and command in `check`, the start time in milliseconds since the Unix epoch (`started_ms`), `duration_ms`, `output` and `verdict`. Read the final `Summary` event for the changed paths, check results and overall verdict. A model's answer alone cannot establish success.

Only acceptance checks appear in `Checked` and `Summary.checks`. [Pack actions](#what-a-matching-pack-can-do) can prevent a passing verdict even if every listed check passed.

| JSON verdict | Meaning |
| --- | --- |
| `passed` | All acceptance checks passed and the task met any additional pack requirements. |
| `failed` | An acceptance check or an extra pack check failed. Repeated failure on the same revision returns `verification_failed`. |
| `not_verified` | Verification was incomplete or no checks were configured. A check that exits with 126 or 127 could not start a program and counts as incomplete. A passing pack check alone cannot verify a change. |

Both `failed` and `not_verified` cause a nonzero exit. If a limit ends the run, the error identifies that limit. Review the saved changes before resuming.

## External agents

The external worker protocols described here require Linux. Use the native kernel for Windows tasks.

The runtime can exchange a single task with a local worker that has your file and network access. Each worker gets a private home and a temporary copy of permitted project text. The controller collects changes after the worker stops, including after cancellation or a crash. Links, deletions and unsafe snapshots invalidate the proposed batch. A completion message alone never passes a project check.

In the terminal and desktop conversation, tool numbers are local to one attempt. Hook notices describe the decision without copying the hook output. Token updates are worker-reported totals and do not add charges. A completed worker tool says nothing about acceptance. Only the host reports a check result, once per requirement even when it compares two suites. The terminal also shows the underlying observations for review.

Each attempt shows up to 256 worker progress updates. A notice marks further omitted updates. Conversation text and host results continue separately. Stopping the task discards later worker updates. Reopening a desktop session reads the same ordered progress and results without rerunning a tool, check or approval. For terminal inspection of a saved desktop session use [`events --progress`](#inspect-and-resume-a-session) with the session ID, which is distinct from a proposal receipt.

When a worker exits on its own, the controller collects its final report without sending another shutdown request after the end marker. A truncated report or failed bridge still prevents acceptance.

Press Ctrl+C in the terminal or stop the active desktop task to cancel an external check. The host interrupts the local process tree and keeps results it already received, along with recorded model usage. A cancelled attempt cannot pass, start later checks, switch from the original tests to the proposed tests or publish the proposal. This includes checks on saved edits, supplementary pack checks and the fresh run after you approve revised tests. If a terminal prompt is still waiting for input, decline it.

The task deadline includes verification and accepting the preview. An expired preview cannot be applied. If cancellation arrives during file publication, the current atomic replacement can finish. Inspect the [publication record](#verify-a-change) before starting again.

[Personal hooks](#how-hooks-apply-to-external-agents) apply to every external agent.

An external worker can use a separate, single-purpose model proxy. It accepts up to eight requests on the private loopback chat route. It strips all supplied headers, rejects uploads and malformed requests, and never opens a tunnel. The host chooses a fixed provider and model. For a remote provider the project must allow its exact domain on every request, even at unrestricted access. Only the host can add provider credentials. The connection log records attempts and refusals without prompts or keys. The ordinary command proxy still allows downloads only.

See the [three-agent comparison](experiments/stage-comparison.md) to replay the same checks on a successful change, an interrupted run and a rejected patch.

### How packs apply to external agents

With `learning`, iEvolve matches [approved trial and active versions](#approve-and-confirm-a-pack) against the goal and uncommitted changes before launching DSH, Codex or Pi. It matches again on collected changes. If a match needs a model question, iEvolve uses `on_uncertain` without sending the question. The pack applies unless the setting is `skip`.

Review the versions, benefit labels, references and conditional check commands in the launch request. Your approval authorizes those checks for this run. The worker receives matching guidance, skill text and evidence requests as untrusted references. The host keeps the pack rules and check commands. With active packs, files named `policy.toml` and `checks.toml` stay out of the worker's copy. Proposals that touch these files cannot pass.

#### Evidence requests

iEvolve checks for missing citations after collecting the proposal. An evidence request cannot block an external worker's first write. With [task MCP](#give-an-agent-project-tools), DSH and Codex call `record_evidence` with the JSON object below as arguments. Without task MCP, including on Pi, only the completed final reply counts. Each citation starts a new line with `record_evidence`, a space and the object.

```text
record_evidence {"pack":"external-message-compat","key":"supported_versions","source":"file","reference":"clients.txt","quote":"Support reader v1","reason":""}
```

Use the requested `pack` and `key`. For `file`, give a project-relative path and an exact quote from the worker's original staged file. For `tool`, give the call ID and an exact quote from a result listed below. Leave `reason` empty for both. For `unavailable`, leave `reference` and `quote` empty and explain why in `reason`. Missing, rejected or unavailable evidence prevents acceptance.

| Citation route | Eligible tool result from this task |
| --- | --- |
| DSH or Codex with task MCP | Text released through `request_approval`. Copy the `reference` string returned with the text. |
| DSH or Pi final reply | Successful `read` result |
| Codex final reply | Successful `read_original` result |

#### Checks and retries

After a successful turn, iEvolve runs authorized checks for packs that matched at either stage and remain approved. Even `after_tool` checks wait until collection. Each check runs locally in a disposable copy within the remaining pack and task time. When tests change, pack checks must pass on the original tests before running on the proposed tests.

The terminal reports pack decisions and action results after collection. A failed or incomplete pack check blocks acceptance. So does a late match that required guidance or evidence the worker never received. Your acceptance checks still apply.

The lowest retry limit matched at launch applies to repeated failures with the same tool, arguments and error. iEvolve can compare linked DSH `read` and `edit` results and Codex `read_original` lookups. Pi exposes no comparable retry sequence. The terminal reports `observed`, `stopped` or `not_observable`. A stop ends the attempt with `pack_retry_limit`. A limit first matched after collection cannot stop earlier retries.

### Run Pi with local Ollama

Use the Linux x86-64 binary from [Pi 1.12.0](https://github.com/earendil-works/pi/releases/tag/v1.12.0). Check the archive SHA-256 against `993e539ef8b49a0b90e6ea2bf343521af1f340917e4bbeef66c30b71711a0966`. Put only `pi`, `package.json`, `theme/dark.json` and `theme/light.json` in a dedicated Linux program directory. Keep `pi` executable. The launcher verifies all four file digests before launch.

Start [local Ollama](#choose-a-model) with cloud access disabled and the tested `qwen3:1.7b` weights. Use a live terminal and run from the project root.

```sh
ievolve tools status
ievolve agent pi <linux-program-folder> --max-seconds 300 --check 'unit=python3 -m unittest' 'Fix the failing total in cart.py'
ievolve egress log
```

Pi runs locally with your file and network access. It has a fresh profile, a separate working directory and a private loopback bridge to the local model. A missing helper, an unexpected installation or a failed extension handshake prevents the task from starting. Files in `.pi`, `.agents`, `.ievolve` and `.git` folders and `.env` files stay out of its copy, and a proposal never changes them. Verification uses the complete project copy. It never loads project extensions or personal Pi sessions. There is no cloud fallback or task MCP support.

Review the checks and memory references in the launch request. Pi can request a read or a single exact replacement in a previously read file. Both require a separate confirmation with the exact arguments. Declining ends the attempt. Hidden paths, new files, shell commands and edits to `ievolve-checks.json` are unavailable. The host checks returned bytes against approved replacements and runs the frozen checks independently, including the original tests if Pi changed them. Review the proposal before accepting it.

The time limit covers work and verification. Choose 1 to 3600 seconds, with a default of 300. The bridge allows up to eight local requests. Cancellation stops the worker process and closes the active model connection. Interrupted proposals cannot pass. Treat optional live-build recordings as private because they include the prompt, file contents and replies.

The [cart example](../tests/fixtures/pi/cart.json) records a local Pi run that corrected subtraction in a total. The offline test replays the RPC events and approvals, using the recorded stop reasons to simulate the model bridge. A separate command test runs the same Python check on the original and corrected copies. Neither test needs Pi, a model or a sign-in.

### Run DSH with local Ollama

Use a dedicated Linux program directory containing the Node 24.24.0 executable as `node` and `@deepseek-ai/dsh@0.3.0-rc.4` with its dependencies under `node_modules`. Keep profiles, credentials and unrelated files out of this directory. The agent can read the whole directory. Start Ollama on loopback with cloud access disabled and the local `qwen3:1.7b` model. No sign-in is needed.

```sh
ievolve tools status
ievolve agent dsh <linux-program-folder> --max-seconds 300 --check 'unit=cargo test --offline' 'Fix the failing unit test'
ievolve egress log
ievolve agent delete <run-id>
```

The CLI requires a live terminal. Review the installation, the project's `ievolve-checks.json`, any extra `--check` commands and the check tool folders before granting this run. Each launch verifies the local model digest, both program versions and the effective ACP profile. The pinned profile disables session uploads, feedback and telemetry, and offers only read and edit. A failed check at startup stops the launch.

Before launch, review the IDs of confirmed project memories included in the task. The local model can receive local-only entries. The prompt includes project instructions, recalled references, the exact checks and the goal. Only the host can grant permissions. If a selected memory changes or is disabled, iEvolve stops before the next model request. A prompt over 16 KiB stops the run before dispatch. See the [recorded example](../tests/fixtures/acp/dsh-brief.json).

One turn can make several model requests. The worker and verification share a time budget of 1 to 3600 seconds, with a default of 300. The host enforces time and zero cloud spend. It observes model requests and reports total tokens when all responses supply usage. Missing usage is unknown. Progress and one-time ACP permission requests appear in the terminal.

Each check starts from a fresh copy with the proposed changes. Missing checks, a failed check, an interrupted worker or unsupported changes prevent acceptance.

External proposals follow the same [test classification and verification rules](#verify-a-change). If all original checks finished and only the proposed tests pass, the terminal and the single-executor desktop flow can ask you to adopt the revised specification explicitly. Review both results and the exact changes. Approval starts a fresh run of every required command on the proposed files within the original deadline. The project and tool folders must still match. A failed or incomplete recheck prevents publication. The old requirement remains failed even after applying a newly verified specification. Executor comparisons only offer proposals that passed the original requirements.

iEvolve recognizes tests by common file and folder names, such as `tests/`, `test_cart.py`, `cart.spec.ts` and `CartTest.java`. It lists changed and added tests before it asks. It also lists changes to files that can decide what a check runs but hold other settings or code, such as `package.json`, a script named in the check, or a Rust file with its own tests. These files are not restored for the first run, so review them yourself.

Inspect the before and after text. Only an explicit acceptance can write to the original project. The host checks for concurrent changes before publication and again at each replacement. It compares the staged project and tool folders with the verified candidate after the last replacement. If a later replacement fails, earlier accepted files may have been written.

Run `ievolve agent status <run-id>` in the original project to inspect applied, pending and conflicting paths. This reads the current files against the encrypted publication record. A proposal that passed checks on a disposable copy can still leave the project only partially updated. Review any conflicts and verify the actual project before starting a fresh task. The desktop also recovers these paths when you reopen an interrupted publication. Runs from older versions and proposals that never entered publication may have no per-file record. Once publication starts, `agent continue` and `agent restart` cannot reuse the saved proposal.

The session directory is discarded as soon as the worker stops. The run ID identifies a project-specific receipt with usage and verdict. Deleting it removes any saved edits for this run and leaves the project and the connection log intact. Live test builds also support an explicitly approved `--record` file outside the example project. It contains private ACP messages and must be sanitized before sharing. See the [offline example](../tests/fixtures/acp/dsh-local.json).

### Run DSH with a dedicated sign-in

Sign in to the pinned DSH release with a new, private `DSH_HOME` on the host. Keep it separate from the checkout and all Linux program and check tool folders. The worker gets an empty profile and a placeholder credential. Only the host reads the dedicated grant. It never copies that profile into the project.

```sh
ievolve egress selected api.deepseek.com
ievolve agent dsh <linux-program-folder> --dsh-home <private-profile> --max-requests 4 --max-seconds 180 'Fix the failing unit test'
ievolve egress log
```

The first command replaces the project's destination list. Review it before confirming. Launch also needs explicit approval for this provider, including the displayed cloud-eligible references. Local-only memories are excluded. The host checks the account and model listing and signs requests only for `deepseek-flash` at `api.deepseek.com`. A changed sign-in, revoked access or failed provider request stops the run. No fallback runs.

Set both options to use the account. Choose 1 to 8 model requests. Each allows up to 64 KiB of incoming JSON and 2,048 output tokens. The host enforces the request count and runtime. It observes turns and token usage when available. Billing is unknown. Use the provider's spending controls before approving a run.

### Run Codex with an API key

Place only the Linux x86-64 `codex` binary from `@openai/codex@0.137.0-linux-x64` in its own directory. The worker checks its digest and runs an ephemeral app-server thread in a new private home. It cannot use your usual Codex profile. Only the host uses the OpenAI key imported into the system credential store.

```sh
ievolve egress selected openai api.openai.com
ievolve agent codex <linux-program-folder> --max-requests 5 --max-seconds 180 'Fix the failing unit test'
```

The first command replaces this project's egress selection. Both grants are required even for an unrestricted project. Review the launch prompt before paying for inference. Each run enforces its time limit and a cap of 1 to 8 requests to `gpt-5.4-mini`. Each request has a 96 KiB input limit and a 2,048 token output limit. The controller observes turns and reported tokens. Currency cost is unknown.

The model receives the task, instructions, cloud-visible references, checks and the first 512 staged names. It can request original text by relative path with `read_original` (400 lines or 32 KiB per read). Files in `.codex` folders stay out of its copy. A patch that touches such a folder is declined without asking you, so accepting a proposal leaves your settings unchanged. Verification uses the complete project copy. Shell commands and hosted tools are disabled. Approving a patch allows only that proposal in the disposable copy. Review the independent checks and the exact changes before a separate decision to publish. The same rules for test changes, failed checks and recovery apply as for DSH.

Press Ctrl+C to cancel an active turn. The host interrupts the turn, drops any pending model connection and stops the worker process tree. If an approval prompt is waiting, decline it. See the [recorded example](../tests/fixtures/acp/codex-brief.json) and [sandbox experiment](experiments/agents.md#signed-follow-up-for-40).

### Give an agent project tools

Add `--task-mcp` to `ievolve agent dsh` or `ievolve agent codex` to offer three MCP tools. A matching pack that requests evidence at launch adds `record_evidence`. Task MCP is off by default. Review the launch request. The agent starts its stdio client inside the private workspace. The MCP Unix socket lives in the task’s temporary directory. The model bridge uses an ephemeral loopback port and a unique route per task.

| Tool | What the agent can request |
| --- | --- |
| `search_memory` | Up to ten matching project references with a source, creation time and ID. The results are untrusted reference material. A cloud model cannot retrieve local-only entries. Review the exact results before sharing them with that provider. A change to a returned entry stops the next send. |
| `submit_evidence` | One observation up to 500 characters when the project has enabled evidence collection. It is stored as outside content and a candidate. Inspect it with `ievolve memory show ID` and confirm it yourself with `ievolve memory confirm ID` if it is correct. |
| `request_approval` | A single release of original text from a staged file, up to 8 KiB. Review the exact text and destination. Each new request needs a separate decision. When citations are enabled, eligible releases include a `reference` string for `record_evidence`. This tool grants no new paths, command execution or network access. |
| `record_evidence` | Answer a pending [pack citation request](#how-packs-apply-to-external-agents) for this task only. It creates no memory candidate and grants no permission. |

Codex can ask for a tool call before the host asks whether to release its result. These decisions apply only to that invocation. A private recording can include tool exchanges. The [two example recordings](../tests/fixtures/acp/task-mcp.json) omit private metadata.

### Recover a failed or interrupted agent run

A run that fails verification or stops partway saves its supported edits, original goal, checks and remaining limits in the project's encrypted store. The account grant and agent conversation stay out of that record. The host checks storage before launch. Keep the run ID printed by the CLI.

If a pack applied at launch or after collection, both `agent continue` and `agent restart` stop before using any remaining allowance. The isolated recovery session cannot verify the original pack requirements. Start a fresh task in the project. You can still delete the saved run.

```sh
ievolve agent continue <run-id>
ievolve agent restart <run-id>
ievolve agent delete <run-id>
```

Continue reserves the remaining time and model calls once. It checks saved edits first. If they pass, review them immediately without another model request. Restart begins with the unchanged project and a fresh local budget using the original time limit. Both require explicit approval for the built-in agent to edit a disposable copy and run local commands with your file and network access. They use only the pinned local Ollama model. When continuing a paid run, no provider grant is inherited. A changed checkout stops recovery.

Before starting a continuation, iEvolve reserves its remaining allowance so another controller cannot spend it again. If the controller itself exits unexpectedly after reservation, the saved edits stay encrypted and restart remains available. A failed follow-up gets a new run ID. Independent checks use the original tests, and publication still requires acceptance. Delete removes the selected receipt, per-file publication record and any encrypted handoff. It leaves the project and connection log alone.

### Reproduce the Codex sandbox experiment

The [signed trial](experiments/agents.md#signed-follow-up-for-40) used a private app-server profile and a separate Responses endpoint. To repeat the edit and cancellation offline, set `IEVOLVE_TEST_CODEX` to a dedicated Linux directory containing only the tested `codex` binary and run the following command. The test uses the recorded tool call without a key.

```sh
cargo test -p ievolve-runtime --features live --lib codex_trial:: -- --include-ignored
```
