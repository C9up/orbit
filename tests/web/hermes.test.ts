import { afterEach, describe, expect, it, vi } from "vitest";
import { webApis } from "../../src/web/install.js";

const saved = new Map<string, PropertyDescriptor | undefined>();
function hide(...names: string[]): void {
	for (const name of names) {
		saved.set(name, Object.getOwnPropertyDescriptor(globalThis, name));
		Reflect.deleteProperty(globalThis, name);
	}
}

afterEach(() => {
	for (const [name, descriptor] of saved) {
		if (descriptor === undefined) Reflect.deleteProperty(globalThis, name);
		else Object.defineProperty(globalThis, name, descriptor);
	}
	saved.clear();
	vi.resetModules();
});

describe("installWebApis", () => {
	it("installs only what the engine lacks", async () => {
		const nodeFetch = globalThis.fetch;
		hide(
			"XMLHttpRequest",
			"structuredClone",
			"crypto",
			"requestAnimationFrame",
			"cancelAnimationFrame",
			"__jshostRequestFrame",
		);
		const { installWebApis } = await import("../../src/web/install.js");
		const installed = installWebApis();
		expect(installed).toContain("XMLHttpRequest");
		expect(installed).toContain("structuredClone");
		expect(installed).toContain("crypto");
		expect(installed).not.toContain("fetch");
		expect(installed).not.toContain("requestAnimationFrame");
		expect(globalThis.fetch).toBe(nodeFetch);
		expect(Reflect.get(globalThis, "XMLHttpRequest")).toBe(
			webApis.XMLHttpRequest,
		);
		expect(Object.keys(globalThis)).not.toContain("XMLHttpRequest");
		expect(installWebApis()).toEqual([]);
	});

	it("completes a partial crypto, and frames with the host's primitive", async () => {
		hide("crypto", "requestAnimationFrame", "cancelAnimationFrame");
		const partial: Record<string, unknown> = {};
		Reflect.set(globalThis, "crypto", partial);
		Reflect.set(globalThis, "__jshostRequestFrame", () => {});
		saved.set("__jshostRequestFrame", undefined);
		const { installWebApis } = await import("../../src/web/install.js");
		const installed = installWebApis();
		expect(installed).toEqual(
			expect.arrayContaining([
				"crypto.getRandomValues",
				"crypto.randomUUID",
				"requestAnimationFrame",
				"cancelAnimationFrame",
			]),
		);
		expect(typeof partial.randomUUID).toBe("function");
	});

	it("keeps the engine's btoa and atob, failing as the web does", async () => {
		hide("btoa", "atob");
		// Hermes' own: right results, a plain Error on bad input.
		const engine = (encode: boolean) => (data: unknown) => {
			const text = String(data);
			if (encode ? /[^\0-\xff]/.test(text) : /[^A-Za-z0-9+/=]/.test(text))
				throw new Error("engine says no");
			return `engine:${text}`;
		};
		Reflect.set(globalThis, "btoa", engine(true));
		Reflect.set(globalThis, "atob", engine(false));
		const { installWebApis } = await import("../../src/web/install.js");
		expect(installWebApis()).toEqual(expect.arrayContaining(["btoa", "atob"]));
		expect(btoa("hi")).toBe("engine:hi");
		expect(atob("aGk=")).toBe("engine:aGk=");
		expect(() => btoa("\u0100")).toThrow(
			expect.objectContaining({ name: "InvalidCharacterError", code: 5 }),
		);
		expect(() => atob("***")).toThrow(
			expect.objectContaining({ name: "InvalidCharacterError" }),
		);
		expect(installWebApis()).toEqual([]);
	});
});

