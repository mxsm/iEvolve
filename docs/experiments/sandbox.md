# Windows command isolation

## Sandbox trial on Windows 11 build 26300

**Decision.** Use WSL2 with Bubblewrap as the first command backend on this host. Keep the sandbox interface independent of the backend. If isolation cannot be established, refuse to run the command. Docker was unnecessary because the WSL2 fallback passed.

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
