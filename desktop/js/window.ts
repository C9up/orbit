/**
 * The app's other windows, on the native module OrbitWindows (src/windows.rs):
 *
 *     const settings = openWindow(() => html`${Settings({})}`, {
 *       title: "Settings", width: 480, height: 360,
 *     });
 *     settings.close();
 *
 * All windows run in the same JS: they share the app's signals. `sm:`, `vw`
 * and `windowSize()` are of the window they are in, an `overlay()` opens in the
 * one the user is in, and an `id` is one among all of them. Closing the app's
 * own window, the first, ends the app, unless it has an icon by the clock
 * (tray.ts).
 */
import { signal } from "@c9up/aurora/core";
import type { TemplateResult } from "@c9up/aurora/renderer";
import { afterCommit } from "../../src/commit.js";
import { E_ORBIT_NOT_MOUNTED } from "../../src/errors.js";
import { nativeModule } from "../../src/modules.js";
import { pageOpener } from "../../src/page.js";
import { report } from "../../src/report.js";

export interface WindowOptions {
	title?: string;
	/** In dp; 420 × 420 when left out. */
	width?: number;
	height?: number;
	/** The size the user cannot take it under, in dp: any when left out. */
	minWidth?: number;
	minHeight?: number;
	/** Whether the user can change its size: true when left out. */
	resizable?: boolean;
	/**
	 * The system's title bar and borders: true when left out. Without them, the
	 * app draws its own: an element with `data-window-drag` moves the window,
	 * maximizes it when clicked twice. Its edges resize it still.
	 */
	frame?: boolean;
	/** Above the windows of every app. */
	alwaysOnTop?: boolean;
	/**
	 * Open it where the user left the window of this name, in the size they
	 * gave it. The app's own always is.
	 */
	remember?: string;
	/** The user closes it. Return false to keep it open. */
	onClose?: () => unknown;
}

/** What the buttons of a title bar do. */
interface Controls {
	setFrame(on: boolean): void;
	setAlwaysOnTop(on: boolean): void;
	minimize(): void;
	/** Fill the screen, or give it back its size. */
	toggleMaximize(): void;
	/** Read in a template, it follows the window. */
	maximized(): boolean;
}

export interface AppWindow extends Controls {
	/** Close it, without asking `onClose`. */
	close(): void;
	/** Bring it in front of the others, with the keyboard. */
	focus(): void;
	setTitle(title: string): void;
	readonly closed: boolean;
}

interface NativeWindows {
	open(id: number, options: { [name: string]: unknown }): void;
	close(id: number): void;
	focus(id: number): void;
	title(id: number, title: string): void;
	least(id: number, options: { [name: string]: unknown }): void;
	do(id: number, deed: string, on?: boolean): void;
}

const native = () => nativeModule<NativeWindows>("OrbitWindows");

interface Open {
	close(): void;
	asked(): void;
}

let last = 0;
let listening = false;
const windows = new Map<number, Open>();

function listen(): void {
	if (listening) return;
	listening = true;
	native().addListener("close", (id) => windows.get(Number(id))?.asked());
	native().addListener("maximized", (payload) => {
		const told: { id: number; on: boolean } = Object(payload);
		filled.get(told.id)?.(told.on);
	});
	native().addListener("failed", (payload) => {
		const failed: { id: number; message: string } = Object(payload);
		report(new Error(`the window could not open: ${failed.message}`));
		windows.get(failed.id)?.close();
	});
}

/** Whether each window is maximized, once asked. */
const filled = new Map<number, ReturnType<typeof signal<boolean>>>();

function controls(id: number, there: () => boolean): Controls {
	const act = (deed: string, on?: boolean) => {
		if (there()) native().do(id, deed, on);
	};
	return {
		setFrame: (on) => act("frame", on),
		setAlwaysOnTop: (on) => act("onTop", on),
		minimize: () => act("minimize"),
		toggleMaximize: () => act("maximize"),
		maximized: () => {
			let is = filled.get(id);
			if (!is) {
				listen();
				is = signal(false);
				filled.set(id, is);
				act("tell");
			}
			return is();
		},
	};
}

/** Show `content`, given the window, in it until it is closed. */
export function openWindow(
	content: (window: AppWindow) => TemplateResult,
	options: WindowOptions = {},
): AppWindow {
	const { title = "", minWidth = 0, minHeight = 0, resizable = true } = options;
	const { frame = true, alwaysOnTop = false, remember = "" } = options;
	const width = Math.max(options.width ?? 420, minWidth);
	const height = Math.max(options.height ?? 420, minHeight);
	const open = pageOpener();
	if (!open) throw new E_ORBIT_NOT_MOUNTED();
	listen();
	last += 1;
	const id = last;
	let page: ReturnType<typeof open> | undefined;
	const close = () => {
		if (!windows.delete(id)) return;
		filled.delete(id);
		page?.close();
		native().close(id);
	};
	windows.set(id, {
		close,
		asked: () => {
			if (options.onClose?.() !== false) close();
		},
	});
	let shownTitle = title;
	const window: AppWindow = {
		...controls(id, () => windows.has(id)),
		close,
		focus: () => {
			if (windows.has(id)) native().focus(id);
		},
		setTitle: (next) => {
			shownTitle = next;
			if (windows.has(id)) native().title(id, next);
		},
		get closed() {
			return !windows.has(id);
		},
	};
	page = open(id, () => content(window), { width, height });
	// With its content there: it never shows empty.
	afterCommit(() => {
		if (windows.has(id))
			native().open(id, {
				title: shownTitle,
				width,
				height,
				minWidth,
				minHeight,
				resizable,
				frame,
				alwaysOnTop,
				remember,
			});
	});
	return window;
}

/** The app's own window. */
export const mainWindow = {
	...controls(0, () => true),
	/** Bring it to the front; open it again if it was closed. */
	focus: (): void => native().focus(0),
	/** As when the user closes it. */
	close: (): void => native().close(0),
	setTitle: (title: string): void => native().title(0, title),
	/** The size the user cannot take it under, in dp. */
	setMinSize: (minWidth: number, minHeight: number): void =>
		native().least(0, { minWidth, minHeight }),
};
