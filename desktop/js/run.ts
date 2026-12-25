/**
 * An app's entry on a desktop, the counterpart of `@c9up/orbit/app`: mounts
 * the root component in the window. The executable has installed orbit's
 * host when the bundle runs.
 */
import "./intl.js";
import "../../src/hermes.js";
import type { TemplateResult } from "@c9up/aurora/renderer";
// The app's style table: the bundler resolves this name to it, as on Android.
import styles from "@c9up/orbit-styles";
import { useDroppedFiles } from "../../src/commit.js";
import { isOrbitHost } from "../../src/host.js";
import { colorScheme, mount, useHost, useStyles } from "../../src/index.js";
import { setUsualLinkHandler } from "../../src/template.js";
import { installClipboard } from "./clipboard.js";
import { followLink } from "./links.js";
import { droppedFiles } from "./picker.js";

export interface RunOptions {
	colorScheme?: "light" | "dark";
}

/** Mount `root` as the app, once. */
export function run(
	root: () => TemplateResult,
	options: RunOptions = {},
): void {
	const host: unknown = Reflect.get(globalThis, "__orbitHost");
	if (!isOrbitHost(host)) throw new Error("orbit's host is not installed");
	useHost(host);
	useStyles(styles);
	installClipboard();
	useDroppedFiles(droppedFiles);
	setUsualLinkHandler(followLink);
	colorScheme(options.colorScheme ?? "light");
	const { width, height } = Reflect.get(globalThis, "__orbitViewport");
	mount(root(), {
		viewport: { width, height },
		onError: (error) => console.warn(error),
	});
}
