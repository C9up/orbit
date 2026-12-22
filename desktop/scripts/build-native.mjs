/** Build the addon and put it where `js/launch.mjs` loads it. */
import { execFileSync } from "node:child_process";
import { copyFileSync } from "node:fs";
import { join } from "node:path";

const root = join(import.meta.dirname, "..");
execFileSync("cargo", ["build", "--release"], { cwd: root, stdio: "inherit" });
const library =
	{ win32: "orbit_desktop.dll", darwin: "liborbit_desktop.dylib" }[
		process.platform
	] ?? "liborbit_desktop.so";
copyFileSync(
	join(root, "target", "release", library),
	join(root, "orbit-desktop.node"),
);
