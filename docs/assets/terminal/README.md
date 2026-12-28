# Interactive terminal walkthrough

Run `ievolve --lang zh-CN --theme dark --permission-mode ask` in a project that has a configured model. Opening the command menu does not send a request. To explore it offline, type `/m`, move down to `/memory`, fill it with Tab and clear it with Esc. Use `--lang en` for English labels and `--theme mono` for terminals without color.

| State | What to inspect |
| --- | --- |
| [Commands](commands-96.png) | The 16×14 pixel mark, real model and mode, inline completion and filtered count |
| [File approval](approval-96.png) and [40-column review](approval-40.png), with the typed answer that later became a list | Numbered additions and removals, fixed decision, F2 full text and independent scrolling |
| [Final report](verified-96.png) and [40-column report](verified-40.png) | A failed attempt, one final check, its command, net line counts and the current undo target |
| [Task playback](task.gif) | Waiting, tools, streamed text, a pending write, a failed check, repair and verification |
| [Full motion](full.gif) and [motion off](off.gif) | Intro, the 150 ms delay, spinner, whole seconds and the transition to stopping |

The captures use actual Ratatui TestBackend cells and a synthetic clock, goal, model activity and session ID. The cart input comes from [the test fixture](../../../tests/fixtures/js-cart/cart.js). The standalone approval shows the corrected default. The task playback deliberately tries `null` first and then repairs it. It illustrates UI states and omits intermediate dialogs. A real check command may require a separate approval. The example checks a function signature and does not establish behavior for other inputs.

The render comparison used 96×24, 120×32, 80×24 and 40×12 terminals, with bilingual, monochrome and tiny-buffer tests. The image renderer uses 12×25 cells, Cascadia Mono, Noto Sans SC and Segoe UI Symbol. Terminal cell boundaries constrain the mark and line spacing. The host controls the cursor shape, font and glyph fallback. Session IDs, model providers and background jobs can take extra rows.

For keyboard acceptance, the Linux CLI ran in a pseudoterminal on WSL2. The first frame accepted input. The draft survived resizing and menu dismissal. Ten idle seconds produced zero bytes in both motion modes. Ctrl+C restored the cursor, terminal flags, normal screen and paste mode. Windows coverage uses the native Rust tests and TestBackend. No live model credentials are needed for the synthetic captures or sandbox replays.

See the [CLI guide](../../cli.md) for controller, observer, image, queue and permission behavior.
