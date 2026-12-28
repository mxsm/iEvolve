# Fixing a plural in Inflection from the desktop

The [97-second recording](../assets/inflection.mp4) follows a packaged Windows build from installation to delivery and then shows the terminal taking control of the same session. The native kernel changed one line in `inflection.py`. All **455 tests passed** on the delivered copy.

## Before starting

The [example](../../tests/fixtures/inflection) contains the unmodified module, test suite and MIT license from [Inflection at 2d2d379](https://github.com/jpvanhal/inflection/tree/2d2d37951f6c8871d27a1c74a2c0c1fe6a9354fb), the parent of [the upstream fix](https://github.com/jpvanhal/inflection/commit/1969b3a06a9ff06d023863e388cf8af01978d297). The temporary project had no repository history or solution. No changes went upstream.

We set three requirements before opening the project.

1. Keep the 450 existing tests green and run the complete suite within 120 seconds.
2. Pass [five new tests](../../tests/fixtures/inflection/test_passersby.py) covering the plural, the initial capital, an existing plural, the reverse mapping and two neighboring words.
3. Change only `inflection.py`. Keep both test files, the license and the [sandbox check](../../tests/fixtures/inflection/ievolve-checks.json) byte-for-byte intact. The check verifies test digests and a source change, excludes external coding agents on the execution path and runs the regression suite with isolated Python. A separate comparison covers all files.

| Independent run | Passed | Failed | Seconds |
| --- | ---: | ---: | ---: |
| Original suite | 450 | 0 | 0.34 |
| Including the new criteria before the edit | 451 | 4 | 0.35 |
| Delivered project with both suites | 455 | 0 | 0.33 |

## Desktop session

The installer used a unique test identity and fresh application and browser data on an existing Windows system. A clean Windows 11 installation remains unverified. The first capture attempt looked for the browser endpoint in the wrong directory and exited before any task or approval. The recording uses the installer capture and the subsequent launch. It compresses waiting time, omits the system file picker and masks paths, settings and long approval fields. The automation used the visible controls, including the native folder picker and the approval cards. All task actions through delivery took place in the app.

| Video | What to look for |
| --- | --- |
| 00:00 | Installation, four startup probes and opening the example. Only OpenAI was authorized for the project. Learning stayed off. |
| 00:24 | The question asks for the cause and a plan. The generic consonant plus `y` rule produced `passerbies` on this revision. |
| 00:33 | The plan proposes one irregular registration. The first edit attempt failed. The model read the file again and proposed an append. |
| 00:45 | The reviewer checked the full replacement against the original and approved it. The separately approved sandbox check passed in 18.046 seconds including the wait for approval. |
| 00:56 | Sending `/undo 2` restored the original source digest and reset the counter to 0/1. |
| 01:02 | One follow-up requested the same edit. The reviewer approved the same replacement and check again. The second check passed in 17.156 seconds. |
| 01:20 | **Monitor → Delivery** showed 1/1, exit code zero, five tests, one added line and no unassigned changes. |
| 01:28 | Only after delivery, the installed CLI resumed the same session with `tui --session`. The desktop followed in read-only mode until the terminal exited. The input returned with the same session ID and result. |

The run used `gpt-6.1-terra` at medium reasoning effort. From sending the question to inspecting delivery took about 246 seconds including approvals. Twelve receipts recorded 65,012 input tokens (55,277 cached), 1,342 output tokens and an estimated USD 0.021641. The journal recorded two passing checks with a rewind between them. The handoff added no model call. The project grant was revoked and the test installation removed.

## Recheck the change offline

The delivered change appends exactly one line.

```python
_irregular('passerby', 'passersby')
```

Run [the replay](../../tests/inflection_replay.py) from the repository root. It expects four initial failures, checks the original and edited SHA-256 digests through undo and redo, and runs the tests again. It only writes to a temporary directory. It reproduces the file change and assertions without contacting a provider. The video covers the desktop interactions.

```sh
python -I -B tests/inflection_replay.py
```

For the complete suite, use a Python environment with pytest installed and add `--full`. The recorded run used pytest 9.2.0.
