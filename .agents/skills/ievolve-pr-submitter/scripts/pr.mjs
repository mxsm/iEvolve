import { readFileSync } from "node:fs";
import { parseArgs } from "node:util";

const maintenance = ["Build, CI, or maintenance"];
const types = {
  feat: ["Feature (adds a new capability)", "Enhancement (improves an existing capability)"],
  fix: ["Bug fix"],
  perf: ["Enhancement (improves an existing capability)"],
  docs: ["Documentation"],
  test: ["Tests"],
  refactor: ["Refactoring"],
  build: maintenance,
  ci: maintenance,
  chore: maintenance,
};

function checkTitle(title) {
  const match = /^\[ISSUE #([1-9]\d*)\] \(([a-z]+)\) ([A-Z].*)$/.exec(title);
  if (!match || !Object.hasOwn(types, match[2])) {
    throw new Error("Use [ISSUE #<number>] (<type>) <Imperative summary> with a supported type.");
  }
  const [, issue, type, summary] = match;
  if (/\(#\d+\)|\t|[.!?\s]$/.test(summary) || /^[a-z]+(\([^)]+\))?!?: /i.test(summary)) {
    throw new Error("Remove the PR suffix, nested prefix or trailing punctuation from the title.");
  }
  return { issue, type };
}

// Only top-level prose can supply template headings, issue links and checkboxes.
function sections(body) {
  const result = new Map();
  let lines;
  let fence;
  for (const line of body.split(/\r?\n/)) {
    if (fence) {
      if (fence.test(line)) fence = undefined;
      continue;
    }
    const marker = /^ {0,3}(`{3,}|~{3,})/.exec(line)?.[1];
    if (marker) {
      fence = new RegExp("^ {0,3}" + marker[0] + "{" + marker.length + ",}\\s*$");
      continue;
    }
    if (/^(?: {4}|\t)/.test(line)) continue;
    const text = line.trim();
    if (text.startsWith("## ")) {
      const name = text.slice(3);
      if (result.has(name)) throw new Error("Duplicate PR section: " + name);
      lines = [];
      result.set(name, lines);
    } else if (text && lines) {
      lines.push(text);
    }
  }
  return result;
}

function checkBody(body, { issue, type }) {
  if (body.includes("<!--")) throw new Error("Remove template comments from the PR body.");
  const parts = sections(body);
  const expected = ["Summary", "Related issues", "Type of change", "Verification"];
  if (parts.has("Risks and compatibility")) expected.push("Risks and compatibility");
  const headings = [...parts.keys()];
  if (
    headings.length !== expected.length ||
    expected.some((name, i) => headings[i] !== name || !parts.get(name).length)
  ) {
    throw new Error("Fill the PR template sections in order: " + expected.join(", "));
  }
  const links = parts.get("Related issues").map(line => line.replace(/^- /, ""));
  if (!links.includes("Closes #" + issue) && !links.includes("Related to #" + issue)) {
    throw new Error("Include Closes #" + issue + " or Related to #" + issue + " under Related issues.");
  }
  const checked = parts.get("Type of change").map(line => /^- \[[xX]\] (.+)$/.exec(line)?.[1]);
  if (!types[type].some(label => checked.includes(label))) {
    throw new Error("Check the template box for " + types[type].join(" or ") + ".");
  }
}

try {
  const { values } = parseArgs({
    options: { title: { type: "string" }, body: { type: "string" }, pr: { type: "string" } },
  });
  const { title, body, pr } = values;
  const primary = checkTitle(title);
  if (pr !== undefined && !/^[1-9]\d*$/.test(pr)) throw new Error("Use a positive PR number.");
  const content = body === undefined ? "" : readFileSync(body === "-" ? 0 : body, "utf8");
  const localPath = /(?:^|[\s(`"'])(?:[a-z]:[\\/]|\\\\|file:\/\/|~[\\/]|\/(?:Users|home|tmp|mnt)\/)/im;
  if (localPath.test(title + "\n" + content)) {
    throw new Error("Replace local paths with repository-relative paths.");
  }
  if (body !== undefined) checkBody(content, primary);
  console.log(pr ? title + " (#" + pr + ")" : title);
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
