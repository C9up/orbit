/**
 * The app's newer versions, on the native module OrbitUpdates
 * (src/updates.rs). `desktop.json` says where they are:
 *
 *     const update = await checkForUpdate();
 *     if (update?.installs) {
 *       await update.download((received, total) => progress(received / total));
 *       update.restart();
 *     }
 *
 * Without `restart()`, what was downloaded is installed when the app closes. A
 * failure is an `Error` with a `code`: `E_ORBIT_UPDATES_OFF` when the app was
 * packaged without updates, `E_ORBIT_UPDATES_UNTRUSTED` for what the app's key
 * did not sign, `E_ORBIT_UPDATES_MANUAL` when the app cannot replace itself,
 * `E_ORBIT_UPDATES_FAILED` otherwise.
 */
import { nativeModule } from "../../src/modules.js";

export interface Update {
	version: string;
	/** What changed, as the publisher wrote it. */
	notes: string;
	/** In bytes. */
	size: number;
	/** Whether the app can replace itself. A .deb cannot, nor a Mac's app: `open()`. */
	installs: boolean;
	download(progress?: (received: number, total: number) => void): Promise<void>;
	/** Close the app, install what was downloaded, open it again. */
	restart(): void;
	/** Open the new version's file in the browser. */
	open(): Promise<void>;
}

interface NativeUpdates {
	version(): string | null;
	restart(): void;
	check(): Promise<Pick<
		Update,
		"version" | "notes" | "size" | "installs"
	> | null>;
	download(): Promise<void>;
	open(): Promise<void>;
}

const native = () => nativeModule<NativeUpdates>("OrbitUpdates");

/** The version of the packaged app; null for one that is not. */
export const appVersion = (): string | null => native().version() ?? null;

/** The version to update to, or null when the app is up to date. */
export async function checkForUpdate(): Promise<Update | null> {
	const found = await native().check();
	if (!found) return null;
	return {
		...found,
		async download(progress) {
			const listener = native().addListener("progress", (told) => {
				if (Array.isArray(told)) progress?.(Number(told[0]), Number(told[1]));
			});
			try {
				await native().download();
			} finally {
				listener.remove();
			}
		},
		restart: () => native().restart(),
		open: () => native().open(),
	};
}
