/**
 * `@c9up/orbit/react-native` — an app's entry on a phone.
 *
 *     import { run } from "@c9up/orbit/react-native";
 *     import { App } from "./App.js";
 *     run(App);
 *
 * React Native supplies the JS engine and the activity; nothing of React is
 * used. Its NativeOrbit TurboModule only installs orbit's host and module
 * registry, the same two orbit's own Hermes host installs. `run` registers the app under the name
 * the activity `ream android:*` generates starts, gives orbit its native host
 * and the app's style table, and mounts the root component with the launch
 * props (intent extras). The
 * back button and the back gesture pop the innermost shown stack; with none
 * to pop, the app goes back as any Android app does. React Native's `URL` is
 * replaced by a standard one when it is not one (see `url.ts`).
 */
import type { TemplateResult } from "@c9up/aurora/renderer";
// The app's style table: `ream android:*` compiles the app's Tailwind build
// into it and Metro serves it under this name.
import styles from "@c9up/orbit-styles";
import {
	Appearance,
	AppRegistry,
	BackHandler,
	Dimensions,
	TurboModuleRegistry,
} from "react-native";
import type { Root } from "../commit.js";
import { E_ORBIT_NO_HOST } from "../errors.js";
import { NATIVE_MODULE_NAME, type OrbitHost, useHost } from "../host.js";
import { goBack } from "../stack.js";
import { colorScheme, useStyles } from "../styles.js";
import { mount } from "../template.js";
import { installTextDecoder } from "../textDecoder.js";
import { installStandardUrl } from "../url.js";

// Before the app's own modules run: React Native's URL resolves a relative
// reference by appending it to the base, and photon's router (and any code
// shared with the browser) needs the standard one.
installStandardUrl();
// Hermes has TextEncoder but no TextDecoder: libraries shared with the web
// (msgpack, protobuf…) would die at load.
installTextDecoder();

/** The name the generated activity starts the app by. */
export const APP_NAME = "main";

export type LaunchProps = { [key: string]: unknown };

const METHODS: ReadonlyArray<keyof OrbitHost> = [
	"setViewport",
	"commit",
	"imageBytes",
	"layout",
	"scroll",
	"setEventHandler",
];

function isOrbitHost(value: unknown): value is OrbitHost {
	return (
		typeof value === "object" &&
		value !== null &&
		METHODS.every((name) => typeof Reflect.get(value, name) === "function")
	);
}

export interface RunOptions {
	/**
	 * `system` (default): `dark:` follows the phone's setting, as a browser's
	 * `prefers-color-scheme` — until the app sets `colorScheme(…)` itself.
	 * `light` / `dark`: that one, whatever the phone says.
	 */
	colorScheme?: "system" | "light" | "dark";
}

/**
 * Follow the phone's light / dark setting into `colorScheme`, as long as the
 * app has not chosen one itself (a value set by anything else stops it).
 */
function followSystemScheme(): void {
	const read = (
		value: "light" | "dark" | null | undefined,
	): "light" | "dark" => (value === "dark" ? "dark" : "light");
	let set = read(Appearance.getColorScheme());
	colorScheme(set);
	const subscription = Appearance.addChangeListener(({ colorScheme: next }) => {
		if (colorScheme() !== set) {
			subscription.remove();
			return;
		}
		set = read(next);
		colorScheme(set);
	});
}

/**
 * React Native stops the activity's surface when the activity goes — recreated
 * for a change it does not handle (font size, language, display size), or
 * finished by the back button — through a global only React's renderer
 * installs: without it the call throws and the app dies. orbit's tree outlives
 * the activity, so there is nothing to stop: the next activity shows it again.
 */
function installStopSurface(): void {
	const global = globalThis as { RN$stopSurface?: (surfaceId: number) => void };
	global.RN$stopSurface ??= () => {};
}

/** Register `root` as the app and mount it when the activity starts. */
export function run(
	root: (props: LaunchProps) => TemplateResult,
	options: RunOptions = {},
): void {
	installStopSurface();
	let mounted: Root | null = null;
	AppRegistry.registerRunnable(APP_NAME, ({ initialProps }) => {
		// A new activity (the last one was recreated or closed): the app, its
		// state and its listeners are still here, only its views are new.
		if (mounted) {
			mounted.remount();
			return;
		}
		// The TurboModule installs orbit's host (and its module registry) on
		// the runtime; the host's methods are plain JSI functions from then on.
		const orbit: unknown = TurboModuleRegistry.getEnforcing(NATIVE_MODULE_NAME);
		if (typeof orbit === "object" && orbit !== null) {
			const install: unknown = Reflect.get(orbit, "install");
			if (typeof install === "function") Reflect.apply(install, orbit, []);
		}
		const host: unknown = Reflect.get(globalThis, "__orbitHost");
		if (!isOrbitHost(host)) {
			throw new E_ORBIT_NO_HOST([
				`the ${NATIVE_MODULE_NAME} module did not install orbit's native host: is the app built by ream android:build?`,
			]);
		}
		useHost(host);
		useStyles(styles);
		const scheme = options.colorScheme ?? "system";
		if (scheme === "system") followSystemScheme();
		else colorScheme(scheme);
		BackHandler.addEventListener("hardwareBackPress", goBack);
		mounted = mount(root(initialProps ?? {}), {
			viewport: Dimensions.get("window"),
		});
	});
}
