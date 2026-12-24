/**
 * The app's shortcuts, and the keyboard given to one of its elements, on the
 * native module OrbitKeyboard (src/keyboard.rs):
 *
 *     const remove = shortcut("Mod+S", save); // Command on a Mac, else Ctrl
 *     focus("search"); // <input id="search">
 *
 * The keys typed in an element are its `@keydown` and `@keyup`.
 */
import { nativeModule } from "../../src/modules.js";

interface NativeKeyboard {
	shortcuts(written: string[]): void;
	focus(id: string | null): void;
	focusIn(id: string): void;
}

const native = () => nativeModule<NativeKeyboard>("OrbitKeyboard");

interface Shortcut {
	written: string;
	run: () => void;
}

let shortcuts: Shortcut[] = [];
let listening = false;

function set(next: Shortcut[]): void {
	native().shortcuts([...new Set(next.map(({ written }) => written))]);
	shortcuts = next;
}

/**
 * Call `run` when the keys are pressed, wherever the keyboard is, instead of
 * what they do; until the function returned is called. Of two with the same
 * keys, the last asked for runs. A key without Ctrl, Alt or Command stays a
 * text field's while the user is in one, Escape and F1 to F12 aside.
 *
 * Throws on what is no shortcut. Written `Mod+Shift+S`, `Alt+ArrowUp`, `F5`.
 */
export function shortcut(keys: string, run: () => void): () => void {
	const added = { written: keys.replace(/\s/g, "").toLowerCase(), run };
	set([...shortcuts, added]);
	if (!listening) {
		listening = true;
		native().addListener("shortcut", (written) => {
			shortcuts
				.filter((known) => known.written === written)
				.at(-1)
				?.run();
		});
	}
	return () => {
		if (shortcuts.includes(added))
			set(shortcuts.filter((known) => known !== added));
	};
}

/**
 * Give the keyboard to the element with this `id`, as soon as it shows (it
 * may have just been added), or to none. It must be a field, or have a
 * `@click` or a `tabindex`. A layer that closes gives back what it had.
 */
export function focus(id: string | null): void {
	native().focus(id);
}

/**
 * Give the keyboard to the first thing in the element with this `id` that Tab
 * stops on, or to the element itself when it holds none: a dialog that opens.
 */
export function focusIn(id: string): void {
	native().focusIn(id);
}
