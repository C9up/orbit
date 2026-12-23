/** Build the webview the benchmark compares orbit with. */
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import { build } from "esbuild";

const root = join(import.meta.dirname, "..");
const page = join(root, "webview", "page");
const dist = join(page, "dist");
mkdirSync(dist, { recursive: true });
execFileSync(
	process.execPath,
	[
		...[join(root, "..", "node_modules", "@tailwindcss", "cli", "dist", "index.mjs")],
		...["-i", join(root, "demo", "app.css"), "-o", join(dist, "app.css")],
	],
	{ cwd: root, stdio: "inherit" },
);
copyFileSync(join(page, "index.html"), join(dist, "index.html"));
await build({
	entryPoints: [join(page, "main.ts")],
	outfile: join(dist, "main.js"),
	bundle: true,
	format: "esm",
	target: "es2022",
	external: ["node:*"],
});
execFileSync("cargo", ["build", "--release"], {
	cwd: join(root, "webview"),
	stdio: "inherit",
});
