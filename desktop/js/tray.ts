/**
 * The app's icon by the clock, on the native module OrbitWindows (src/tray.rs):
 *
 *     tray(() => ({
 *       title: `${unread()} unread`,
 *       items: [
 *         { role: "show" },
 *         { label: "Mute", checked: muted(), run: () => muted(!muted()) },
 *         "separator",
 *         { role: "quit" },
 *       ],
 *     }));
 *
 * While it shows, closing the app's own window leaves the app running: a click
 * on the icon opens it again, on a Mac the menu's `show`. Where the system has
 * no place for such icons, closing the window ends the app, as without one.
 */
import { effect, untrack } from "@c9up/aurora/core";
import { nativeModule } from "../../src/modules.js";
import { type MenuItem, menuWriter } from "./menubar.js";

export interface TrayOptions {
	/** What it says under the mouse: the app's name when left out. */
	title?: string;
	/**
	 * Its menu: Show window and Quit when left out. Of the roles, it has these
	 * two; its items have no shortcut.
	 */
	items?: ReadonlyArray<MenuItem | "separator">;
	/** False ends the app with its window all the same. */
	keepRunning?: boolean;
}

interface NativeTray {
	tray(look: { [name: string]: unknown } | null): void;
}

let write: ReturnType<typeof menuWriter> | null = null;
let stop: (() => void) | null = null;

/**
 * Show the icon, instead of the one before; as it is now when a signal it reads
 * changes. Until the function returned is called: the window opens if it was
 * closed.
 */
export function tray(look: () => TrayOptions = () => ({})): () => void {
	const native = nativeModule<NativeTray>("OrbitWindows");
	write ??= menuWriter();
	const describe = write;
	stop?.();
	const end = effect(() => {
		const { items, title, keepRunning } = look();
		untrack(() => {
			const [written] = describe([items ?? []]);
			native.tray({ title, keepRunning, items: items && written });
		});
	});
	const ended = () => {
		if (stop !== ended) return;
		stop = null;
		end();
		describe([[]]);
		native.tray(null);
	};
	stop = ended;
	return ended;
}
