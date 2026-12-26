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
