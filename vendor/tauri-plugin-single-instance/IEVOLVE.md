# Temporary patch for Tauri single-instance 2.5.5

This directory contains the normalized manifest, source, tests, README and
license files from [the crates.io release](https://crates.io/crates/tauri-plugin-single-instance/2.5.5).
The archive SHA-256 is `726b6da0dd5bd1344f84f4108a622c07d01923baacb5c803a605189672c5352f`.
See the [corresponding upstream source](https://github.com/tauri-apps/plugins-workspace/tree/128190689dbe59b59d344e01bf07b00862aa3791/plugins/single-instance).

iEvolve modified three files for [RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724.html).

- `Cargo.toml` requires zbus 6.9 on Linux.
- `src/platform_impl/linux.rs` uses the asynchronous connection API with
  `block_on` at the synchronous plugin boundary. It checks the bus address,
  name and object path before trying to acquire the name.
- `tests/dbus_errors.rs` uses the same connection API for its test primary.

Remove the patch and workspace exclusion when a compatible Tauri 2 plugin
release supports the fixed zbus dependency. Follow
[upstream issue 3716](https://github.com/tauri-apps/plugins-workspace/issues/3716)
and check the resolved dependency graph with `cargo deny check`.
