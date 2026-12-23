/** Run the built executable: `node scripts/run.mjs [app.hbc] [--bench=600]`.
 * Windows' shell does not take `./target/release/…`. */
import { spawnSync } from "node:child_process";
import { join } from "node:path";

const root = join(import.meta.dirname, "..");
const name =
	process.platform === "win32" ? "orbit-desktop.exe" : "orbit-desktop";
const { status, error } = spawnSync(
	join(root, "target", "release", name),
	process.argv.slice(2),
	{ cwd: root, stdio: "inherit" },
);
if (error) console.error("orbit is not built: run `pnpm build:demo`");
process.exit(status ?? 1);
