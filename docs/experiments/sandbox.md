# Windows command isolation

> Historical experiment. The current clients [run commands locally](../cli.md#run-commands-locally) with the current user’s file and network access. The probes and installation steps below describe retired versions.

## Native process container trial on Windows 11 build 26300

The Windows-only backend in `crates/sandbox/src/windows` uses MXC SDK 1.3.0. The original startup failure below reproduced with all Win32k calls disabled. Using container-level UI isolation with Win32k available let PowerShell, Git, Node and Cargo run in the same policy. Clipboard access, input injection, system settings and desktop control remain disabled. The shell checks that its provider and native working directories agree. Denying the entire profile containing the private copy made PowerShell select the volume root.

### Reproduce the checks

On a Windows host with native process container support, use these PowerShell commands from the repository root. Supply trusted installation directories. The Rust path must be the toolchain itself. The two public tests contact example.com on port 443 over IPv4 and IPv6 respectively and resolve example.net. Use `--skip outbound_public` for local testing only. A host without working public IPv6 cannot establish the IPv6 control.

```powershell
$env:IEVOLVE_TEST_GIT = Split-Path (Split-Path (Get-Command git.exe).Source)
$env:IEVOLVE_TEST_NODE = Split-Path (Get-Command node.exe).Source
$env:IEVOLVE_TEST_RUST_TOOLCHAIN = rustc --print sysroot
cargo test --locked -p ievolve-sandbox --lib windows:: -- --include-ignored --test-threads=3
```

| Check | Observed result |
| --- | --- |
| Trusted loopback probes | TCP and UDP reached the host on IPv4 and IPv6 with loopback allowed. Repeating the same script with the production offline policy yielded no accepted connections or datagrams on any of the four sockets. A failed positive control is inconclusive. |
| Incoming TCP and UDP | With loopback permission the host connected to a live TCP listener and delivered the expected UDP byte inside the container, on both IPv4 and IPv6. With permission denied, host TCP connections failed. Neither listener had a pending TCP connection or a readable datagram after the host attempted delivery. |
| Public IPv4, IPv6 and DNS | The host could connect over both address families. For each family the result was the same. An offline direct connection returned `AccessDenied` and name resolution returned `HostNotFound`. A tightly scoped TCP exception for the resolved address connected and the lookup succeeded. A fresh offline container again refused both. |
| Workspace | Private Desktop writes and SSH reads failed. Editing the copy succeeded. A read-only copy rejected writes. Named streams, binary files, deleted inputs and reserved names invalidated the whole proposal. |
| Process lifetime | A cancelled job released the exclusive file held by its child. A timeout published no changes. Bounded output retained independent file results. |

### Interrupted jobs and concurrent copies

The controller test starts a second instance of the test executable with a private staging location. Three generations of PowerShell each hold an exclusive file open in one writable copy. The observer confirms all three locks, terminates only its child controller and checks the locks again. On this host all three files were readable within five seconds of controller exit. The project stayed unchanged. Without a destructor the private copy remained. The next stage removed it while a second live container kept its copy and answered through its original pipes.

Separate tests give a concurrent command the exact names of another job's source and scratch files. Reading and overwriting those files failed while writing its own file succeeded. Recovery tests cover a locked file, a copied lease, a replaced directory, hard links, symbolic links, a junction and a redirected cache. The ownership check is local to the account. It does not defend against an administrator or a malicious program already running with unrestricted access to that account.

The regular self-check uses only synthetic files and local loopback controls. Only the opt-in tests use public endpoints. This trial measures specific operations on one Windows host. It does not capture system-wide packets or establish all possible OS service behavior. Account policies, security software and OS features can differ. See the [MXC network policy](https://github.com/microsoft/mxc/blob/main/docs/backends/process-container/networking.md) and [filesystem policy](https://github.com/microsoft/mxc/blob/main/docs/backends/process-container/filesystem.md). Unlisted files can have OS-provided access through Windows ACLs.

## Earlier comparison on Windows 11 build 26300

The original comparison selected Bubblewrap in a Linux distribution after the native startup failure. Its results are retained here for reference.

A release probe used mxc-sdk 1.3.0 with ProcessContainer, an explicit environment, no network, UI disabled and a temporary project. Git, Node, Cargo and a standalone Rust helper exited during initialization with `0xC0000142`. The SDK identifies blocked Win32k calls as a possible cause. No UI or host access was enabled to work around this. The MXC file and cancellation probes never reached their assertions.

Three runs on WSL2 with Bubblewrap 0.12.0 passed in fresh temporary directories. Each run initialized a Git repository, ran `git status --short`, ran `npm test` with Node 24.12.0 and compiled and ran one Rust test with Cargo 1.97.1 offline. Both test commands wrote distinct markers that the host checked. The Linux toolchains were unpacked into temporary storage without a system install.

| Permission | MXC request | WSL2 rule and observation |
| --- | --- | --- |
| Edit the project | Project in `readwrite_paths` | Only the temporary project was bound writable. The root was remounted read-only. A write one directory above the project failed. |
| Use installed tools | Read-only tool and SDK paths | Read-only system tools and temporary toolchains. No host drives mounted in the sandbox. |
| Keep private files inaccessible | Explicit `denied_paths` entry for a synthetic home directory's `.ssh` | A clean, read-only home was mounted. Opening the synthetic directory succeeded outside and failed inside. No real user directory was inspected. |
| Keep host settings private | Disable environment inheritance | Clear the environment, supply tool paths and temporary caches, disable global Git configuration and use offline package managers. |
| Deny network and desktop access | Deny ingress, host loopback and egress. Disable UI. | Separate network and IPC namespaces with no display sockets. No host proxy was passed through. |
| Cancel the command tree | Kill and wait on the MXC process | New PID namespace, new session, no capabilities, nested user namespaces disabled and parent-death termination. After cancelling the launcher, all four previously live process handles signalled exit within three seconds in each run. |

**Pending verification.** The release build had an empty `MXC_TELEMETRY_COMPONENT_PATH`. The generated provider reported `IS_UTC_ROUTED = false` and the build reported `MXC_BUILD_REQUIRED_COLLECTION_ELIGIBLE=0`. These are build checks. A process-scoped traffic capture still requires additional privileges. No claim about observed external connections is made.
