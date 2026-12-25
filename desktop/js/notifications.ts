/**
 * The system's notifications, on the native module OrbitNotifications
 * (src/notify.rs):
 *
 *     const shown = await notify({
 *       title: "Marie",
 *       body: "Are you there?",
 *       actions: [{ id: "later", label: "Later" }],
 *       onClick: (action) => action === "later" ? snooze() : open(message),
 *     });
 *     shown.close();
 *
 * A failure is an `Error` with a `code`: `E_ORBIT_NOTIFICATIONS_DENIED` when
 * the user wants none of the app's, `E_ORBIT_NOTIFICATIONS_UNAVAILABLE` when the
 * system shows none, `E_ORBIT_NOTIFICATIONS_FAILED`.
 */
import { nativeModule } from "../../src/modules.js";

export interface NotificationOptions {
	title: string;
	body?: string;
	/** Without a sound. */
	silent?: boolean;
	/** One with the same `tag` takes the place of the one shown before. */
	tag?: string;
	/** Its buttons, where the system has them: three at most show everywhere. */
	actions?: { id: string; label: string }[];
	/**
	 * It was clicked: the app's window is in front. Or one of its buttons was, by
	 * its `id`: the window stays where it is.
	 */
	onClick?: (action?: string) => unknown;
	/** It went without a click: closed by the user, the app or the system. */
	onClose?: () => unknown;
}

export interface ShownNotification {
	close(): void;
}

interface Told {
	id: number;
	clicked: boolean;
	action?: string;
}

interface NativeNotifications {
	show(id: number, options: { [name: string]: unknown }): Promise<void>;
	close(id: number): void;
}

const native = () => nativeModule<NativeNotifications>("OrbitNotifications");

let last = 0;
let listening = false;
const shown = new Map<number, NotificationOptions>();

function listen(): void {
	if (listening) return;
	listening = true;
	native().addListener("told", (payload) => {
		const { id, clicked, action }: Told = Object(payload);
		const options = shown.get(id);
		shown.delete(id);
		if (clicked) options?.onClick?.(action);
		else options?.onClose?.();
	});
}

/** Show a notification, whether or not the app's window is in front. */
export async function notify(
	options: NotificationOptions,
): Promise<ShownNotification> {
	listen();
	last += 1;
	const id = last;
	const { title, body, silent, tag, actions } = options;
	shown.set(id, options);
	try {
		await native().show(id, { title, body, silent, tag, actions });
	} catch (error) {
		shown.delete(id);
		throw error;
	}
	return { close: () => native().close(id) };
}
