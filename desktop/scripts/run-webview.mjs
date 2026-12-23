/** Run the webview: `node scripts/run-webview.mjs [--bench=600]`. */
import { spawnSync } from "node:child_process";
import { join } from "node:path";

const name =
	process.platform === "win32" ? "orbit-webview-bench.exe" : "orbit-webview-bench";
const path = join(import.meta.dirname, "..", "webview", "target", "release", name);
const { status, error } = spawnSync(path, process.argv.slice(2), {
	stdio: "inherit",
});
if (error) console.error("the webview is not built: run `pnpm build:webview`");
process.exit(status ?? 1);
