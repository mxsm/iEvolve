# Desktop verification

The sample build runs on Windows with WebView2. Run the commands in [the setup guide](README.md) from the repository root. Keep the packaged checks separate from the Vite tests, since the development server has no packaged content security policy.

## First screenshot review

- [ ] A maintainer has reviewed the first 88 screenshots and confirmed the intentional differences. This remains open in #14.

Run `npm --prefix ievolve-app/ui run test:desktop` and open `ui/test-results/screens/index.html` in the app directory. Use the filters to compare one screen across languages, themes or sizes. Click a candidate to view its full PNG.

The installed Microsoft Edge captures 22 screens in Simplified Chinese and English, each in dark and light themes at 1024×680, 1440×900 and 2560×1392. This produces 264 candidates, including the 88 original Chinese combinations. The test waits for the screen content, fonts and images. It checks the language, theme, dimensions, horizontal overflow and uncaught page errors. English views keep the native name 简体中文 and show source text, command output and logs verbatim.

Keep the candidates separate from reviewed images. The first set still needs maintainer review. Add a complete approved set to `ui/tests/reviewed/` only after review. If that directory exists, the test requires every candidate to match its corresponding PNG byte for byte. Use matching Edge, Windows fonts and display settings when investigating a difference. The test never overwrites the reviewed images.

### What to compare

| Screens | Expected behavior and intentional differences |
| --- | --- |
| Home, preflight | The title bar identifies sample data. The plus button inserts a sample task. The project is selectable and the branch is fixed to main. The atom uses a static orbit on the home page. |
| Development, waiting for approval, preview | The left rail has a numeric waiting count. The transcript opens at the latest message and scrolls independently. A dedicated control can open approval in a separate window. The preview is a local table with selectable columns. |
| Interrupted execution, crash recovery | Each choice changes the in-memory example. The compact view may require scrolling up for earlier context. The action controls and the message composer remain available. |
| Overview, delivery, comparison | Counts and times follow the sample sessions. Disconnected and recovered work is separate from running work. Timeline points have keyboard focus and descriptions. Unrelated changes move below the evidence on compact layouts. |
| Memory, packs, executors | The memory header includes a project picker. Compact layouts stack proposals and label the selected point. Evaluations and executor trials use examples. |
| MCP services, skills, access | Commands, environment variable names, skill effects and connection counts come from the sample records. No environment values or real services are used. Long lists scroll inside the page. |
| Settings | The screenshot uses the model tab. Keyboard and accessibility tests also cover the five other groups. Language, appearance and animation preferences persist. Model evaluations and system changes are simulated. |
| First run, sandbox unavailable | The language selector is available with either result. Both the checks and alternatives are scripted. Read-only mode remains visible until recovery or the end of the sample session. |
| Error cards | The development-only sheet collects all eight notices. At minimum width it becomes a scrollable two-column grid. The packaged checks visit each notice in context. |
| Approval, tray | The 640×620 and 400×620 panels are centered on each test canvas at their native logical sizes. The desktop positions the tray panel inside the monitor work area. |

Chinese text uses system fonts. Narrow layouts reduce margins and rail width. Wide layouts limit line lengths, center reading areas and allow charts and side panels to use the remaining space. Window controls and sample-state labels stay visible. The separate startup animation is tested at launch and is outside this 22-screen set.

## Keyboard and accessibility

The Edge run uses both languages. It uses Tab, arrows, shortcuts and text entry at 1024×680 to create a task, search sessions, approve or deny, comment on a diff, queue and stop, recover, inspect monitoring and delivery, choose a result, manage sample data, change settings and exercise first run. It also runs every error action and checks the standalone tray and approval entries. Closing search with Escape must leave a pending approval intact.

Axe runs its default rules without exclusions on 38 states per language, theme and size. These include the 22 pictured states, five other settings groups, eight contextual error cards and three stress cases. The approval and tray panels also run at their native logical sizes. Serious or critical violations fail the run. Inspect `ui/test-results/accessibility.json` for results from all 456 scans, including lower-impact findings and incomplete checks requiring human judgment. Automated checks do not establish how a screen reader speaks the content.

## Packaged release checklist

After building, run `npm --prefix ievolve-app/ui run test:packaged`. The checks use a fresh WebView2 profile and temporary loopback debugging for the test processes. The released app has no test switch or additional permissions. For a running instance, use the separate verification build described in [the setup guide](README.md).

The packaged checks create an isolated recent project and verify its removal through real IPC. They exercise native window visibility, command grants, language persistence, maximize and restore, content security policy, network logs and shutdown. A separate renderer test supplies hostile reply text through two synthetic read responses in the test process. This exercises the packaged message renderer without contacting a model. The example pages, stress cases, error cards and sample approvals run in `test:desktop`, which also verifies that a deliberately injected sample import fails the production build.

### Original desktop verification record

These observations refer to the initial Windows sample build in #14. The bilingual checks above print fresh results on each run.

| Check | Observed on the Windows development machine |
| --- | --- |
| Content and transport | 37 page states and eight contextual notices rendered. Script, form and button markup remained literal in a message, file name, terminal and raw log. No injected controls or dialogs appeared. |
| Command scope | The main, splash, approval and tray windows rejected all 47 tested ungranted calls. Rust tests also check a window without a capability. |
| Network | 97 page requests and 167 WebView2 NetLog URL entries were local resources or IPC. WebView2 logged a UDP connect to `[2603:1020:201:10::10f]:443` with no socket bytes sent. No external page request was observed. This used browser instrumentation, without a system-wide packet capture. |
| Startup | Normal playback, click, Space, disabled animation, reduced motion and a simulated media error all reached the main window. Disabling script execution in an isolated launch still showed the window in 7.46 s. A second launch focused the same window. |
| Layout | Maximized the packaged window to 2560×1392 logical pixels on a 150% display and checked 24 main-window states per theme. Restored, moved and resized it to 1024×680. The same 24 states rendered with offline emulation. Also checked four pages at an emulated 100% WebView2 scale. |
| Approval and tray | Opening search and pressing Escape preserved the request. Ctrl+Enter in the separate approval updated the main window. Close hid the window. A simulated native tray event opened the panel inside the work area and reopened monitoring. |
| Shutdown | Tray quit returned code zero. No WebView2 process remained for the test profile. |

### Original timing measurements

The measurements below are from the initial sample build. The release check reports launch time. The Edge example suite reports the page and scroll measurements. Compare first and repeat passes separately. Record overruns, including intermittent ones. Rendering speed depends on hardware and load.

| Scenario | Target | Observed |
| --- | ---: | ---: |
| Launch to home controls and fonts ready, including test attachment | 1,500 ms | 1,282 ms |
| Hash change to a frame containing the destination content, 17 switches | 100 ms | 11.5–93.8 ms |
| 5,000-line diff, worst frame interval | 50 ms | 16.8 ms |
| 1,000-message conversation, worst frame interval | 50 ms | 16.8 ms |

Each scroll ran 161 steps through the last row with no recorded long tasks. First visits to deferred pages originally took 313–342 ms. Including the local page modules with the main view removed that delay.

Still outstanding are the first maintainer review, physical mixed-DPI and taskbar interaction, system snap and drag gestures, a physical IME candidate selection, dedicated screen reader testing and installation on a clean machine.
