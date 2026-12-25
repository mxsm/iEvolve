# iEvolve desktop app

A Tauri 2 shell in Rust (`src/`) with a React and TypeScript UI (`ui/`). It currently opens a window with its own title bar and a placeholder page. The pages come next and will use sample data first (#5).

Development is only tested on Windows 11.

## Set up

Install these first:

- [Rust](https://rustup.rs) 1.95 or later. CI uses 1.99.1.
- Visual Studio Build Tools with the "Desktop development with C++" workload.
- [Node.js](https://nodejs.org) 24.

Windows 11 already includes the WebView2 runtime.

Run every command in this guide from the repository root.

```sh
npm ci --prefix ievolve-app/ui
npm --prefix ievolve-app/ui exec -- tauri dev
```

The first start compiles all Rust dependencies and takes a few minutes. UI changes appear without a restart. Rust changes restart the app.

## Check your changes

CI runs the same checks on every pull request.

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
npm --prefix ievolve-app/ui run typecheck
npm --prefix ievolve-app/ui test
```

## Build the packaged app

```sh
npm --prefix ievolve-app/ui exec -- tauri build
```

The program is written to `target/release/ievolve-app.exe`, and an unsigned installer to `target/release/bundle/nsis/`.

Test anything related to security in the packaged app. `tauri dev` loads the pages from the Vite server, which does not apply the content security policy, and it leaves browser shortcuts such as F5 and F12 enabled.
