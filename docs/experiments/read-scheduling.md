# Scheduling independent text reads

**Decision for [#527](https://github.com/mxsm/iEvolve/issues/527)**. Use a rolling limit of four for consecutive, repeatable project text calls. One long read used to stall three free slots. In the mixed-duration sample, admitting the fifth call earlier shortened the whole batch. Uniform work showed little change. These are scheduler measurements, with no claim about model response time or end-to-end task success.

## What can overlap

The [kernel](../../crates/kernel/src/tools.rs) validates the entire batch before it starts. Only `read`, `read_range`, `search` and `search_scope` can opt in. They must declare only reads and be repeatable. The built-in reader excludes image approval. The journal wrapper preserves this distinction. Hook wrappers and unknown readers default to a barrier.

Writes, commands, user interaction, network calls and approval-sensitive reads separate groups. Consecutive read-only delegation operations keep their own fixed groups of at most four so a wait can still overlap cancellation. Delegates do not occupy rolling text slots.

Every free slot triggers another control and deadline check. A worker checks again before entering its tool. A requested pause supplies one ordered skipped result per pending action. Cancellation, timeout, a worker panic, an observed execution error or a failed event sink stops admission and drains started calls. A normal unsuccessful tool response is still a result the model can inspect. The scheduler never retries an effect.

The kernel measures each worker independently and delivers timing and completion events in call order after the group settles. There may be more start events than currently active workers. The model receives the original call IDs and ordered result bytes. No tool schema or recording changes.

## Reproduce

```sh
cargo test --locked -p ievolve-kernel
cargo test --locked -p ievolve-runtime --lib
cargo test --locked --release -p ievolve-kernel --lib tools::tests::rolling::measure_read_scheduling -- --ignored --nocapture --test-threads=1
```

The [fixture](../../crates/kernel/src/tools/tests/rolling.rs) feeds the same eight calls into the same executor as two four-call groups or one rolling group. It checks encoded output bytes, peak workers, count, completion order and shutdown. Tests use a paused Tokio clock for ordering, error, cancellation, pause and deadline checks. The wall-clock run uses a single-threaded executor and alternates arm order for five warm-up and 41 measured pairs per pattern.

Measure from dispatch to entry into the fifth tool and to delivery of all eight encoded results, including timing collection. The immediate case removes sleeps to estimate dispatch, accounting and encoding overhead. Uniform calls each sleep 10 ms. Mixed calls sleep 80, 10, 10, 10, 30, 10, 10 and 10 ms in model order. Timers can wake late. There is no model, filesystem work, journal I/O or command in the timing fixture. This isolates the admission policy. Absolute timings are observations, never test thresholds.

## Results

Intel Core i7-11700K and Rust 1.99.1. Each cell shows nearest-rank p50 / p95 in **microseconds** for the same host and build.

| Host | Pattern | Fifth, fixed | Fifth, rolling | Wall, fixed | Wall, rolling |
| --- | --- | ---: | ---: | ---: | ---: |
| Windows | immediate | 11 / 14 | 8 / 8 | 18 / 24 | 17 / 19 |
| Windows | uniform | 15,371 / 16,108 | 15,391 / 16,102 | 30,937 / 31,828 | 31,163 / 31,967 |
| Windows | mixed | 93,738 / 95,116 | 15,599 / 16,052 | 125,632 / 141,189 | 93,474 / 94,985 |
| Linux (WSL2) | immediate | 6 / 6 | 4 / 5 | 9 / 9 | 9 / 10 |
| Linux (WSL2) | uniform | 10,970 / 11,008 | 10,973 / 11,021 | 21,972 / 22,018 | 21,981 / 22,028 |
| Linux (WSL2) | mixed | 80,984 / 81,060 | 10,962 / 11,050 | 111,969 / 112,011 | 80,953 / 81,027 |
