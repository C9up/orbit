/**
 * The app's menu bar, on the native module OrbitWindows (src/menubar.rs): above
 * the app's own window on Linux and Windows, at the top of the screen on a Mac.
 *
 *     menuBar(() => [
 *       { label: "File", items: [
 *         { label: "Save", shortcut: "Mod+S", run: save, disabled: !dirty() },
 *         "separator",
 *         { role: "quit" },
 *       ] },
 *       { label: "Edit", items: [{ role: "copy" }, { role: "paste" }] },
 *     ]);
 *
 * Its shortcuts work in every window. The menus open while JS is busy; what
 * they run then waits for it.
 */
import { effect, untrack } from "@c9up/aurora/core";
import { colorScheme } from "../../src/index.js";
import { nativeModule } from "../../src/modules.js";

/** What the window does by itself, named in the user's language. */
export type MenuRole =
	| "undo"
	| "redo"
	| "cut"
	| "copy"
	| "paste"
	| "selectAll"
	/** Closes the window the user is in. */
	| "close"
	| "minimize"
	/** Brings the app's own window to the front, open or closed. */
	| "show"
	| "quit";

export interface MenuItem {
	/** Needed unless it has a `role`, which has one. */
	label?: string;
	role?: MenuRole;
	/** Written as for `shortcut()`: `Mod+Shift+S`. */
	shortcut?: string;
	run?: () => void;
	disabled?: boolean;
	/** With a check mark, or room for one. */
	checked?: boolean;
	/** A menu that opens beside it. */
	items?: ReadonlyArray<MenuItem | "separator">;
}

export interface Menu {
	label: string;
	items: ReadonlyArray<MenuItem | "separator">;
}

interface NativeMenuBar {
	menuBar(bar: { dark: boolean; menus: unknown[] }): void;
}

const native = () => nativeModule<NativeMenuBar>("OrbitWindows");

type Runs = Map<number, () => void>;

let last = 0;
/** What the items of each menu run: the bar's, the icon's by the clock. */
const written = new Set<{ runs: Runs; before: Runs }>();
let listening = false;
let stop: (() => void) | null = null;
let write: ReturnType<typeof menuWriter> | null = null;

/**
 * Describe a menu to the host: each time in place of the last one, whose items
 * still run, as one may just be chosen.
 */
export function menuWriter(): (items: Menu["items"][]) => unknown[][] {
	if (!listening) {
		listening = true;
		native().addListener("menu", (id) => {
			for (const { runs, before } of written) {
				const run = runs.get(Number(id)) ?? before.get(Number(id));
				if (run) return run();
			}
		});
	}
	const own: { runs: Runs; before: Runs } = {
		runs: new Map(),
		before: new Map(),
	};
	written.add(own);
	return (menus) => {
		const next: Runs = new Map();
		const all = menus.map((items) => described(items, next));
		own.before = own.runs;
		own.runs = next;
		return all;
	};
}

function described(items: Menu["items"], into: Runs): unknown[] {
	return items.map((item) => {
		if (item === "separator") return item;
		const { run, items: inner, ...said } = item;
		last += 1;
		if (run) into.set(last, run);
		return {
			...said,
			id: last,
			...(inner ? { items: described(inner, into) } : {}),
		};
	});
}

/**
 * Show these menus, instead of the ones before; again when a signal they read
 * changes. Until the function returned is called. Throws on what is no
 * shortcut.
 */
export function menuBar(menus: () => readonly Menu[]): () => void {
	write ??= menuWriter();
	const describe = write;
	stop?.();
	const show = (shown: readonly Menu[], dark: boolean) => {
		const items = describe(shown.map((menu) => menu.items));
		native().menuBar({
			dark,
			menus: shown.map(({ label }, at) => ({ label, items: items[at] })),
		});
	};
	const end = effect(() => {
		const [shown, dark] = [menus(), colorScheme() === "dark"];
		untrack(() => show(shown, dark));
	});
	const ended = () => {
		if (stop !== ended) return;
		stop = null;
		end();
		show([], false);
	};
	stop = ended;
	return ended;
}
