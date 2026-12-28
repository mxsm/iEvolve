# Conversation in the history of the terminal

This display became the default after the trial. On 2026-12-28, `--no-alt-screen` ran in three terminals on Windows 11 build 26300. A script typed the answers and changed the size of the window. It then compared the whole history of the terminal with the expected 2,000 numbered lines.

| Terminal | After each size change | Size changes during output | Transcript page and back | After Ctrl+C |
| --- | --- | --- | --- | --- |
| Windows Terminal | 5 changes from 520 to 1,300 pixels, 2 of them dragged in 20 steps. Every line once, one input area. | 3 drags within 2 seconds. Every line once. | Every line once, also after a drag on the page. | Every line, no input area |
| Legacy console (`conhost`) | 3 changes from 66 to 108 columns. Every line once, one input area. | 2 changes. Every line once. | Every line once. A size change on the page left one copy of the old input area. | Every line, no input area |
| tmux 3.7b in WSL2 | 9 changes from 48 to 110 columns. Every line once, one input area. | 6 changes within 1.2 seconds. The last 2 of 2,000 lines were lost. | Every remaining line once. | Every remaining line, no input area |

An earlier version lost rows in tmux on the second narrower size. tmux joins two rows if the first once continued on the second, and it forgets this only when the whole row is erased. The input area now erases each row before writing it. A unit test repeats this case.

tmux tells programs about a new size with a delay. Output that is drawn in between can land on the wrong row. The transcript page keeps every line.

After a panic, the legacy console and tmux showed every line and the message without the input area. The cursor was visible and the shell accepted input again.

## Approach

The interface prints finished rows and draws the input area below them. To redraw, it moves the cursor up by the known height of that area. It uses no scrolling regions and no absolute positions, because the legacy console reported a cursor position that did not match its drawing coordinates.

The inline viewport of `ratatui` 0.30.2 cannot change its height after it starts. The input area grows for menus and approvals, so this mode does not use it.

If a window becomes narrower, the terminal wraps the old input area again. The interface computes how many rows that takes. If the wrapped area no longer fits on the screen, the rows above the edge stay in the history.

## Repeat the trial

The test shows a scripted task in the terminal that runs it. It needs no model, key or project.

```sh
cargo test -p ievolve-tui --lib a_long_task -- --ignored --nocapture
```

1. Press `y` to allow the edit. The lines from 1 to 2000 follow, then a step that takes three seconds.
2. Change the size of the window during the output and afterwards. Open and close the transcript with F3.
3. Scroll back. Each number appears once, and only one input area is at the end.
4. Press Ctrl+C. The input area disappears and the lines stay. Set `IEVOLVE_TRIAL_PANIC=1` before the test to make it panic at this point.

**Pending verification.** Other Linux terminals, macOS terminals and SSH connections were not tried.
