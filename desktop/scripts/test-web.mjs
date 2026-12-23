/**
 * Run orbit's web API conformance suite (tests/web/conformance.ts) in the
 * built executable, against the suite's own server. It opens a window.
 */
import { spawn } from "node:child_process";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { startServer } from "../../tests/web/server.mjs";
import { bytecode } from "./bytecode.mjs";

const root = join(import.meta.dirname, "..");
const dist = join(root, "tests", "dist");
mkdirSync(dist, { recursive: true });
const server = await startServer(0);
const app = await bytecode({
	entryPoints: [join(root, "tests", "web.ts")],
	outfile: join(dist, "web.js"),
	define: { BASE: JSON.stringify(`http://127.0.0.1:${server.port}`) },
});

const child = spawn(join(root, "target", "release", "orbit-desktop"), [app], {
	stdio: ["ignore", "pipe", "inherit"],
	timeout: 60_000,
});
let failed = -1;
for await (const line of createInterface({ input: child.stdout })) {
	if (!line.startsWith("RESULTS ")) {
		console.log(line);
		continue;
	}
	const results = JSON.parse(line.slice("RESULTS ".length));
	for (const { name, ok, skipped, error } of results) {
		const mark = ok ? (skipped ? "skip" : "ok  ") : "FAIL";
		console.log(`${mark} ${name}${error ? `\n     ${error}` : ""}`);
	}
	failed = results.filter((result) => !result.ok).length;
	child.kill();
}
if (failed < 0) console.error("the suite did not finish");
await server.close();
process.exit(failed === 0 ? 0 : 1);
