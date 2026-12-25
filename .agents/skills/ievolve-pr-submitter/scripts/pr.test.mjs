import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";

const script = join(import.meta.dirname, "pr.mjs");
const title = "[ISSUE #6] (feat) Set up the desktop app shell on Tauri 2";
const template = new URL("../../../../.github/pull_request_template.md", import.meta.url);
const draft = readFileSync(template, "utf8")
  .replace(/<!--[\s\S]*?-->/g, "")
  .replace("## Summary", "## Summary\n\nGive the desktop app a main window.")
  .replace("## Related issues", "## Related issues\n\n- Closes #6\n- Related to #5")
  .replace("## Verification", "## Verification\n\nRan cargo test --workspace successfully.")
  .split("## Risks and compatibility")[0];
const body = draft.replace("[ ] Feature", "[x] Feature");

function run(subject, args = [], input) {
  return spawnSync(process.execPath, [script, "--title", subject, ...args], { encoding: "utf8", input });
}

function accepts(result, expected) {
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout.trimEnd(), expected);
}

function rejects(result) {
  assert.ok(result.status > 0, result.stdout);
  assert.ok(result.stderr.trim());
}

test("append the PR number exactly once and only for the squash subject", () => {
  accepts(run(title), title);
  accepts(run(title, ["--pr", "16"]), `${title} (#16)`);
  rejects(run(`${title} (#16)`, ["--pr", "16"]));
  rejects(run(title, ["--pr", "0"]));
});

test("reject invalid issue numbers, types and nested prefixes", () => {
  rejects(run(title.replace("#6", "#0")));
  rejects(run(title.replace("feat", "Feat")));
  rejects(run(title.replace("feat", "unknown")));
  rejects(run(title.replace("Set up", "feat: Set up")));
});

test("allow a closing or contextual issue reference and optional risks", () => {
  accepts(run(title, ["--body", "-"], body), title);
  const partial = body.replace("Closes", "Related to") + "\n\n## Risks and compatibility\n\nNo migration needed.";
  accepts(run(title, ["--body", "-"], partial), title);
});

test("match the primary type to a checked box in the project template", () => {
  for (const [type, label] of Object.entries({
    feat: "Enhancement", fix: "Bug fix", perf: "Enhancement",
    docs: "Documentation", test: "Tests", refactor: "Refactoring",
    build: "Build", ci: "Build", chore: "Build",
  })) {
    const subject = title.replace("(feat)", "(" + type + ")");
    const checked = draft.replace("[ ] " + label, "[x] " + label);
    accepts(run(subject, ["--body", "-"], checked), subject);
  }
  rejects(run(title.replace("feat", "fix"), ["--body", "-"], body));
});

test("reject mismatched issues, incomplete verification, unchecked types and local paths", () => {
  const mismatch = body.replace("Closes #6", "Closes #60");
  for (const invalid of [
    mismatch + "\n- Closes #6",
    mismatch.replace("Closes #60", "Closes #60\n\n~~~\n- Closes #6\n~~~"),
    mismatch.replace("Closes #60", "<!-- Closes #6 -->"),
    body.split("## Verification")[0],
    draft,
    body + "\nSee C:\\Users\\dev\\build.log",
  ]) {
    rejects(run(title, ["--body", "-"], invalid));
  }
});
