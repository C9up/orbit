/**
 * Runs a bundled app in a window:
 * `node js/launch.mjs app.mjs [--title T] [--width W] [--height H] [--bench=600] [--uncapped]`.
 *
 * The window takes the main thread, as macOS requires, and the app a worker.
 */
import { existsSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { Worker } from "node:worker_threads";

const { values, positionals } = parseArgs({
	allowPositionals: true,
	options: {
		title: { type: "string", default: "orbit" },
		width: { type: "string", default: "420" },
		height: { type: "string", default: "760" },
		bench: { type: "string" },
		uncapped: { type: "boolean", default: false },
	},
});
const app = positionals[0];
const addon = fileURLToPath(new URL("../orbit-desktop.node", import.meta.url));
if (!app || !existsSync(app)) {
	console.error(
		"usage: node js/launch.mjs <bundled app> [--bench=600] [--uncapped]",
	);
	process.exit(2);
}
if (!existsSync(addon)) {
	console.error("the native host is not built: run `pnpm build:native`");
	process.exit(2);
}

const size = { width: Number(values.width), height: Number(values.height) };
const native = createRequire(import.meta.url)(addon);
new Worker(resolve(app), { workerData: { addon, ...size } });

// `performance.now()` counts from the start of the Node process.
const opened = performance.now();
let report;
try {
	report = native.runWindow({
		title: values.title,
		...size,
		benchFrames: values.bench ? Number(values.bench) : 0,
		uncapped: values.uncapped,
	});
} catch (error) {
	console.error(`the window failed: ${error.message}`);
	process.exit(1);
}

function spread(samples) {
	const sorted = [...samples].sort((a, b) => a - b);
	const at = (q) =>
		Number((sorted[Math.floor(q * (sorted.length - 1))] ?? 0).toFixed(2));
	return { p50: at(0.5), p95: at(0.95), p99: at(0.99), max: at(1) };
}

/** Linux: resident memory with shared pages divided among those sharing them. */
function pssMb() {
	if (process.platform !== "linux") return undefined;
	const rollup = readFileSync("/proc/self/smaps_rollup", "utf8");
	return Math.round((Number(/^Pss:\s+(\d+)/m.exec(rollup)?.[1]) * 1024) / 1e6);
}

if (values.bench && report.code === 0) {
	const result = {
		adapter: report.adapter,
		frames: report.intervals.length,
		// From the start of Node to the app's first views on screen.
		launchToFirstFrameMs: Math.round(opened + (report.firstFrameMs ?? 0)),
		frameMs: spread(report.intervals),
		windowThreadMs: spread(report.busy),
		processes: 1,
		rssMb: Math.round(process.memoryUsage.rss() / 1e6),
		pssMb: pssMb(),
	};
	console.log(JSON.stringify(result, null, 2));
}
process.exit(report.code);
