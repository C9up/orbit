/**
 * The system's clipboard for the app, on the native module OrbitClipboard
 * (src/clipboard.rs). `run()` puts it on `navigator.clipboard`, so what copies
 * in a browser copies here. A failure is an `Error` with the code
 * `E_ORBIT_CLIPBOARD`.
 */
import { nativeModule } from "../../src/modules.js";

interface NativeClipboard {
	readText(): Promise<string>;
	writeText(text: string): Promise<void>;
}

const native = () => nativeModule<NativeClipboard>("OrbitClipboard");

export const clipboard = {
	/** Its text, "" when it holds none. */
	async readText(): Promise<string> {
		return native().readText();
	},
	async writeText(text: string): Promise<void> {
		await native().writeText(String(text));
	},
};

export function installClipboard(): void {
	const before: unknown = Reflect.get(globalThis, "navigator");
	const navigator = typeof before === "object" && before !== null ? before : {};
	if (Reflect.get(navigator, "clipboard") !== undefined) return;
	Object.defineProperty(navigator, "clipboard", { value: clipboard });
	if (navigator !== before)
		Object.defineProperty(globalThis, "navigator", {
			value: navigator,
			configurable: true,
			writable: true,
		});
}
