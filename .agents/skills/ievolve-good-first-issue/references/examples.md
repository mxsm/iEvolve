# Example draft

Check the current tests before using this example. The task assumes the
keyboard test covers Enter and leaves Space untested.

**Title** `[Enhancement] Test the title bar controls with the Space key`

**Form** `02-enhancement.yml`

**Proposed labels** `enhancement`, `good first issue`, `help wanted`

### Current behavior

The keyboard test in `ievolve-app/ui/src/app/TitleBar.test.tsx` tabs through
Minimize, Maximize and Close and presses Enter on each. It does not check
that Space activates the same buttons.

### Proposed improvement

Extend `works with only a keyboard` to exercise Enter and Space in separate
cases. Keep the existing shell mocks. No changes to `TitleBar.tsx` or native
window permissions are needed.

### How to verify the improvement

- [ ] For each key, tab through the controls and check that each corresponding
  shell action runs once.
- [ ] Both cases pass from the repository root after installing UI dependencies
  with `npm ci --prefix ievolve-app/ui`.

```sh
npm --prefix ievolve-app/ui test -- src/app/TitleBar.test.tsx -t "keyboard"
```

## Other scope decisions

- **Rust** — Read the owning `Cargo.toml` for the package name. For a skill
  header parsing case, start at `Header::parse` in `crates/skills/src/lib.rs`
  and run `cargo test -p ievolve-skills`. Keep changes to command precedence
  or project access out of a parser test. Check platform prerequisites in
  [AGENTS.md](../../../../AGENTS.md) before suggesting live sandbox tests.
- **Desktop text** — Trace the translation key from its component to
  `ievolve-app/ui/src/i18n/locales/{en,zh-CN}/`. Check both languages and
  preserve interpolation variables, user text and raw output.
- **Docs** — Pair matching sections of `README.md` and `README.zh-CN.md`.
  Verify CLI behavior against the implementation and update `docs/cli.md`
  for behavior changes. Give a concrete comparison for a wording fix.
