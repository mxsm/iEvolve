# Ask a question about a project

Build the command with `cargo build -p ievolve-cli` from the repository root. Run the binary from the project directory. Import an OpenAI credential once, then authorize each project from an interactive terminal.

```sh
ievolve auth openai --from-file <key-file>
ievolve egress allow openai
ievolve run --json --max-turns 8 --max-usd 0.25 "Where does the parser reject empty input?"
ievolve egress revoke openai
```

The current directory is the project boundary. The default limits are 16 model turns and USD 3. Use a positive decimal amount with up to six fractional digits. Before each attempt the client reserves an estimate for the full request and maximum output, so it may stop early. A lost response can still incur costs and retains its reservation.

Each line on standard output is one JSON event. Join `Text` deltas for the answer. A `Discarded` event invalidates provisional output from the current attempt. `ToolStarted` and `ToolFinished` share an ID. Each `Usage` event gives the provider's token counts including cached input, and a per-response cost estimate in millionths of a dollar. Errors go to standard error and the process exits unsuccessfully.

The read-only loop searches for case-sensitive literal text and reads numbered lines of UTF-8 files. It skips ignored paths, links, Git metadata, environment files and binary content. Each result is limited to 4 KiB. Files over 1 MiB are skipped. A search is bounded by 20,000 entries, 32 MiB and a cooperative three-second deadline. A missing match does not establish that a symbol is absent from the entire project.

## Inspect and resume a session

The first event of an authorized run gives the session ID. Keep that ID to continue in the same project.

```sh
ievolve watch --json <session-id>
ievolve resume --json <session-id> --max-usd 0.25 "Which tests cover that case?"
```

`watch` prints a point-in-time snapshot of the saved JSON request bodies in order. It can run while another terminal controls the session. Run it again to see newer requests. It does not require cloud access. Keep this output private. The bodies contain the conversation and any project data sent to the model, with recognized credentials masked. No HTTP headers are included.

Every attempt is committed to the encrypted journal before sending. A saved attempt can therefore exist even if the network request never arrived. Only complete authenticated records are visible. To continue, `resume` checks project consent, takes the session lock and appends a new question to the previous conversation. Each command has its own spending and turn limits. If the previous reply was interrupted, the last saved input is available. A tool call awaiting results is never replayed automatically.

Only one controller can write to a session. A competing controller exits with `session_busy`. The operating system releases the lock when the owner exits, including on forced termination.

The observer metadata is authenticated against the session and the location of its private state directory. Copying or moving that directory invalidates the binding. A journal created before this metadata was introduced must be opened once by its controller before it can be watched.

## Permissions and plans

`run` and `resume` accept `--mode read-only` (default), `--mode ask` or `--mode auto`. All three expose the same tool definitions. Read-only allows inspection of files. Ask requires a separate approval for each command or process operation. Auto still enforces the sandbox and policy. An unavailable sandbox restricts the run to file inspection. Refusing a command blocks further commands in the session because arbitrary shell actions cannot be reliably distinguished.

```sh
ievolve run --json --plan "Plan how to verify the parser"
ievolve resume --json <session-id> --approve-plan "Start with the first step"
```

Plan mode defaults to automatic inspection in a read-only sandbox. To require confirmation for commands as well, add `--mode ask`. The last task list and final proposal are saved together. Resuming without approval keeps the session in plan mode. Use `--approve-plan` to review the full proposal and confirm it once. This defaults to ask mode. A plan approval alone never approves individual commands.

`Plan`, `Question` and `ApprovalRequested` are JSON events. The CLI prompts on standard error when both it and standard input are terminals. Only the exact answer `yes` at an approval prompt grants permission. Answers to model questions are sent to the model as data. Without a terminal the agent learns that nobody can answer and pending actions stay unapproved.

## Run commands in a read-only sandbox

Build both the CLI and its process helper with `cargo build -p ievolve-cli -p ievolve-process`. Keep the two executables together. The backend uses Bubblewrap and Python 3 on Linux. On Windows it runs them in the default WSL2 distribution. It requires working unprivileged user namespaces. A missing backend fails closed.

```sh
ievolve sandbox check
ievolve run --json --sandbox "Use wc to count the lines in cart.js"
```

The self-check uses synthetic files. It tries to write outside the project, read a private file, connect to an external address and edit a dedicated writable test project. The first three probes must be blocked. The last must succeed.

`--sandbox` allows automatic commands and keeps workspace writes disabled. Each command gets an isolated Linux process tree, a clean environment, no network and its own view of permitted project text. The view is transferred through a pipe and mounted from memory. It excludes links, ignored paths, private key files, Git metadata, binary content and build output. Git history and installed project dependencies are unavailable. Use small projects within the scan limits and the command snapshot limits of 2,048 files, 32 MiB of text and 256 KiB of path names.

Commands have a 60-second timeout and a 64 KiB output budget. Up to four background jobs can run at once. The process tool can read new output, send up to 4 KiB of input or stop a job. Remaining jobs stop at the end of the run. The journal records the intent before dispatch and the result afterwards. A pending command after interruption blocks another dispatch until checked.

For local verification build the process helper first and run `cargo test -p ievolve-sandbox -p ievolve-runtime -- --include-ignored`. The default offline suite marks the live sandbox cases ignored on hosts that may lack namespace support.

## Edit files, run checks and undo

```sh
ievolve run --json --mode ask --deny-write deploy "Fix the parser and check the result"
ievolve undo <session-id> 1
```

Choose `--mode ask` to review commands and the complete before and after text of each write. Use `--mode auto` to allow changes within policy. Repeat `--deny-write` to protect more paths. Denials apply to the whole session, including later invocations and writes proposed by a shell. An existing file must be read again after it changes. Edits require one exact match. Whole-file writes can create a new text file under an existing directory. Both refuse hidden-key placeholders.

Foreground shell commands in these modes work in a disposable copy. Each changed file is checked against the original bytes and permissions before publication. Only ordinary UTF-8 text changes are supported. File deletion, changes to ignore rules, links and binary output cannot be published. Background processes stay read-only. Checks and plan-mode commands always discard their temporary writes. The writable copy and temporary directory each have a 64 MiB limit. Git metadata remains unavailable and the network stays blocked even when a command is approved.

The `Checkpoint` event gives a one-based message number. Undo restores files and the conversation to just before that message, preserving the audit history and permission refusals. Files added by the agent move into private storage. External changes can block undo. Stop other writers before running it. Project snapshots are local Git objects in the private state directory. They preserve original file bytes, including any sensitive contents in tracked source. Ignored files, Git metadata and environment files are excluded. Older sessions keep their original tool set.
