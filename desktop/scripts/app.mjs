/** What builds an app: its style table, its bytecode, the executable. */
import { execFileSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { bytecode } from "./bytecode.mjs";

export const root = join(import.meta.dirname, "..");

const run = (command, args, env) =>
	execFileSync(command, args, {
		cwd: root,
		stdio: "inherit",
		env: { ...process.env, ...env },
	});

/** The Tailwind entry `css` as orbit's table, in `out`; returns its path. */
export function styles(css, out) {
	mkdirSync(out, { recursive: true });
	const [compiled, table] = [join(out, "app.css"), join(out, "styles.json")];
	run(process.execPath, [
		join(
			root,
			...["..", "node_modules", "@tailwindcss", "cli", "dist", "index.mjs"],
		),
		...["-i", css, "-o", compiled],
	]);
	run(process.env.REAM ?? "ream", ["css:compile", compiled, "-o", table]);
	return table;
}

/** The app starting at `entry`, compiled for Hermes; returns its path. */
export const app = (entry, outfile, table) =>
	bytecode({
		entryPoints: [entry],
		outfile,
		alias: { "@c9up/orbit-styles": table },
	});

/** The executable, `env` saying what is built into it (build.rs). */
export function executable(env) {
	run("cargo", ["build", "--release"], env);
	const name =
		process.platform === "win32" ? "orbit-desktop.exe" : "orbit-desktop";
	return join(root, "target", "release", name);
}
