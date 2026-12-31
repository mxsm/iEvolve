# Desktop verification

The sample build runs on Windows with WebView2. Run the commands in [the setup guide](README.md) from the repository root. Keep the packaged checks separate from the Vite tests, since the development server has no packaged content security policy.

## First screenshot review

- [ ] A maintainer has reviewed the first 88 screenshots and confirmed the intentional differences. This remains open in #14.

Run `npm --prefix ievolve-app/ui run test:desktop` and open `ui/test-results/screens/index.html` in the app directory. Use the filters to compare one screen across languages, themes or sizes. Click a candidate to view its full PNG.

The installed Microsoft Edge captures 30 screens in Simplified Chinese and English, each in dark and light themes at 1024×680, 1440×900 and 2560×1392. This produces 360 candidates, including the 88 original Chinese combinations. The test waits for the screen content, fonts and images. It checks the language, theme, dimensions, horizontal overflow and uncaught page errors. English views keep the native name 简体中文 and show source text, command output and logs verbatim.

Keep the candidates separate from reviewed images. The first set still needs maintainer review. Add a complete approved set to `ui/tests/reviewed/` only after review. If that directory exists, the test requires every candidate to match its corresponding PNG byte for byte. Use matching Edge, Windows fonts and display settings when investigating a difference. The test never overwrites the reviewed images.

### 4K display and interaction check

Run `npm --prefix ievolve-app/ui run test:4k` with Microsoft Edge installed. Open `ui/test-results/4k/index.html` to filter by page, language, theme and display scale. These files and any separately reviewed images under `ui/tests/reviewed-4k/` are independent of the ordinary desktop set.

| Display scale | CSS viewport | Device scale factor | PNG pixels |
| --- | --- | --- | --- |
| 100% | 3840×2160 | 1 | 3840×2160 |
| 200% | 1920×1080 | 2 | 3840×2160 |

For each scale, both languages and both themes run the 30 pictured screens and 11 extra checks. Each PNG must have the expected width and height. The 240 images include the auxiliary windows on a review canvas. Their accessibility scans use native logical panel sizes. Inspect `ui/test-results/4k/accessibility.json` for all 328 reports. The full keyboard walkthrough runs once per language at each scale. It also checks that opening motion preview with reduced motion and large text reveals the entire still illustration and keeps focus on the close control.

The sample build uses in-memory data. To check native startup, the composer with a selected file, the file-review consent dialog and appearance settings, set `IEVOLVE_TEST_UHD=1` before `test:packaged` or `test:installer`. The test driver applies each viewport to the main WebView2, checks logical dimensions, overflow and physical pixels, then clears the override. It captures the emulated surface directly to avoid applying the host display scale twice. Paths are masked. Only `IEVOLVE_TEST_NATIVE_SCREENSHOTS` enables writing these captures. This verifies rendering on one host. Moving windows between physical monitors and testing a clean installation on another machine remain manual checks.

### What to compare

| Screens | Expected behavior and intentional differences |
| --- | --- |
| Home, preflight | The title bar identifies sample data. The plus menu inserts a sample task. Search example paths with `@` or skills with `/`. The branch is fixed to main in the sample. Native projects display their own HEAD when available. The three animated rings pause on a still image with reduced motion. |
| Development, waiting for approval, preview | The left rail has a numeric waiting count. The transcript opens at the latest message and scrolls independently. Check counts follow the session. Esc on active work asks for confirmation. Cancelling preserves the queue and returns focus. A dedicated control can open approval in a separate window. The preview is a local table with selectable columns. |
| Interrupted execution, crash recovery | Each choice changes the in-memory example. The compact view may require scrolling up for earlier context. The action controls and the message composer remain available. |
| Session history | Search opens in a dialog, filters carry into the local history page and remain independent of sidebar visibility. |
| Overview, delivery, comparison | Counts and times follow the sample sessions. The section heading, links and local time share a named region. Disconnected and recovered work is separate from running work. Timeline points have keyboard focus and descriptions. Unrelated changes move below the evidence on compact layouts. |
| Memory, packs, executors | The memory header includes a project picker. Compact layouts stack proposals and label the selected point. Evaluations and executor trials use examples. |
| MCP services, skills, access | Commands, environment variable names, skill effects and connection counts come from the sample records. No environment values or real services are used. Long lists scroll inside the page. |
| Settings | All eight categories have individual screenshots. Exercise account edits, theme previews and keyboard remapping with conflict handling. Language, appearance and animation preferences persist. Model evaluations and system changes are simulated. |
| First run, project access | The language selector is available before choosing a mode. The sample lets you continue read-only or review local access. |
| Error cards | The development-only sheet collects all eight notices. At minimum width it becomes a scrollable two-column grid. The packaged checks visit each notice in context. |
| Approval, tray | The 640×620 and 400×620 panels are centered on each test canvas at their native logical sizes. The desktop positions the tray panel inside the monitor work area. |

Chinese text uses system fonts. Narrow layouts reduce margins and rail width. Wide layouts limit line lengths, center reading areas and allow charts and side panels to use the remaining space. Window controls and sample-state labels stay visible. The separate startup animation is tested at launch and is outside this 30-screen set.

## Keyboard and accessibility

The Edge run uses both languages. It uses Tab, arrows, shortcuts and text entry at 1024×680 to create a task, search sessions, approve or deny, comment on a diff, switch between output, source and verification, queue and stop, recover, inspect monitoring and delivery, choose a result, manage sample data, change settings and exercise first run. It also runs every error action and checks the standalone tray and approval entries. Closing search with Escape must leave a pending approval intact.

