/**
 * Run a suite in the built executable twice, the second launch finding what
 * the first kept: tests/storage.ts, or the one named (`atlas`). Linux: the app's folders are in a temporary
 * one, through XDG's variables. It opens a window.
 */
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { bytecode } from "./bytecode.mjs";
import { suite } from "./suite.mjs";

if (process.platform !== "linux") {
	console.error("only Linux lets a test move the app's folders");
	process.exit(1);
}
const name = process.argv[2] ?? "storage";
const root = join(import.meta.dirname, "..");
const dist = join(root, "tests", "dist");
mkdirSync(dist, { recursive: true });
const app = await bytecode({
	entryPoints: [join(root, "tests", `${name}.ts`)],
	outfile: join(dist, `${name}.js`),
});

const home = mkdtempSync(join(tmpdir(), "orbit-storage-"));
const env = {
	XDG_DATA_HOME: join(home, "data"),
	XDG_CACHE_HOME: join(home, "cache"),
};
const args = [app, "--id=com.c9up.orbit.test"];
const passed = (await suite(args, env)) && (await suite(args, env));
rmSync(home, { recursive: true });
process.exit(passed ? 0 : 1);
