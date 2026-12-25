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
/** What the items run, and those of the bar before: one may just be chosen. */
let runs: Runs = new Map();
let runsBefore: Runs = new Map();
let listening = false;
let stop: (() => void) | null = null;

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
	if (!listening) {
		listening = true;
		native().addListener("menu", (id) => {
			const run = runs.get(Number(id)) ?? runsBefore.get(Number(id));
			run?.();
		});
	}
	stop?.();
	const show = (shown: readonly Menu[], dark: boolean) => {
		const next: Runs = new Map();
		native().menuBar({
			dark,
			menus: shown.map(({ label, items }) => ({
				label,
				items: described(items, next),
			})),
		});
		runsBefore = runs;
		runs = next;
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
