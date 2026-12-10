/**
 * `@c9up/orbit/modules/testing` — native modules in a package's tests, in
 * Node: plain objects stand in for the Kotlin modules behind
 * `@c9up/orbit/modules`, through the same JSON crossing an app's host does.
 *
 *     const native = installFakeModules({
 *       OrbitClipboard: { async readText() { return "x"; } },
 *     });
 *     native.emit("OrbitClipboard", "onChange", { text: "y" });
 *
 * An `async` method is a promise method, any other a synchronous one, as a
 * Kotlin method taking an `OrbitPromise` or not. A thrown error with a `code`
 * reaches JS with that code. Call `uninstall()` (and reset the module graph)
 * between tests.
 */

type Fake = Record<string, unknown>;

export interface FakeModules {
	/** Send `event` with `payload` to the module's listeners, as a Kotlin `emit` would. */
	emit(module: string, event: string, payload?: unknown): void;
	/** The calls made, in order: module, method, arguments (after the JSON crossing). */
	readonly calls: Array<[string, string, unknown[]]>;
	/** Take the registry away again. */
	uninstall(): void;
}

function failure(error: unknown): string {
	const code: unknown =
		typeof error === "object" && error !== null
			? Reflect.get(error, "code")
			: undefined;
	return JSON.stringify({
		code: typeof code === "string" ? code : "E_ORBIT_MODULE",
		message: error instanceof Error ? error.message : String(error),
	});
}

function encode(value: unknown): string {
	return value === undefined ? "null" : JSON.stringify(value);
}

function isAsync(fn: unknown): boolean {
	return typeof fn === "function" && fn.constructor.name === "AsyncFunction";
}

/** Install a fake `globalThis.__orbitNative` serving `modules`. */
export function installFakeModules(modules: Record<string, Fake>): FakeModules {
	const names = Object.keys(modules);
	const calls: Array<[string, string, unknown[]]> = [];
	let emitter:
		| ((module: number, event: string, payload: string) => void)
		| null = null;
	const methodsOf = (name: string): string[] => {
		const fake = modules[name] ?? {};
		return Object.keys(fake)
			.filter((key) => typeof fake[key] === "function")
			.sort();
	};
	const invoke = (id: number, index: number, args: string): unknown => {
		const name = names[id - 1] ?? "";
		const method = methodsOf(name)[index] ?? "";
		const values: unknown[] = JSON.parse(args);
		calls.push([name, method, values]);
		const fn = modules[name]?.[method];
		if (typeof fn !== "function") throw new Error(`no method ${index}`);
		return Reflect.apply(fn, modules[name], values);
	};
	const registry = {
		describe(name: string): string | null {
			const id = names.indexOf(name) + 1;
			if (id === 0) return null;
			const methods = methodsOf(name).map((method) => [
				method,
				isAsync(modules[name]?.[method]) ? "promise" : "sync",
			]);
			return JSON.stringify({ id, methods });
		},
		call(id: number, index: number, args: string): string {
			try {
				return `v${encode(invoke(id, index, args))}`;
			} catch (error) {
				return `e${failure(error)}`;
			}
		},
		callAsync(
			id: number,
			index: number,
			args: string,
			settle: (error: string | null, value: string | null) => void,
		): void {
			Promise.resolve()
				.then(() => invoke(id, index, args))
				.then(
					(value) => settle(null, encode(value)),
					(error: unknown) => settle(failure(error), null),
				);
		},
		setEmitter(
			emit: (module: number, event: string, payload: string) => void,
		): void {
			emitter = emit;
		},
	};
	Reflect.set(globalThis, "__orbitNative", registry);
	return {
		calls,
		emit(module, event, payload) {
			emitter?.(names.indexOf(module) + 1, event, encode(payload));
		},
		uninstall() {
			if (Reflect.get(globalThis, "__orbitNative") === registry) {
				Reflect.deleteProperty(globalThis, "__orbitNative");
			}
		},
	};
}
