import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";

const script = join(import.meta.dirname, "issue.mjs");
const docs = "[Docs] Explain skill discovery";
const draft = "### Page or section\n`docs/cli.md`\n\n### What is unclear, incorrect, or missing?\nGive an example.";

function check(title, input) {
  return spawnSync(process.execPath, [script, "--title", title, "--body", "-"], {
    encoding: "utf8", input,
  });
}

function accepts(title, input, file, label) {
  const result = check(title, input);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(JSON.parse(result.stdout), { file, labels: [label] });
}

function rejects(title, input, reason) {
  const result = check(title, input);
  assert.equal(result.status, 1, result.stdout);
  assert.match(result.stderr, reason);
}

test("match all five forms and allow omitted optional fields", () => {
  accepts("[Bug] Window fails to close",
    "### What happened?\nIt stayed open.\n### Steps to reproduce\nClick Close.\n### What did you expect to happen?\nIt closes.",
    "01-bug-report.yml", "bug");
  accepts("[Enhancement] Improve help text",
    "### Current behavior\nNo example.\n### Proposed improvement\nInclude an example.",
    "02-enhancement.yml", "enhancement");
  accepts(docs, draft, "03-documentation.yml", "documentation");
  accepts("[Question] How are skills loaded?", "### What would you like to know?\nWhen is the body read?",
    "04-question.yml", "question");
  accepts("[Feature] Add a preview", "### Use case\nCheck a change.\n### Proposed feature\nShow the diff.",
    "05-feature.yml", "feature");
});

test("accept the documented keyboard example with CRLF and a shell block", () => {
  const example = readFileSync(new URL("../references/examples.md", import.meta.url), "utf8");
  const title = example.match(/\*\*Title\*\* `([^`]+)`/)[1];
  const body = example.slice(example.indexOf("### Current behavior"), example.indexOf("## Other scope"));
  accepts(title, body.replace(/\r?\n/g, "\r\n"), "02-enhancement.yml", "enhancement");
});

test("reject unknown prefixes, missing summaries and a mismatched form", () => {
  rejects("[Test] Cover an edge case", draft, /title prefix/);
  rejects("[Docs] ", draft, /summary/);
  rejects("[Question] Which page?", draft, /field/);
});

test("require actual answers in form order, ignoring headings in code samples", () => {
  const first = "### Page or section\nREADME.md";
  const second = "### What is unclear, incorrect, or missing?";
  rejects(docs, first, /Fill in/);
  rejects(docs, first + "\n" + second + "\n_No response_", /Fill in/);
  rejects(docs, first + "\n" + second + "\n<!-- Describe the gap -->", /comments/);
  rejects(docs, first + "\n~~~md\n" + second + "\nText\n~~~", /Fill in/);
  rejects(docs, second + "\nText\n" + first, /order/);
  rejects(docs, draft + "\n" + second, /Repeated/);
  rejects(docs, draft + "\n```sh\ncommand", /fence/);
});

test("catch local paths in titles, links and code while allowing hosted links", () => {
  rejects(docs + " in C:\\Users\\dev", draft, /local paths/);
  for (const leak of ["[log](file:///tmp/log)", "`/home/dev/work`", "$HOME/log", "~~~\n\\\\host\\share\n~~~"]) {
    rejects(docs, draft + "\n" + leak, /local paths/);
  }
  accepts(docs, draft + "\n[Guide](https://github.com/mxsm/iEvolve/blob/main/docs/cli.md)",
    "03-documentation.yml", "documentation");
});
