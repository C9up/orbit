import { E_ORBIT_NO_HOST } from "./errors.js";
import { useNativeMotion } from "./motion.js";

/**
 * What orbit needs from the native side: the Rust host behind JSI (the
 * `NativeOrbit` TurboModule, see `specs/NativeOrbit.ts`), or a fake in tests.
 * Structural on purpose: orbit's core imports nothing from React Native.
 */
export interface OrbitHost {
	/** It wants each node's `semantics` prop (see `semantics.ts`): a desktop. */
	readonly semantics?: boolean;
	/**
	 * It has a mouse and a keyboard, and says what they are on (`topHover`,
	 * `topActive`, `topFocused`): a desktop.
	 */
	readonly states?: boolean;
	/** The mouse's shape over what is under it, as CSS names it; "" for the host's own. */
	cursor?(name: string): void;
	/**
	 * What the key numbered `id` does may be done, or not (`prevented`): the
	 * answer to a `topKeyDown` with an `id` that is not 0.
	 */
	answerKey?(id: number, prevented: boolean): void;
	/** The root's size in dp. */
	setViewport(width: number, height: number): void;
	/** Apply a JSON batch of tree operations; returns the host's JSON report. */
	commit(ops: string): string;
	/**
	 * The bytes an image node shows (`<img src=${bytes}>`): copied into the
	 * host's memory, never to disk, and dropped (zeroed) with the node.
	 */
	imageBytes(tag: number, bytes: Uint8Array): void;
	/**
	 * Where nodes were laid out: a JSON array of tags in, a JSON array of
	 * `[x, y, width, height]` (dp, the root's coordinates, scroll offsets left
	 * out) or null per tag out.
	 */
	layout(tags: string): string;
	/** Scroll a scroll view by `by` dp, or to its end. */
	scroll(tag: number, by: number, toEnd: boolean): void;
	/**
	 * Scroll a scroll view to `y` dp. For a host that scrolls by itself to what
	 * takes the keyboard: a distance would add up with that. `smooth` glides.
	 */
	scrollTo?(tag: number, y: number, smooth: boolean): void;
	/**
	 * Events from host views: touches (React Native's touch event types, in dp),
	 * text fields (`topChange`, `topFocus`, `topBlur`, `topSubmit`, with the
	 * text in `data`), `topScroll` from a scroll view with its offset in `y`
	 * (dp; a host with `states` says `user` in `data` when it is their doing), and `topViewport` on tag 0 when the window resized (the keyboard),
	 * with `x`/`y` the new size in dp. A host with several windows sends it on
	 * the root of another one too, and `topWindow` there when the user is in it. A host with `states` sends `topHover` with
	 * the deepest view under the mouse each time it is another one, 0 for none;
	 * so it does `topActive` with the one held down, and `topFocused` with the
	 * one that has the keyboard, `data` being `visible` when it shows it,
	 * and `topDown` with the view a mouse button goes down on, disabled or not.
	 * `topKeyDown` and `topKeyUp`, from a host that takes `semantics.keys`, go
	 * to the view with the keyboard, or to the app's root when none has it, the
	 * key as JSON in `data`.
	 */
	setEventHandler(
		handler: (
			tag: number,
			type: string,
			x: number,
			y: number,
			data: string,
		) => void,
	): void;
	motionValue(tag: number, initial: number): void;
	motionInterpolate(
		tag: number,
		input: number,
		from: readonly number[],
		to: readonly number[],
	): void;
	motionSet(tag: number, value: number): void;
	motionStop(tag: number): void;
	motionFrames(
		tag: number,
		frames: readonly number[],
		to: number,
		loop: boolean,
	): void;
	motionSpring(
		tag: number,
		to: number,
		stiffness: number,
		damping: number,
		mass: number,
	): void;
	/** Forget a motion value or interpolation, its animation and its bindings. */
	motionDispose(tag: number): void;
	/** prop: 0 opacity, 1 translateX, 2 translateY, 3 scale, 4 visible (> 0.5). */
	motionBind(view: number, prop: number, node: number): void;
	motionBindScroll(scrollView: number, value: number): void;
}

const METHODS: ReadonlyArray<keyof OrbitHost> = [
	"setViewport",
	"commit",
	"imageBytes",
	"layout",
	"scroll",
	"setEventHandler",
];

/** Whether `value` is the host the native side installs on `globalThis.__orbitHost`. */
export function isOrbitHost(value: unknown): value is OrbitHost {
	return (
		typeof value === "object" &&
		value !== null &&
		METHODS.every((name) => typeof Reflect.get(value, name) === "function")
	);
}

/** The TurboModule name the native side registers. */
export const NATIVE_MODULE_NAME = "NativeOrbit";

let host: OrbitHost | null = null;

/** Give orbit its native host, once, before `mount`. */
export function useHost(next: OrbitHost): void {
	host = next;
	// aurora's motion values made from now on live in this host.
	useNativeMotion();
}

export function currentHost(): OrbitHost {
	if (host === null) {
		throw new E_ORBIT_NO_HOST([
			`no native host: call useHost(TurboModuleRegistry.getEnforcing("${NATIVE_MODULE_NAME}")) before mount()`,
		]);
	}
	return host;
}
