import { readdirSync, readFileSync } from "node:fs";
import { parseArgs } from "node:util";

const forms = new URL("../../../../.github/ISSUE_TEMPLATE/", import.meta.url);

// Read the repository's single-line form metadata and input/textarea fields.
function selectForm(title) {
  for (const file of readdirSync(forms).filter(name => name.endsWith(".yml"))) {
    const yaml = readFileSync(new URL(file, forms), "utf8");
    const prefix = /^title: "(.+)"$/m.exec(yaml)?.[1];
    if (!prefix || !title.startsWith(prefix)) continue;
    if (!title.slice(prefix.length).trim() || /[\r\n]/.test(title)) {
      throw new Error("Supply a one-line summary after the form prefix.");
    }
    const labels = JSON.parse(/^labels: (.+)$/m.exec(yaml)?.[1] ?? "[]");
    const fields = [];
    for (const block of yaml.split(/^  - type: /m).slice(1)) {
      if (block.startsWith("markdown")) continue;
      const name = /^      label: (.+)$/m.exec(block)?.[1];
      if (!name) throw new Error("Unrecognized field in " + file);
      fields.push({ name, required: /^      required: true$/m.test(block) });
    }
    if (!labels.length || !fields.length) throw new Error("Incomplete form in " + file);
    return { file, labels, fields };
  }
  throw new Error("Use the exact title prefix from .github/ISSUE_TEMPLATE/.");
}

function checkBody(body, fields) {
  let fence;
  let current;
  let last = -1;
  const filled = new Set();
  for (const line of body.split(/\r?\n/)) {
    if (fence) {
      if (fence.test(line)) fence = undefined;
      else if (line.trim()) filled.add(current);
      continue;
    }
    if (!line.trim()) continue;
    if (line.includes("<!--")) throw new Error("Remove hidden comments from the draft.");
    const heading = /^ {0,3}###\s+(.+)$/.exec(line)?.[1].trim();
    if (heading) {
      const index = fields.findIndex(field => field.name === heading);
      if (index < 0) throw new Error("Unknown form field: " + heading);
      if (index <= last) throw new Error("Repeated or out-of-order field: " + heading);
      last = index;
      current = heading;
      continue;
    }
    if (!current) throw new Error("Start the body with a ### form heading.");
    const marker = /^ {0,3}(`{3,}|~{3,})/.exec(line)?.[1];
    if (marker) fence = new RegExp("^ {0,3}" + marker[0] + "{" + marker.length + ",}\\s*$");
    else if (line.trim() !== "_No response_") filled.add(current);
  }
  if (fence) throw new Error("Close the code fence.");
  for (const field of fields) {
    if (field.required && !filled.has(field.name)) throw new Error("Fill in " + field.name);
  }
}

try {
  const { values: { title, body } } = parseArgs({
    options: { title: { type: "string" }, body: { type: "string" } },
  });
  if (!title || !body) throw new Error("Provide --title and --body <file> (or - for stdin).");
  const { file, labels, fields } = selectForm(title);
  const content = readFileSync(body === "-" ? 0 : body, "utf8");
  const localPath = /(?:^|[\s(`"'<=>\[])(?:[a-z]:[\\/]|\\\\|file:\/+|~[\\/]|\/(?:Users|home|root|tmp|mnt|private|var\/folders)\/)/im;
  const home = /(?:\$HOME|\$\{HOME\}|%USERPROFILE%|\$env:USERPROFILE)[\\/]/i;
  const draft = title + "\n" + content;
  if (localPath.test(draft) || home.test(draft)) throw new Error("Remove local paths from the draft.");
  checkBody(content, fields);
  console.log(JSON.stringify({ file, labels }));
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
