/**
 * Run orbit's web API conformance suite (tests/web/conformance.ts) in the
 * built executable, against the suite's own server. It opens a window.
 */
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { startServer } from "../../tests/web/server.mjs";
import { bytecode } from "./bytecode.mjs";
import { suite } from "./suite.mjs";

const root = join(import.meta.dirname, "..");
const dist = join(root, "tests", "dist");
mkdirSync(dist, { recursive: true });
const server = await startServer(0);
const app = await bytecode({
	entryPoints: [join(root, "tests", "web.ts")],
	outfile: join(dist, "web.js"),
	define: { BASE: JSON.stringify(`http://127.0.0.1:${server.port}`) },
});

const passed = await suite([app]);
await server.close();
process.exit(passed ? 0 : 1);
