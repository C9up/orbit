import { afterEach, describe, expect, it, vi } from "vitest";

/**
 * Stands in for orbit_modules.cpp over OrbitModules.kt: modules by name, a
 * method list each, and the settle / emit callbacks the host would call
 * later on the JS thread.
 */
class FakeRegistry {
	readonly calls: Array<[number, number, unknown[]]> = [];
	readonly pending: Array<
		(error: string | null, value: string | null) => void
	> = [];
	emit: ((module: number, event: string, payload: string) => void) | null =
		null;
	describes = 0;

	describe(name: string): string | null {
		this.describes++;
		if (name !== "OrbitClipboard") return null;
		return JSON.stringify({
			id: 7,
			methods: [
				["hasText", "sync"],
				["readText", "promise"],
				["fail", "sync"],
			],
		});
	}

	call(module: number, method: number, args: string): string {
		this.calls.push([module, method, JSON.parse(args)]);
		if (method === 2)
			return `e${JSON.stringify({ code: "E_ORBIT_CLIPBOARD_DENIED", message: "no" })}`;
		return `v${JSON.stringify(true)}`;
	}

	callAsync(
		module: number,
		method: number,
		args: string,
		settle: (error: string | null, value: string | null) => void,
	): void {
		this.calls.push([module, method, JSON.parse(args)]);
		this.pending.push(settle);
	}

	setEmitter(
		emit: (module: number, event: string, payload: string) => void,
	): void {
		this.emit = emit;
	}
}

async function load(registry: FakeRegistry) {
	vi.resetModules();
	Reflect.set(globalThis, "__orbitNative", registry);
	return import("../../src/modules.js");
}

afterEach(() => {
	Reflect.deleteProperty(globalThis, "__orbitNative");
	Reflect.deleteProperty(globalThis, "__turboModuleProxy");
});

interface Clipboard {
	hasText(): boolean;
	readText(): Promise<string>;
	fail(): void;
}

describe("nativeModule", () => {
	it("calls a synchronous method with its arguments as JSON", async () => {
		const registry = new FakeRegistry();
		const { nativeModule } = await load(registry);
		const clipboard = nativeModule<Clipboard>("OrbitClipboard");
		expect(clipboard.hasText()).toBe(true);
		expect(registry.calls).toEqual([[7, 0, []]]);
	});

	it("settles a promise method when the host settles it, value or failure", async () => {
		const registry = new FakeRegistry();
		const { nativeModule } = await load(registry);
		const clipboard = nativeModule<Clipboard>("OrbitClipboard");
		const read = clipboard.readText();
		const refused = clipboard.readText();
		registry.pending[0]?.(null, JSON.stringify("café \u{1F600}"));
		registry.pending[1]?.(
			JSON.stringify({ code: "E_ORBIT_CLIPBOARD_DENIED", message: "denied" }),
			null,
		);
		await expect(read).resolves.toBe("café \u{1F600}");
		await expect(refused).rejects.toMatchObject({
			code: "E_ORBIT_CLIPBOARD_DENIED",
			message: "denied",
		});
	});

	it("throws a synchronous failure with the native code", async () => {
		const { nativeModule } = await load(new FakeRegistry());
		const clipboard = nativeModule<Clipboard>("OrbitClipboard");
		expect(() => clipboard.fail()).toThrow(
			expect.objectContaining({ code: "E_ORBIT_CLIPBOARD_DENIED" }),
		);
	});

	it("builds a module once", async () => {
		const registry = new FakeRegistry();
		const { nativeModule } = await load(registry);
		expect(nativeModule("OrbitClipboard")).toBe(nativeModule("OrbitClipboard"));
		expect(registry.describes).toBe(1);
	});

	it("hands a module's events to its listeners until they are removed", async () => {
		const registry = new FakeRegistry();
		const { nativeModule } = await load(registry);
		const clipboard = nativeModule<Clipboard>("OrbitClipboard");
		const got: unknown[] = [];
		const subscription = clipboard.addListener("onChange", (payload) =>
			got.push(payload),
		);
		registry.emit?.(7, "onChange", JSON.stringify({ text: "a" }));
		registry.emit?.(8, "onChange", JSON.stringify({ text: "other module" }));
		registry.emit?.(7, "onOther", JSON.stringify({ text: "other event" }));
		subscription.remove();
		registry.emit?.(7, "onChange", JSON.stringify({ text: "b" }));
		expect(got).toEqual([{ text: "a" }]);
	});

	it("refuses a module no package registered", async () => {
		const { nativeModule, hasNativeModule } = await load(new FakeRegistry());
		const { E_ORBIT_NO_MODULE } = await import("../../src/errors.js");
		expect(hasNativeModule("OrbitNothing")).toBe(false);
		expect(hasNativeModule("OrbitClipboard")).toBe(true);
		expect(() => nativeModule("OrbitNothing")).toThrow(E_ORBIT_NO_MODULE);
	});

	it("asks React Native's NativeOrbit to install the registry when it is not there", async () => {
		vi.resetModules();
		const registry = new FakeRegistry();
		Reflect.set(globalThis, "__turboModuleProxy", (name: string) =>
			name === "NativeOrbit"
				? {
						install() {
							Reflect.set(globalThis, "__orbitNative", registry);
							return true;
						},
					}
				: null,
		);
		const { nativeModule } = await import("../../src/modules.js");
		expect(nativeModule<Clipboard>("OrbitClipboard").hasText()).toBe(true);
	});

	it("says what is missing without a registry", async () => {
		vi.resetModules();
		const { nativeModule } = await import("../../src/modules.js");
		const { E_ORBIT_NO_MODULE } = await import("../../src/errors.js");
		expect(() => nativeModule("OrbitClipboard")).toThrow(E_ORBIT_NO_MODULE);
	});
});

describe("installFakeModules", () => {
	it("serves plain objects through the same JSON crossing", async () => {
		vi.resetModules();
		const { installFakeModules } = await import("../../src/modulesTesting.js");
		const native = installFakeModules({
			OrbitClipboard: {
				hasText: () => true,
				async readText() {
					return "x";
				},
				async fail() {
					throw Object.assign(new Error("no"), {
						code: "E_ORBIT_CLIPBOARD_DENIED",
					});
				},
			},
		});
		const { nativeModule } = await import("../../src/modules.js");
		const clipboard = nativeModule<Clipboard & { fail(): Promise<void> }>(
			"OrbitClipboard",
		);
		expect(clipboard.hasText()).toBe(true);
		await expect(clipboard.readText()).resolves.toBe("x");
		await expect(clipboard.fail()).rejects.toMatchObject({
			code: "E_ORBIT_CLIPBOARD_DENIED",
		});
		const got: unknown[] = [];
		clipboard.addListener("onChange", (payload) => got.push(payload));
		native.emit("OrbitClipboard", "onChange", { text: "y" });
		expect(got).toEqual([{ text: "y" }]);
		expect(native.calls.map(([, method]) => method)).toEqual([
			"hasText",
			"readText",
			"fail",
		]);
		native.uninstall();
		expect(Reflect.get(globalThis, "__orbitNative")).toBeUndefined();
	});
});
