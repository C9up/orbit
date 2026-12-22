/**
 * An app's entry on a desktop, the counterpart of `@c9up/orbit/app`: it runs
 * in the worker `launch.mjs` starts, and mounts the root component in the
 * window the main thread runs.
 */
import { writeSync } from "node:fs";
import { createRequire } from "node:module";
import { workerData } from "node:worker_threads";
import type { TemplateResult } from "@c9up/aurora/renderer";
// The app's style table: the bundler resolves this name to it, as on Android.
import styles from "@c9up/orbit-styles";
import {
	colorScheme,
	mount,
	type OrbitHost,
	useHost,
	useStyles,
} from "../../src/index.js";

/** What the addon gives the worker: the host, short of images' bytes. */
interface Native extends Omit<OrbitHost, "imageBytes"> {
	quit(code: number): void;
}

interface Launched {
	addon: string;
	width: number;
	height: number;
}

const { addon, width, height }: Launched = workerData;
const native: Native = createRequire(import.meta.url)(addon);

/**
 * The main thread runs the window and never returns to its event loop, which
 * a worker's `console` goes through: written straight to the terminal instead.
 */
function direct(fd: number) {
	return (...parts: unknown[]) => {
		const text = parts.map((part) =>
			part instanceof Error ? (part.stack ?? part.message) : String(part),
		);
		writeSync(fd, `${text.join(" ")}\n`);
	};
}
console.log = direct(1);
console.info = direct(1);
console.warn = direct(2);
console.error = direct(2);

process.on("uncaughtException", (error) => {
	console.error(error);
	native.quit(1);
});

const host: OrbitHost = {
	setViewport: native.setViewport,
	commit: native.commit,
	// Images are not drawn by the prototype.
	imageBytes: () => {},
	layout: native.layout,
	scroll: native.scroll,
	setEventHandler: native.setEventHandler,
	motionValue: native.motionValue,
	motionInterpolate: (tag, input, from, to) =>
		native.motionInterpolate(tag, input, [...from], [...to]),
	motionSet: native.motionSet,
	motionStop: native.motionStop,
	motionFrames: (tag, frames, to, loop) =>
		native.motionFrames(tag, [...frames], to, loop),
	motionSpring: native.motionSpring,
	motionDispose: native.motionDispose,
	motionBind: native.motionBind,
	motionBindScroll: native.motionBindScroll,
};

export interface RunOptions {
	colorScheme?: "light" | "dark";
}

/** Mount `root` as the app, once. */
export function run(
	root: () => TemplateResult,
	options: RunOptions = {},
): void {
	useHost(host);
	useStyles(styles);
	colorScheme(options.colorScheme ?? "light");
	mount(root(), {
		viewport: { width, height },
		onError: (error) => console.warn(error),
	});
}
