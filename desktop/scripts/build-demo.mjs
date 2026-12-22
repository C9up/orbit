/**
 * Build the demo: its Tailwind classes into a style table (`ream css:compile`,
 * as `ream android:*` does), then one bundle. `REAM` names the CLI when it is
 * not on the PATH.
 */
import { execFileSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { build } from "esbuild";

const root = join(import.meta.dirname, "..");
const dist = join(root, "demo", "dist");
const css = join(dist, "app.css");
mkdirSync(dist, { recursive: true });
const run = (command, args) =>
	execFileSync(command, args, { cwd: root, stdio: "inherit" });
run(join(root, "..", "node_modules", ".bin", "tailwindcss"), [
	"-i",
	join(root, "demo", "app.css"),
	"-o",
	css,
]);
run(process.env.REAM ?? "ream", [
	"css:compile",
	css,
	"-o",
	join(dist, "styles.json"),
]);
await build({
	entryPoints: [join(root, "demo", "app.ts")],
	outfile: join(dist, "app.mjs"),
	bundle: true,
	platform: "node",
	format: "esm",
	target: "node22",
	alias: { "@c9up/orbit-styles": join(dist, "styles.json") },
});
