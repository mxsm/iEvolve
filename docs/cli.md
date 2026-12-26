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
