/**
 * `@c9up/orbit/modules` — an orbit-* package's native module, on whichever
 * host runs the app: orbit's own Hermes host, or React Native's runtime.
 *
 *     import { nativeModule } from "@c9up/orbit/modules";
 *     const clipboard = nativeModule<NativeClipboard>("OrbitClipboard");
 *     await clipboard.readText();
 *
 * A module is a Kotlin class (com.c9up.orbit.modules.OrbitModule) whose
 * `@OrbitMethod` functions become the object's methods: synchronous, or
 * returning a promise when the Kotlin function takes an `OrbitPromise`.
 * Arguments and results cross as JSON. A failure is an `Error` with the
 * native side's `code`. A module's events reach `addListener`.
 */
import { E_ORBIT_NO_MODULE } from "./errors.js";

/** What the host installs on `globalThis.__orbitNative` (orbit_modules.cpp). */
interface NativeRegistry {
	describe(name: string): string | null;
	call(module: number, method: number, args: string): string;
	callAsync(
		module: number,
		method: number,
		args: string,
		settle: (error: string | null, value: string | null) => void,
	): void;
	setEmitter(
		emit: (module: number, event: string, payload: string) => void,
	): void;
}

/** A listener's handle, as React Native's EventSubscription. */
export interface Subscription {
	remove(): void;
}

/** Every module object has these, besides its own methods. */
export interface ModuleEvents {
	/** `listener` gets each of the module's `event`, until `remove()`. */
	addListener(
		event: string,
		listener: (payload: unknown) => void,
	): Subscription;
}

interface Description {
	id: number;
	methods: Array<[string, "sync" | "promise"]>;
}

/** A native failure: the module's `code` and message. */
export interface NativeError extends Error {
	readonly code: string;
}

function isRecord(value: unknown): value is Record<string, unknown> {
	return typeof value === "object" && value !== null;
}

function isRegistry(value: unknown): value is NativeRegistry {
	return (
		isRecord(value) &&
		typeof value.describe === "function" &&
		typeof value.call === "function" &&
		typeof value.callAsync === "function" &&
		typeof value.setEmitter === "function"
	);
}

function isDescription(value: unknown): value is Description {
	return (
		isRecord(value) &&
		typeof value.id === "number" &&
		Array.isArray(value.methods) &&
		value.methods.every(
			(method: unknown) =>
				Array.isArray(method) &&
				typeof method[0] === "string" &&
				(method[1] === "sync" || method[1] === "promise"),
		)
	);
}

/**
 * The registry: installed by orbit's Hermes host before the app's code, or,
 * on React Native, by the NativeOrbit TurboModule's `install`.
 */
function lookup(): NativeRegistry | undefined {
	const installed: unknown = Reflect.get(globalThis, "__orbitNative");
	if (isRegistry(installed)) return installed;
	const proxy: unknown = Reflect.get(globalThis, "__turboModuleProxy");
	const orbit: unknown =
		typeof proxy === "function"
			? Reflect.apply(proxy, undefined, ["NativeOrbit"])
			: Reflect.get(
					Reflect.get(globalThis, "nativeModuleProxy") ?? {},
					"NativeOrbit",
				);
	if (isRecord(orbit) && typeof orbit.install === "function") {
		Reflect.apply(orbit.install, orbit, []);
		const now: unknown = Reflect.get(globalThis, "__orbitNative");
		if (isRegistry(now)) return now;
	}
	return undefined;
}

let registry: NativeRegistry | undefined;
const modules = new Map<string, object>();
const listeners = new Map<
	number,
	Map<string, Set<(payload: unknown) => void>>
>();

function nativeError(text: string): NativeError {
	let code = "E_ORBIT_MODULE";
	let message = text;
	try {
		const parsed: unknown = JSON.parse(text);
		if (isRecord(parsed)) {
			if (typeof parsed.code === "string") code = parsed.code;
			if (typeof parsed.message === "string") message = parsed.message;
		}
	} catch {
		// Not JSON: the text is the message.
	}
	return Object.assign(new Error(message), { code });
}

function decode(json: string | null): unknown {
	return json === null || json === "" ? undefined : JSON.parse(json);
}

function connect(): NativeRegistry {
	if (registry !== undefined) return registry;
	const found = lookup();
	if (found === undefined) {
		throw new E_ORBIT_NO_MODULE([
			"no native module registry: the app does not run on orbit's native host (build it with ream android:*)",
		]);
	}
	found.setEmitter((module, event, payload) => {
		const set = listeners.get(module)?.get(event);
		if (set === undefined || set.size === 0) return;
		const value = decode(payload);
		for (const listener of [...set]) listener(value);
	});
	registry = found;
	return found;
}

function build(native: NativeRegistry, description: Description): object {
	const { id } = description;
	const module: Record<string, unknown> = {};
	description.methods.forEach(([name, kind], index) => {
		module[name] =
			kind === "sync"
				? (...args: unknown[]) => {
						const out = native.call(id, index, JSON.stringify(args));
						if (out.startsWith("e")) throw nativeError(out.slice(1));
						return decode(out.slice(1));
					}
				: (...args: unknown[]) =>
						new Promise((resolve, reject) => {
							native.callAsync(
								id,
								index,
								JSON.stringify(args),
								(error, value) => {
									if (error !== null) reject(nativeError(error));
									else resolve(decode(value));
								},
							);
						});
	});
	module.addListener = (
		event: string,
		listener: (payload: unknown) => void,
	): Subscription => {
		let events = listeners.get(id);
		if (events === undefined) {
			events = new Map();
			listeners.set(id, events);
		}
		let set = events.get(event);
		if (set === undefined) {
			set = new Set();
			events.set(event, set);
		}
		set.add(listener);
		const owned = set;
		return { remove: () => void owned.delete(listener) };
	};
	return module;
}

/** Whether a package registered the module `name` in this app. */
export function hasNativeModule(name: string): boolean {
	if (modules.has(name)) return true;
	const native = registry ?? lookup();
	return native !== undefined && native.describe(name) !== null;
}

/**
 * The native module `name`, built once. Throws `E_ORBIT_NO_MODULE` when the
 * app has no such module: its package is not in the app's dependencies.
 */
export function nativeModule<T extends object>(name: string): T & ModuleEvents {
	const known = modules.get(name);
	if (known !== undefined) return known as T & ModuleEvents;
	const native = connect();
	const text = native.describe(name);
	const description: unknown = text === null ? null : JSON.parse(text);
	if (!isDescription(description)) {
		throw new E_ORBIT_NO_MODULE([
			`no native module ${name}: is its package in the app's dependencies?`,
		]);
	}
	const module = build(native, description);
	modules.set(name, module);
	return module as T & ModuleEvents;
}
