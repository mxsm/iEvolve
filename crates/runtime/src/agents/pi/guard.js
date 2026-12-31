// Loaded explicitly by the isolated RPC worker. Only this extension implements tools.
import fs from "node:fs";
import { Type } from "typebox";

const limit = 1024 * 1024;
const path = Type.String({ description: "Project-relative path to an existing text file" });
const fields = { read: { path }, edit: { path, oldText: Type.String(), newText: Type.String() } };
const descriptions = {
    read: "Read one text file before editing it.",
    edit: "Replace one unique, exact oldText with newText in a file you just read.",
};

function requireAccess(ok) {
    if (!ok) throw new Error("Tool request rejected");
}

function validPath(name) {
    return !/[\\:\x00-\x1f]/.test(name) && name.split("/").every(
        part => part && !part.startsWith(".") && part.toLowerCase() !== "ievolve-checks.json"
    );
}

export default function guard(pi) {
    let ready;
    const reads = new Map();
    pi.on("session_start", (event, ctx) => {
        const tools = pi.getAllTools();
        requireAccess(event.reason === "startup" && ctx.mode === "rpc" && ctx.hasUI &&
            ctx.model?.provider === "ievolve" && ctx.model.id === "qwen3:1.7b" &&
            pi.getActiveTools().sort().join(",") === "edit,read" && tools.length === 2 &&
            tools.every(t => t.sourceInfo.path === process.env.PI_CODING_AGENT_DIR + "/guard.js"));
        // Pi attaches its RPC input reader after session_start returns.
        ready = ctx.ui.confirm("ievolve.ready", JSON.stringify({ version: 1, tools: ["read", "edit"] }));
    });
    for (const tool of ["read", "edit"]) {
        pi.registerTool({
            name: tool, label: tool, description: descriptions[tool],
            executionMode: "sequential",
            parameters: Type.Object(fields[tool], { additionalProperties: false }),
            async execute(id, args, signal, _update, ctx) {
                requireAccess(await ready === true && !signal?.aborted && validPath(args.path));
                const request = JSON.stringify({ id, tool, args });
                requireAccess(await ctx.ui.confirm("ievolve.tool", request, { signal }) === true &&
                    !signal?.aborted);
                const file = process.env.IEVOLVE_WORK + "/" + args.path;
                const stat = fs.lstatSync(file);
                requireAccess(stat.isFile() && stat.nlink === 1 && stat.size <= limit &&
                    fs.realpathSync(file) === file);
                const bytes = fs.readFileSync(file);
                const text = bytes.toString("utf8");
                requireAccess(!text.includes("\0") && Buffer.from(text).equals(bytes));
                if (tool === "read") {
                    reads.set(file, text);
                    return { content: [{ type: "text", text }], details: {} };
                }
                const { oldText, newText } = args;
                const at = text.indexOf(oldText);
                requireAccess(reads.get(file) === text && oldText.length > 0 && oldText !== newText &&
                    at >= 0 && text.lastIndexOf(oldText) === at);
                const next = text.slice(0, at) + newText + text.slice(at + oldText.length);
                requireAccess(!next.includes("\0") && Buffer.byteLength(next) <= limit &&
                    Buffer.from(next).toString("utf8") === next);
                reads.delete(file);
                fs.writeFileSync(file, next, { flag: fs.constants.O_WRONLY | fs.constants.O_NOFOLLOW |
                    fs.constants.O_TRUNC });
                return { content: [{ type: "text", text: "Edited " + args.path }], details: {} };
            },
        });
    }
}
