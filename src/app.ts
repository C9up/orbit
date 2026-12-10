/**
 * `@c9up/orbit/app` — an app's entry on a phone, on orbit's own Hermes host
 * (no React Native).
 *
 *     import { run } from "@c9up/orbit/app";
 *     import { App } from "./App.js";
 *     run(App);
 *
 * The host (`JsHost` and `OrbitActivity`, built by `ream android:*`) has
 * already installed orbit's native host and module registry when the bundle
 * runs. `run` gives orbit the host and the app's style table, follows the
 * phone's light / dark setting, and mounts the root component. The back button and the back gesture pop the
 * innermost shown stack; with none to pop, the app goes back as any Android
 * app does. A new activity (the last one recreated or closed) shows the same
 * tree again. `onLaunch` hears how the app was opened (a link, an intent's
 * extras).
 */
import "./hermes.js";
import type { TemplateResult } from "@c9up/aurora/renderer";
// The app's style table: `ream android:*` compiles the app's Tailwind build
// into it and its bundler resolves this name to it.
import styles from "@c9up/orbit-styles";
import { E_ORBIT_NO_HOST } from "./errors.js";
import { isOrbitHost, useHost } from "./host.js";
import { nativeModule, type Subscription } from "./modules.js";
import { goBack } from "./stack.js";
import { colorScheme, useStyles } from "./styles.js";
import { mount } from "./template.js";

/** The activity's side: `OrbitAppModule` in orbit's Android sources. */
interface NativeApp {
	colorScheme(): "light" | "dark";
	launch(): unknown;
	exit(): void;
}

/**
 * How the app was opened: the intent's URL (a link) and its string extras
 * (`adb shell am start --es mode camera`). Any app on the phone can open
 * this one with values of its choosing: check them as a page checks its URL.
 */
export interface Launch {
	url: string | null;
	extras: Record<string, string>;
}

export interface RunOptions {
	/**
	 * `system` (default): `dark:` follows the phone's setting, as a browser's
	 * `prefers-color-scheme` — until the app sets `colorScheme(…)` itself.
	 * `light` / `dark`: that one, whatever the phone says.
	 */
	colorScheme?: "system" | "light" | "dark";
}

interface Viewport {
	width: number;
	height: number;
}

function isViewport(value: unknown): value is Viewport {
	return (
		typeof value === "object" &&
		value !== null &&
		typeof Reflect.get(value, "width") === "number" &&
		typeof Reflect.get(value, "height") === "number"
	);
}

/** Mount `root` as the app, once, on orbit's host. */
export function run(
	root: () => TemplateResult,
	options: RunOptions = {},
): void {
	const host: unknown = Reflect.get(globalThis, "__orbitHost");
	if (!isOrbitHost(host)) {
		throw new E_ORBIT_NO_HOST([
			"orbit's native host is not installed: is the app built by ream android:build?",
		]);
	}
	useHost(host);
	useStyles(styles);
	const app = nativeModule<NativeApp>("OrbitApp");

	const scheme = options.colorScheme ?? "system";
	if (scheme === "system") {
		// Followed as long as the app has not chosen a scheme itself.
		let set = app.colorScheme();
		colorScheme(set);
		const subscription = app.addListener("colorScheme", (next) => {
			if (colorScheme() !== set) {
				subscription.remove();
				return;
			}
			set = next === "dark" ? "dark" : "light";
			colorScheme(set);
		});
	} else {
		colorScheme(scheme);
	}

	app.addListener("back", () => {
		if (!goBack()) app.exit();
	});

	const viewport: unknown = Reflect.get(globalThis, "__orbitViewport");
	const mounted = mount(root(), {
		viewport: isViewport(viewport) ? viewport : { width: 0, height: 0 },
	});
	app.addListener("remount", () => mounted.remount());
}

function launchOf(value: unknown): (Launch & { id: number }) | null {
	if (typeof value !== "object" || value === null) return null;
	const id: unknown = Reflect.get(value, "id");
	const url: unknown = Reflect.get(value, "url");
	const extras: unknown = Reflect.get(value, "extras");
	if (typeof id !== "number") return null;
	const strings: Record<string, string> = {};
	if (typeof extras === "object" && extras !== null) {
		for (const [key, item] of Object.entries(extras)) {
			if (typeof item === "string") strings[key] = item;
		}
	}
	return { id, url: typeof url === "string" ? url : null, extras: strings };
}

/**
 * Hear each intent that opens the app: the one that opened it, at once if
 * an activity already exists, else with the first activity; then each new
 * one (a link followed while the app runs). The JS starts before the
 * activity: an app that picks its first screen from the launch shows it
 * from here.
 *
 * Mounting from here waits for the activity, which costs a cold start the
 * time Android takes to create it (about 80 ms on a mid-range phone). An app
 * whose first screen does not depend on the launch calls `run()` at once and
 * only routes from here.
 */
export function onLaunch(listener: (launch: Launch) => void): Subscription {
	const app = nativeModule<NativeApp>("OrbitApp");
	let seen = 0;
	const take = (value: unknown): void => {
		const launch = launchOf(value);
		if (launch === null || launch.id <= seen) return;
		seen = launch.id;
		listener({ url: launch.url, extras: launch.extras });
	};
	const subscription = app.addListener("launch", take);
	take(app.launch());
	return subscription;
}