Axe runs its default rules without exclusions on 41 states per language, theme and size. These include the 30 pictured states, eight contextual error cards and three stress cases. The approval and tray panels also run at their native logical sizes. Serious or critical violations fail the run. Inspect `ui/test-results/accessibility.json` for results from all 492 scans, including lower-impact findings and incomplete checks requiring human judgment. Automated checks do not establish how a screen reader speaks the content.

## First switch to the order conversation

Run `npm --prefix ievolve-app/ui run test:session-switch` from the repository root with Edge installed. The check alternates Simplified Chinese and English for 20 rounds. Each visit opens a fresh browser context, waits for home controls and fonts, then runs the [desktop timer](ui/tests/performance.mjs). It changes the hash to `/session/order` and stops at the first animation frame where `.inspector-all` has a layout box.

The focused check prints every sample. It fails if either language's nearest-rank p95 reaches 100 ms. Immediately after timing, it checks the active link, formatted reply, plan, toolbar, file review panel, input and scroll position without retries. The full desktop suite still reports timings separately from functional checks.

### Why the first visit was slow

The [agent core check](../docs/experiments/agent-core.md#what-the-final-tree-reproduced) recorded 134.0 ms in Chinese and 38.4 ms on repeat. [Conversation](ui/src/pages/session/Conversation.tsx) reads `scrollHeight` to show the latest message. That read forces layout. The workspace overrode the app's locale fonts and used many similar sizes and weights. Edge mixed Segoe UI Variable Text and Noto Sans SC on the same lines and spent most of that layout time shaping text.

The workspace now inherits the app's fonts and shares text styles between the title, messages, steps and inspector. At 1280×720 the Chinese page introduced 5 new computed font size and weight pairs relative to home, down from 24. In five separate Edge traces per version, median layout time fell from 91.3 to 29.3 ms. Within layout, median text shaping time fell from 66.5 to 21.6 ms.

Attaching the session toolbar also rendered the sidebar again. Stable route and link props let React skip unchanged navigation. Status icons share their shapes and default numbers reuse a formatter per locale. The Markdown parser, pinning to the latest message and virtualization are unchanged.

### Results for #588

Windows and Edge 159.0.4402.78 ran the Vite sample with the same timer on both revisions. The control used the UI from [5adca96](https://github.com/mxsm/iEvolve/commit/5adca968d31b829e97e9f462a60023b8f6c42866) with the new test harness. Each side ran two batches of 20 fresh contexts per language. The table pools all 40 observations per row. All times are in milliseconds.

| Language | Version | First p50 | First p95 | Maximum | Under 100 ms |
| --- | --- | ---: | ---: | ---: | ---: |
| Chinese | Control | 148.9 | 182.9 | 198.0 | 0/40 |
| Chinese | Fixed | 74.6 | 90.1 | 101.6 | 39/40 |
| English | Control | 108.5 | 134.7 | 137.3 | 0/40 |
| English | Fixed | 63.4 | 85.6 | 120.5 | 38/40 |

The focused check failed on the control and passed in both batches after the fix. Individual visits can still exceed 100 ms. The full `test:desktop` run measured 89.9 ms on the first Chinese switch and 27.3 ms on repeat. English took 62.6 and 29.7 ms. Home and fonts were ready after 387.8 ms in Chinese and 373.5 ms in English. The worst frame interval was 16.9 ms for both the 5,000-line diff and the 1,000-message conversation, with no long tasks. A separate first switch to `/monitor` in Chinese took 100.9 ms.

### Results for #619

The sidebar, page titles, conversation steps and inspector share more font sizes and weights. Branch labels use the bundled monospace font. Unchanged icons can skip a React render. The timer, threshold, Markdown rendering and list virtualization are unchanged.

Two consecutive runs on Windows with Edge 159.0.4402.78 used 20 fresh contexts per language per run. All times are in milliseconds.

| Language | Run | First p50 | First p95 | Maximum | Under 100 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Chinese | 1 | 71.9 | 84.6 | 84.9 | 20/20 |
| Chinese | 2 | 70.5 | 86.6 | 116.5 | 19/20 |
| English | 1 | 62.3 | 66.1 | 235.9 | 19/20 |
| English | 2 | 62.5 | 67.8 | 72.4 | 20/20 |

Both runs passed. Across 40 samples per language the p95 was 84.9 ms in Chinese and 67.8 ms in English. Two visits took longer than 100 ms. In the separate desktop walkthrough the first and repeat switches took 74.5 and 31.6 ms in Chinese and 61.7 and 15.0 ms in English. The 5,000-line diff and 1,000-message chat had no long tasks. The longest frame interval was 16.9 ms.

The desktop walkthrough covered 39 page states and eight error cards in each language. The regular suite produced 360 images and 492 axe reports. The 4K suite produced 240 images and 328 reports. Neither suite reported violations. Axe left contrast checks incomplete in 36 regular and 28 UHD reports. We spot-checked chart labels, text over gradients and diff punctuation against their rendered backgrounds. A separate assertion checks the selected task count at every size. It measured 4.82:1 in the light theme and 5.54:1 in the dark theme. These are review candidates. No visual baseline was approved.

The unsigned x64 release and the separately identified installer passed the packaged walkthrough with disposable projects and profiles. Each produced 14 UHD captures. With debugging attached, the regular release showed the project screen and bundled fonts after 1,943 and 1,790 ms in its two launches. Page requests and NetLog URLs showed no external loads. WebView2 logged UDP connection attempts. This check did not capture packets, use paid models or exercise a signed update. Uninstalling the verification copy preserved the shared data and an unrelated file.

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
