# Run your first iEvolve task

Build the terminal client, check its sandbox and ask it to read a small shopping cart example. You can use OpenAI or a local model. The first task is read-only and needs no other coding agent.

## 1. Prepare the host and sandbox

Install Git and [Rust through rustup](https://rust-lang.org/tools/install/) on the machine where you run iEvolve. The checkout pins the Rust toolchain in [rust-toolchain.toml](../rust-toolchain.toml).

| Host | Build and credential storage | Where commands run |
| --- | --- | --- |
| Windows | Build in PowerShell with the Visual Studio C++ Build Tools. Sessions use Windows Credential Manager. | In a native MXC process container running Windows PowerShell. Use an updated Windows 11 machine with process containers, deny-path support, loopback networking and a local NTFS profile. |
| Linux | Use a C toolchain, `pkg-config` and OpenSSL development headers. Sessions need an unlocked Secret Service on the user's D-Bus session. | On the Linux host, in a private namespace. |

On Linux only, install [Bubblewrap](https://github.com/containers/bubblewrap) and [Python 3.9 or newer](https://docs.python.org/3/library/socket.html#socket.recv_fds) on the host. The sandbox needs `/usr/bin/bwrap` with [`--disable-userns`](https://manpages.debian.org/testing/bubblewrap/bwrap.1.en.html), `/usr/bin/python3` and working unprivileged user namespaces. A host toolchain or a project dependency directory does not automatically appear inside the sandbox.

## 2. Build and check the two executables

Run these commands in a terminal. If you already have a checkout, run just the build command at its root.

```sh
git clone https://github.com/mxsm/iEvolve.git
cd iEvolve
cargo build --locked -p ievolve-cli -p ievolve-process
```

Keep `ievolve` and `ievolve-host` together in `target/debug`. To use them from the example project, add that directory to the current terminal's search path.

**Windows PowerShell**

```powershell
$env:Path = "$(Resolve-Path .\target\debug);$env:Path"
```

**Linux**

```sh
export PATH="$PWD/target/debug:$PATH"
```

Check the installation before granting access to any project.

```sh
ievolve --version
ievolve sandbox check
```

Look for `Sandbox checks passed.` The check uses temporary files. It verifies that a private file, a write outside the project and a direct network connection are blocked while a project edit succeeds. If it fails, run `ievolve doctor` for a suggested fix, and check the helper location before trying to run commands.

## 3. Choose one way to ask the first question

Change into the [shopping cart example](../tests/fixtures/js-cart) from the checkout root. In PowerShell, run `Set-Location -LiteralPath .\tests\fixtures\js-cart`. On Linux, run `cd tests/fixtures/js-cart`.

The quickest way is to run the interface with your question. It asks for a key or a local model and for access to the project, then sends the question. See [Set up in the interface](cli.md#set-up-in-the-interface).

```sh
ievolve "What function is exported in cart.js? Check the file first."
```

The conversation stays in the terminal after you exit, and `ievolve -c` continues it. The steps below do the same with single commands, for example for a script.

Stay in this folder for all remaining commands. iEvolve treats it as the project root. You can verify the answer by reading [`cart.js`](../tests/fixtures/js-cart/cart.js) without installing Node.js.

### OpenAI

Paste the API key when `ievolve login` asks for it. The terminal does not show it. Keep the key itself out of shell commands and prompts.

```sh
ievolve login
ievolve egress status
ievolve egress allow openai
```

iEvolve verifies the key with OpenAI and stores it in the system credential store. Project permission is separate. Review the directory and disclosure, then answer `y` only if you agree to send the conversation, project instructions, files the model reads and command output to OpenAI. This grant leaves command downloads disabled on a new project.

The default model is `gpt-6.1-terra` at medium effort. This request can incur API charges. The dollar limit applies to this run and may stop it before the next request.

```sh
ievolve exec --max-usd 0.25 "What function is exported in cart.js? Check the file first."
```

### Local Ollama

You can skip key import and project authorization. Download [Qwen3 1.7B](https://ollama.com/library/qwen3:1.7b) before disconnecting. Run [Ollama](https://docs.ollama.com/api/openai-compatibility) on the client host at `127.0.0.1:11434` with `OLLAMA_NO_CLOUD=1` and `OLLAMA_CONTEXT_LENGTH=8192` set for the server. The encrypted session still needs the system credential store.

```sh
ollama pull qwen3:1.7b
ievolve exec --model qwen3:1.7b "What function is exported in cart.js? Check the file first."
```

## 4. Check the answer and continue

The answer goes to standard output. The session ID, the files that the model read and any check results go to standard error. Look for `Read cart.js` and an answer naming `totalCents`. Check the source if the model guesses or skips the read.

This illustrative excerpt shows both streams:

```text
Session 0123456789abcdef0123456789abcdef
• Read cart.js
The cart total comes from totalCents.
```

Add `--json` to get one [event](cli.md#run-one-task-from-a-script) per line for a script.

To continue in the terminal interface, replace `SESSION_ID` with the ID on the first line.

```sh
ievolve resume SESSION_ID --max-usd 0.25
```

Ask how the function handles an empty cart. The session keeps its model. Each new run has its own [limits](cli.md#limits). Type `/exit` to leave.

If you used OpenAI, review the project's connections with `ievolve egress log` and withdraw its grant with `ievolve egress revoke openai` when finished.

For a task that changes files, follow the [worked bug fix](experiments/real-task.md). The [CLI guide](cli.md) covers planning, approval, required checks and undo.
