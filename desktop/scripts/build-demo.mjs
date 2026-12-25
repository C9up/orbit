/**
 * Build the demo into one executable: its Tailwind classes into a style table
 * (`ream css:compile`), its JS into Hermes bytecode, both as `ream android:*`
 * does, then the Rust host around them. The form and the notes are other
 * apps, which the same executable runs from their files. `REAM` names the CLI when it is not
 * on the PATH.
 */
import { execFileSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { bytecode } from "./bytecode.mjs";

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

for (const app of ["app", "form", "notes", "gallery", "keys", "windows"]) {
	await bytecode({
		entryPoints: [join(root, "demo", `${app}.ts`)],
		outfile: file(`${app}.js`),
		alias: { "@c9up/orbit-styles": file("styles.json") },
	});
}
run("cargo", ["build", "--release"], {
	ORBIT_APP: file("app.hbc"),
	ORBIT_ASSETS: join(root, "demo", "assets"),
	ORBIT_APP_ID: "com.c9up.orbit.demo",
});
