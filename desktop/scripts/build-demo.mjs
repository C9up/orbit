/**
 * Build the demo into one executable: its Tailwind classes into a style table
 * (`ream css:compile`), its JS into Hermes bytecode, both as `ream android:*`
 * does, then the Rust host around them. `REAM` names the CLI when it is not
 * on the PATH.
 */
import { execFileSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { build } from "esbuild";

const root = join(import.meta.dirname, "..");
const dist = join(root, "demo", "dist");
const file = (name) => join(dist, name);
mkdirSync(dist, { recursive: true });
const run = (command, args, env) =>
	execFileSync(command, args, {
		cwd: root,
		stdio: "inherit",
		env: { ...process.env, ...env },
	});

run(process.execPath, [
	join(root, "..", "node_modules", "@tailwindcss", "cli", "dist", "index.mjs"),
	...["-i", join(root, "demo", "app.css"), "-o", file("app.css")],
]);
run(process.env.REAM ?? "ream", [
	...["css:compile", file("app.css"), "-o", file("styles.json")],
]);

await build({
	entryPoints: [join(root, "demo", "app.ts")],
	outfile: file("app.js"),
	bundle: true,
	platform: "browser",
	format: "iife",
	target: "es2020",
	// As ream's bundler: Hermes gets some async functions wrong.
	supported: {
		"async-await": false,
		"async-generator": false,
		"for-await": false,
	},
	define: { "process.env.NODE_ENV": '"production"' },
	alias: { "@c9up/orbit-styles": file("styles.json") },
});
const compiler = dirname(
	createRequire(import.meta.url).resolve("hermes-compiler/package.json"),
);
const hermesc = {
	darwin: "osx-bin/hermesc",
	win32: "win64-bin/hermesc.exe",
}[process.platform];
run(join(compiler, "hermesc", hermesc ?? "linux64-bin/hermesc"), [
	...["-O", "-Xes6-block-scoping", "-Wno-undefined-variable"],
	...["-emit-binary", "-out", file("app.hbc"), file("app.js")],
]);

run("cargo", ["build", "--release"], { ORBIT_APP: file("app.hbc") });
