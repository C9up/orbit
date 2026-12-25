/**
 * The app opened when the user logs in, on the native module OrbitLogin
 * (src/login.rs). For the user to choose, not the app:
 *
 *     const atLogin = signal(opensAtLogin());
 *     const toggle = () => {
 *       openAtLogin(!atLogin(), { hidden: true });
 *       atLogin(opensAtLogin());
 *     };
 */
import { nativeModule } from "../../src/modules.js";

interface NativeLogin {
	opens(): boolean;
	open(on: boolean, hidden: boolean): void;
}

const native = () => nativeModule<NativeLogin>("OrbitLogin");

/** Whether it does. The user can also turn it off in the system's settings. */
export const opensAtLogin = (): boolean => native().opens();

/**
 * Open the app at login from now on, or no more. `hidden`: without its window,
 * in its icon by the clock (`tray()`). It throws when the system refuses, and
 * for an app that is not packaged.
 */
export function openAtLogin(
	on: boolean,
	{ hidden = false }: { hidden?: boolean } = {},
): void {
	native().open(on, hidden);
}
