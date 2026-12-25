# Desktop verification

The sample build runs on Windows with WebView2. Run the commands in [the setup guide](README.md) from the repository root. Keep the packaged checks separate from the Vite tests, since the development server has no packaged content security policy.

## First screenshot review

- [ ] A maintainer has reviewed the first 88 screenshots and confirmed the intentional differences. This remains open in #14.

Open `ui/test-results/screens/index.html` after `npm --prefix ievolve-app/ui run test:desktop`. Each row links to the full PNGs from the installed Microsoft Edge. The two columns show 1440×900 and 1024×680, with a dark pair followed by a light pair. The test waits for screen-specific content, fonts and images, checks the theme, image dimensions and horizontal overflow, and fails on uncaught page errors.

Candidates are generated separately from reviewed images. Only after review, copy the approved PNGs to `ui/tests/reviewed/` and commit the complete set. Once that directory exists the test requires all 88 files and compares PNG bytes. Use matching Edge, Windows fonts and display settings when investigating a difference. The test never overwrites the reviewed images.

### What to compare

| Screens | Expected behavior and intentional differences |
| --- | --- |
| Home, preflight | The title bar identifies sample data. The plus button inserts a sample task. The project is selectable and the branch is fixed to main. The atom uses a static orbit on the home page. |
| Development, waiting for approval, preview | The left rail has a numeric waiting count. The transcript opens at the latest message and scrolls independently. A dedicated control can open approval in a separate window. The preview is a local table with selectable columns. |
| Interrupted execution, crash recovery | Each choice changes the in-memory example. The compact view may require scrolling up for earlier context. The action controls and the message composer remain available. |
| Overview, delivery, comparison | Counts and times follow the sample sessions. Disconnected and recovered work is separate from running work. Timeline points have keyboard focus and descriptions. Unrelated changes move below the evidence on compact layouts. |
| Memory, packs, executors | The memory header includes a project picker. Compact layouts stack proposals and label the selected point. Evaluations and executor trials use examples. |
| MCP services, skills, access | Commands, environment variable names, skill effects and connection counts come from the sample records. No environment values or real services are used. Long lists scroll inside the page. |
| Settings | The screenshot uses the model tab. Keyboard and accessibility tests also cover the five other groups. Appearance and animation preferences persist. Model evaluations and system changes are simulated. |
| First run, sandbox unavailable | Both results are scripted, including the alternatives. Read-only mode remains visible until recovery or the end of the sample session. |
| Error cards | The development-only sheet collects all eight notices. At minimum width it becomes a scrollable two-column grid. The packaged checks visit each notice in context. |
| Approval, tray | The 640×620 and 400×620 panels are centered on each test canvas at their native logical sizes. The desktop positions the tray panel inside the monitor work area. |

Chinese text uses system fonts. Narrow layouts reduce margins and rail width. Wide layouts limit line lengths, center reading areas and allow charts and side panels to use the remaining space. Window controls and sample-state labels stay visible. The separate startup animation is tested at launch and is outside this 22-screen set.

## Keyboard and accessibility

The Edge run uses Tab, arrows, shortcuts and text entry at 1024×680 to create a task, search sessions, approve or deny, comment on a diff, queue and stop, recover, inspect monitoring and delivery, choose a result, manage sample data, change settings and exercise first run. It also runs every error action and checks the standalone tray and approval entries. Closing search with Escape must leave a pending approval intact.

Axe runs its default rules without exclusions on 38 states for each theme and size. Serious or critical violations fail the run. Inspect `ui/test-results/accessibility.json` for incomplete checks and lower-impact results. On the verification machine there were no reported violations across 152 scans. Some contrast checks needed human judgment. Representative color pairs were checked, including diff numbers on removed lines, the waiting badge and memory labels. Speech output with assistive technology is still unverified.

## Packaged release checklist

Run `npm --prefix ievolve-app/ui run test:packaged` after building. The checks use a fresh profile and a temporary loopback connection to the test process. The released app has no test switch or additional permissions.

| Check | Observed on the Windows development machine |
| --- | --- |
| Content and transport | 37 page states and eight contextual notices rendered. Script, form and button markup remained literal in a message, file name, terminal and raw log. No injected controls or dialogs appeared. |
| Command scope | The main, splash, approval and tray windows rejected all 47 tested ungranted calls. Rust tests also check a window without a capability. |
| Network | 97 page requests and 167 WebView2 NetLog URL entries were local resources or IPC. WebView2 logged a UDP connect to `[2603:1020:201:10::10f]:443` with no socket bytes sent. No external page request was observed. This used browser instrumentation, without a system-wide packet capture. |
| Startup | Normal playback, click, Space, disabled animation, reduced motion and a simulated media error all reached the main window. Disabling script execution in an isolated launch still showed the window in 7.46 s. A second launch focused the same window. |
| Layout | Maximized the packaged window to 2560×1392 logical pixels on a 150% display and checked 24 main-window states per theme. Restored, moved and resized it to 1024×680. The same 24 states rendered with offline emulation. Also checked four pages at an emulated 100% WebView2 scale. |
| Approval and tray | Opening search and pressing Escape preserved the request. Ctrl+Enter in the separate approval updated the main window. Close hid the window. A simulated native tray event opened the panel inside the work area and reopened monitoring. |
| Shutdown | Tray quit returned code zero. No WebView2 process remained for the test profile. |

### Timings

The measurements below are from a local release build. The test prints results against budgets on each run. Rendering speed depends on hardware and load.

| Scenario | Target | Observed |
| --- | ---: | ---: |
| Launch to home controls and fonts ready, including test attachment | 1,500 ms | 1,282 ms |
| Hash change to a frame containing the destination content, 17 switches | 100 ms | 11.5–93.8 ms |
| 5,000-line diff, worst frame interval | 50 ms | 16.8 ms |
| 1,000-message conversation, worst frame interval | 50 ms | 16.8 ms |

Each scroll ran 161 steps through the last row with no recorded long tasks. First visits to deferred pages originally took 313–342 ms. Including the local page modules with the main view removed that delay.

Still outstanding are the first maintainer review, physical mixed-DPI and taskbar interaction, system snap and drag gestures, a physical IME candidate selection, dedicated screen reader testing and installation on a clean machine. These checks do not exercise a real execution kernel.