describe("@c9up/orbit/hermes", () => {
	it("builds console, performance and window on the host's primitives", async () => {
		const lines: Array<[number, string]> = [];
		const values: unknown[][] = [];
		hide("console", "performance", "window", "self", "navigator");
		Reflect.set(
			globalThis,
			"__jshostLog",
			(level: number, text: string, ...logged: unknown[]) => {
				lines.push([level, text]);
				values.push(logged);
			},
		);
		Reflect.set(globalThis, "__jshostNow", () => 12.5);
		let tracker:
			| {
					onUnhandled(id: number, e: unknown): void;
					onHandled(id: number): void;
			  }
			| undefined;
		Reflect.set(globalThis, "HermesInternal", {
			enablePromiseRejectionTracker: (options: typeof tracker) => {
				tracker = options;
			},
		});
		saved.set("__jshostLog", undefined);
		saved.set("__jshostNow", undefined);
		saved.set("HermesInternal", undefined);
		await import("../../src/hermes.js");
		const c = globalThis.console;
		c.debug("d");
		// The values themselves reach the host too, for DevTools' console.
		const point = { k: 1 };
		c.warn("p", point);
		expect(values.at(-1)).toEqual(["p", point]);
		expect(values.at(-1)?.[1]).toBe(point);
		lines.pop();
		values.pop();
		c.log(
			"a %s b %d c %i %f %o %j %c 100%% %x",
			"S",
			"4.5",
			"7.9",
			"1.5",
			{ k: 1 },
			[1],
			"color",
			"rest",
		);
		c.info({
			a: [1, "s", { deep: { deeper: { deepest: { gone: 1 } } } }],
			m: new Map([[1, 2]]),
			s: new Set([3]),
		});
		c.warn(new Error("w"));
		c.error(
			"e",
			null,
			undefined,
			5n,
			Symbol("y"),
			() => 1,
			function named() {},
		);
		const cyclic: Record<string, unknown> = {};
		cyclic.self = cyclic;
		c.log(
			cyclic,
			new (class Point {
				x = 1;
			})(),
		);
		c.log("%s", "only");
		c.log("%s %s", "one");
		c.log();
		c.assert(true, "no");
		c.assert(false, "yes %d", 1);
		c.assert(false);
		c.count();
		c.count();
		c.countReset();
		c.count("x");
		c.time("t");
		c.timeLog("t", "mid");
		c.timeEnd("t");
		c.timeLog("t");
		c.group("g");
		c.log("inside");
		c.groupCollapsed();
		c.groupEnd();
		c.groupEnd();
		c.log("outside");
		c.dir({ d: 1 });
		c.table([1]);
		c.trace("here");
		const text = lines.map(([l, t]) => `${l} ${t}`);
		expect(text.slice(0, 2)).toEqual([
			"0 d",
			"1 a S b 4.5 c 7 1.5 {k: 1} [1]  100% %x rest",
		]);
		expect(text[2]).toBe(
			'1 {a: [1, "s", {deep: {deeper: [Object]}}], m: Map(1) {1 => 2}, s: Set(1) {3}}',
		);
		expect(text[3]).toMatch(/^2 Error: w/);
		expect(text[4]).toBe(
			"3 e null undefined 5n Symbol(y) [Function (anonymous)] [Function named]",
		);
		expect(text[5]).toBe("1 {self: [Circular]} Point {x: 1}");
		expect(text.slice(6, 9)).toEqual(["1 only", "1 one %s", "1 "]);
		expect(text.slice(9, 14)).toEqual([
			"3 Assertion failed: yes 1",
			"3 Assertion failed",
			"1 default: 1",
			"1 default: 2",
			"1 x: 1",
		]);
		expect(text[14]).toBe("1 t: 0.000 ms mid");
		expect(text[16]).toBe("2 Timer 't' does not exist");
		expect(text.slice(17, 20)).toEqual(["1 g", "1   inside", "1 outside"]);
		expect(text.slice(20, 22)).toEqual(["1 {d: 1}", "1 [1]"]);
		expect(text[22]).toMatch(/^0 Trace: here\n/);
		tracker?.onHandled(1);
		tracker?.onUnhandled(1, new Error("lost"));
		expect(lines.at(-1)?.[0]).toBe(3);
		expect(lines.at(-1)?.[1]).toMatch(/^Uncaught \(in promise\) Error: lost/);
		expect(performance.now()).toBe(12.5);
		expect(Reflect.get(globalThis, "window")).toBe(globalThis);
		expect(Reflect.get(globalThis, "self")).toBe(globalThis);
		const nav = Reflect.get(globalThis, "navigator") as unknown as {
			language: string;
			languages: string[];
		};
		expect(nav.language).toBe(
			new Intl.DateTimeFormat().resolvedOptions().locale,
		);
		expect(nav.languages).toEqual([nav.language]);
	});
});
