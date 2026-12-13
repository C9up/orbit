/// <reference types="node" />
/**
 * orbit's web classes against Node's own (which follow the same standards):
 * the same inputs must give the same outputs.
 */
import { afterEach, describe, expect, it, vi } from "vitest";
import {
	StandardAbortController,
	StandardAbortSignal,
} from "../../src/web/abort.js";
import {
	atob,
	base64ToBytes,
	btoa,
	bytesToBase64,
} from "../../src/web/base64.js";
import { StandardBlob, StandardFile } from "../../src/web/blob.js";
import { dataBytes, dataText, extractBody } from "../../src/web/body.js";
import {
	domException,
	StandardDOMException,
} from "../../src/web/domException.js";
import {
	StandardCloseEvent,
	StandardCustomEvent,
	StandardEvent,
	StandardEventTarget,
	StandardMessageEvent,
	StandardProgressEvent,
} from "../../src/web/events.js";
import { StandardFormData } from "../../src/web/formData.js";
import { StandardHeaders } from "../../src/web/headers.js";
import { StandardURLSearchParams } from "../../src/web/searchParams.js";
import { structuredClone } from "../../src/web/structuredClone.js";
import { StandardXMLHttpRequest } from "../../src/web/xhr.js";

/** What `run` throws, or undefined. */
function thrown(run: () => void): unknown {
	try {
		run();
	} catch (error) {
		return error;
	}
	return undefined;
}

const QUERIES = [
	"",
	"?a=1&b=2",
	"a=1&a=2&b",
	"a=%20b+c&%C3%A9=%E2%9C%93",
	"&&x=&=y&z",
	"a=%zz&b=%2",
	"q=1+1%3D2&r=a%26b",
	"é=✓ 😀",
];

describe("URLSearchParams", () => {
	it("parses and serializes as Node does", () => {
		for (const query of QUERIES) {
			const ours = new StandardURLSearchParams(query);
			const node = new URLSearchParams(query);
			expect([...ours], query).toEqual([...node]);
			expect(ours.toString(), query).toBe(node.toString());
			expect(ours.size).toBe(node.size);
		}
	});

	it("takes records, pairs and another instance", () => {
		const init = { a: "1", "b c": "é&" };
		expect(String(new StandardURLSearchParams(init))).toBe(
			String(new URLSearchParams(init)),
		);
		const pairs: [string, string][] = [
			["x", "1"],
			["x", "2"],
		];
		expect(String(new StandardURLSearchParams(pairs))).toBe("x=1&x=2");
		const copy = new StandardURLSearchParams(
			new StandardURLSearchParams("k=v"),
		);
		expect(copy.get("k")).toBe("v");
		expect(() => new StandardURLSearchParams([["only-one"]] as never)).toThrow(
			TypeError,
		);
	});

	it("reads and changes entries as Node does", () => {
		const ours = new StandardURLSearchParams("b=2&a=1&b=3&c=");
		const node = new URLSearchParams("b=2&a=1&b=3&c=");
		for (const p of [ours, node]) {
			p.append("d", "4");
			p.set("b", "9");
			p.delete("c");
			p.sort();
		}
		expect([...ours]).toEqual([...node]);
		expect(ours.get("missing")).toBeNull();
		expect(ours.getAll("b")).toEqual(["9"]);
		expect(ours.has("a")).toBe(true);
		expect(ours.has("a", "2")).toBe(false);
		ours.append("a", "2");
		ours.delete("a", "1");
		expect(ours.getAll("a")).toEqual(["2"]);
		expect([...ours.keys()]).toEqual([...ours.entries()].map(([k]) => k));
		expect([...ours.values()]).toEqual([...ours.entries()].map(([, v]) => v));
		const seen: string[] = [];
		ours.forEach((v, k) => {
			seen.push(`${k}=${v}`);
		});
		expect(seen.join("&")).toBe(ours.toString());
	});

	it("tells its owner each change", () => {
		const changes: string[] = [];
		const p = new StandardURLSearchParams("a=1", () =>
			changes.push(p.toString()),
		);
		p.append("b", "2");
		p.set("a", "3");
		p.delete("b");
		p.sort();
		StandardURLSearchParams.reset(p, "z=1");
		expect(changes).toEqual(["a=1&b=2", "a=3&b=2", "a=3", "a=3"]);
		expect(p.get("z")).toBe("1");
	});
});

describe("Headers", () => {
	it("names the header of a refused value, not the value (it may be a token)", () => {
		const headers = new StandardHeaders();
		const set = thrown(() => headers.set("Authorization", "Bearer s3cret\nx"));
		expect(set).toBeInstanceOf(TypeError);
		expect(String(set)).toContain("'authorization'");
		expect(String(set)).not.toContain("s3cret");
		const appended = thrown(() => headers.append("Cookie", "id=s3cret\0"));
		expect(String(appended)).toContain("'cookie'");
		expect(String(appended)).not.toContain("s3cret");
	});

	it("joins, lowercases and sorts as Node does", () => {
		const init: [string, string][] = [
			["X-B", "1"],
			["x-a", "  2 "],
			["X-B", "3"],
			["Set-Cookie", "a=1"],
			["set-cookie", "b=2"],
		];
		const ours = new StandardHeaders(init);
		const node = new Headers(init);
		expect([...ours]).toEqual([...node]);
		expect(ours.get("x-b")).toBe(node.get("x-b"));
		expect(ours.getSetCookie()).toEqual(node.getSetCookie());
		ours.set("x-a", "z");
		node.set("x-a", "z");
		ours.delete("X-B");
		node.delete("X-B");
		expect([...ours]).toEqual([...node]);
		expect(ours.has("X-A")).toBe(true);
		expect([...ours.keys()]).toEqual([...node.keys()]);
		expect([...ours.values()]).toEqual([...node.values()]);
		const each: string[] = [];
		ours.forEach((v, k) => {
			each.push(`${k}:${v}`);
		});
		expect(each).toHaveLength([...ours].length);
	});

	it("copies another Headers and refuses what Node refuses", () => {
		const copy = new StandardHeaders(new StandardHeaders({ a: "1" }));
		expect(copy.get("a")).toBe("1");
		expect(() => new StandardHeaders([["a"]] as never)).toThrow(TypeError);
		expect(() => new StandardHeaders(5 as never)).toThrow(TypeError);
		expect(() => copy.set("a b", "1")).toThrow(TypeError);
		expect(() => copy.set("a", "x\ny")).toThrow(TypeError);
		expect(copy.get("none")).toBeNull();
	});
});

describe("FormData", () => {
	it("keeps entries in order, as Node does", async () => {
		const ours = new StandardFormData();
		const node = new FormData();
		for (const f of [ours, node]) {
			f.append("a", "1");
			f.append("a", "2");
			f.append("b", "3");
			f.set("a", "9");
			f.delete("b");
		}
		expect([...ours.entries()]).toEqual([...node.entries()]);
		expect(ours.get("a")).toBe("9");
		expect(ours.getAll("a")).toEqual(["9"]);
		expect(ours.has("b")).toBe(false);
		expect(ours.get("zz")).toBeNull();
		ours.append("f", new StandardBlob(["xy"], { type: "text/plain" }));
		const file = ours.get("f") as StandardFile;
		expect(file).toBeInstanceOf(StandardFile);
		expect(file.name).toBe("blob");
		expect(await file.text()).toBe("xy");
		ours.set("g", new StandardBlob(["z"]), "named.txt");
		expect((ours.get("g") as StandardFile).name).toBe("named.txt");
		ours.append("photo", {
			uri: "file:///x.jpg",
			name: "x.jpg",
			type: "image/jpeg",
		} as never);
		expect(ours.get("photo")).toEqual({
			uri: "file:///x.jpg",
			name: "x.jpg",
			type: "image/jpeg",
		});
		expect([...ours.keys()]).toEqual(["a", "f", "g", "photo"]);
		expect([...ours.values()]).toHaveLength(4);
		const names: string[] = [];
		ours.forEach((_v, k) => {
			names.push(k);
		});
		expect(names).toEqual(["a", "f", "g", "photo"]);
		expect([...ours]).toHaveLength(4);
		expect(() => new StandardFormData({} as never)).toThrow(TypeError);
	});

	it("crosses to the native side as parts", () => {
		const form = new StandardFormData();
		form.append("t", "é");
		form.append("b", new StandardBlob([new Uint8Array([1, 2])]), "b.bin");
		form.append("u", { uri: "content://x" } as never);
		const { form: parts, data, type } = extractBody(form);
		expect(data).toBeNull();
		expect(type).toBeNull();
		expect(parts).toEqual([
			{ name: "t", value: "é" },
			{
				name: "b",
				filename: "b.bin",
				type: "application/octet-stream",
				base64: "AQI=",
			},
			{
				name: "u",
				filename: "file",
				type: "application/octet-stream",
				uri: "content://x",
			},
		]);
	});
});

describe("bodies", () => {
	it("extracts every kind of body", () => {
		expect(extractBody(undefined)).toEqual({
			data: null,
			form: null,
			type: null,
		});
		expect(extractBody("x").type).toBe("text/plain;charset=UTF-8");
		expect(extractBody(new StandardURLSearchParams("a=1")).data).toEqual({
			text: "a=1",
		});
		expect(extractBody(new URLSearchParams("a=1")).type).toContain(
			"urlencoded",
		);
		expect(extractBody(new StandardBlob(["x"], { type: "a/b" })).type).toBe(
			"a/b",
		);
		expect(extractBody(new StandardBlob(["x"])).type).toBeNull();
		expect(extractBody(new Uint8Array([1, 2]).buffer).data).toEqual({
			bytes: new Uint8Array([1, 2]),
		});
		const view = new Uint8Array([9, 8, 7]).subarray(1);
		expect(extractBody(view).data).toEqual({ bytes: new Uint8Array([8, 7]) });
		expect(extractBody(42).data).toEqual({ text: "42" });
	});

	it("reads text and bytes either way", () => {
		expect(dataText(null)).toBe("");
		expect(dataText({ bytes: new Uint8Array([0xef, 0xbb, 0xbf, 0x61]) })).toBe(
			"a",
		);
		expect(dataText({ text: "﻿b" })).toBe("b");
		expect([...dataBytes({ text: "é" })]).toEqual([0xc3, 0xa9]);
		expect(dataBytes(null)).toHaveLength(0);
	});
});

describe("base64", () => {
	it("encodes and decodes as Node does", () => {
		for (let n = 0; n < 8; n++) {
			const bytes = new Uint8Array(n).map((_, i) => i * 37 + 200);
			const b64 = Buffer.from(bytes).toString("base64");
			expect(bytesToBase64(bytes)).toBe(b64);
			expect([...(base64ToBytes(b64) ?? [])]).toEqual([...bytes]);
		}
		expect(base64ToBytes("aGk")).toEqual(new Uint8Array([104, 105]));
		expect(base64ToBytes(" aG\nk= ")).toEqual(new Uint8Array([104, 105]));
		expect(base64ToBytes("a")).toBeNull();
		expect(base64ToBytes("a$==")).toBeNull();
		expect(btoa("ÿ")).toBe(globalThis.btoa("ÿ"));
		expect(atob("/w==")).toBe("ÿ");
		expect(() => (btoa as () => string)()).toThrow(TypeError);
		expect(() => (atob as () => string)()).toThrow(TypeError);
	});
});

describe("Blob and File", () => {
	it("slices and reads as Node does", async () => {
		const parts = ["héllo", new Uint8Array([1, 2]), new StandardBlob(["!"])];
		const ours = new StandardBlob(parts as never);
		const node = new Blob(["héllo", new Uint8Array([1, 2]), "!"]);
		expect(ours.size).toBe(node.size);
		for (const [a, b] of [[0, 3], [-3], [2, -1], [10, 2]] as [
			number,
			number?,
		][]) {
			expect([...(await ours.slice(a, b).bytes())]).toEqual([
				...new Uint8Array(await node.slice(a, b).arrayBuffer()),
			]);
		}
		expect(new Uint8Array(await ours.arrayBuffer())).toHaveLength(9);
		expect(new StandardBlob([], { type: "Bad\u0001" }).type).toBe("");
		const file = new StandardFile(["a"], "f.txt", { lastModified: 5 });
		expect([file.name, file.lastModified, file.size]).toEqual(["f.txt", 5, 1]);
		expect(new StandardFile([], "x").lastModified).toBeGreaterThan(0);
		expect(
			() => new (StandardFile as unknown as new (p: unknown[]) => unknown)([]),
		).toThrow(TypeError);
		expect(Object.prototype.toString.call(ours)).toBe("[object Blob]");
	});
});

describe("events", () => {
	it("dispatches with options as Node does", () => {
		const log: string[] = [];
		for (const [Target, Ev] of [
			[StandardEventTarget, StandardEvent],
			[EventTarget, Event],
		] as unknown as Array<[typeof EventTarget, typeof Event]>) {
			const t = new Target();
			const controller = new AbortController();
			const listener = { handleEvent: () => log.push(`${Target.name}:object`) };
			t.addEventListener("x", listener);
			t.addEventListener("x", listener);
			t.addEventListener("x", () => log.push(`${Target.name}:signal`), {
				signal: controller.signal,
			});
			t.addEventListener(
				"x",
				(e) => {
					e.preventDefault();
					log.push(`${Target.name}:passive ${e.defaultPrevented}`);
				},
				{ passive: true },
			);
			t.addEventListener("x", null);
			const removed = () => log.push("never");
			t.addEventListener("x", removed);
			t.removeEventListener("x", removed);
			const event = new Ev("x", { cancelable: true });
			expect(t.dispatchEvent(event)).toBe(true);
			controller.abort();
			t.dispatchEvent(new Ev("x"));
		}
		const ours = log
			.filter((l) => l.startsWith("Standard"))
			.map((l) => l.replace("StandardEventTarget:", ""));
		const node = log
			.filter((l) => l.startsWith("EventTarget"))
			.map((l) => l.replace("EventTarget:", ""));
		expect(ours).toEqual(node);
	});

	it("cancels, stops and reports a throwing listener", () => {
		const t = new StandardEventTarget();
		const error = vi.spyOn(console, "error").mockImplementation(() => {});
		t.addEventListener("x", () => {
			throw new Error("boom");
		});
		t.addEventListener("x", (e) => e.preventDefault());
		const event = new StandardEvent("x", {
			cancelable: true,
			bubbles: true,
			composed: true,
		});
		expect(t.dispatchEvent(event)).toBe(false);
		expect(event.defaultPrevented).toBe(true);
		expect(event.returnValue).toBe(false);
		expect(event.composedPath()).toEqual([]);
		expect(error).toHaveBeenCalledWith("Uncaught", expect.any(Error));
		expect(() => new (StandardEvent as unknown as new () => unknown)()).toThrow(
			TypeError,
		);
		event.stopPropagation();
		event.cancelBubble = true;
		const notCancelable = new StandardEvent("y");
		notCancelable.preventDefault();
		expect(notCancelable.defaultPrevented).toBe(false);
		expect(StandardEvent.NONE).toBe(0);
		error.mockRestore();
	});

	it("builds the specific events", () => {
		expect(new StandardCustomEvent("c", { detail: 4 }).detail).toBe(4);
		const m = new StandardMessageEvent("message", {
			data: "d",
			origin: "o",
			lastEventId: "1",
		});
		expect([m.data, m.origin, m.lastEventId, m.source, m.ports]).toEqual([
			"d",
			"o",
			"1",
			null,
			[],
		]);
		const c = new StandardCloseEvent("close", {
			code: 1000,
			reason: "r",
			wasClean: true,
		});
		expect([c.code, c.reason, c.wasClean]).toEqual([1000, "r", true]);
		const p = new StandardProgressEvent("progress", {
			lengthComputable: true,
			loaded: 1,
			total: 2,
		});
		expect([p.lengthComputable, p.loaded, p.total]).toEqual([true, 1, 2]);
		expect(new StandardCloseEvent("close").code).toBe(0);
	});
});

describe("AbortSignal", () => {
	it("aborts once, and any() follows the first", () => {
		const a = new StandardAbortController();
		const b = new StandardAbortController();
		const any = StandardAbortSignal.any([a.signal, b.signal]);
		let fired = 0;
		a.signal.onabort = () => fired++;
		b.abort("why");
		a.abort();
		a.abort();
		expect(fired).toBe(1);
		expect(any.reason).toBe("why");
		expect(StandardAbortSignal.any([StandardAbortSignal.abort(1)]).reason).toBe(
			1,
		);
		expect(
			() => new (StandardAbortSignal as unknown as new () => unknown)(),
		).toThrow(TypeError);
	});
});

describe("XMLHttpRequest", () => {
	it("refuses at open a method that is not a token, and those fetch refuses", () => {
		const url = "https://app.example/";
		const xhr = new StandardXMLHttpRequest();
		expect(
			thrown(() => xhr.open("GET / HTTP/1.1\r\nHost: evil\r\nX: y", url)),
		).toMatchObject({ name: "SyntaxError" });
		for (const method of ["CONNECT", "trace", "Track"]) {
			expect(thrown(() => xhr.open(method, url))).toMatchObject({
				name: "SecurityError",
			});
		}
		expect(xhr.readyState).toBe(0);
		xhr.open("propfind", url);
		expect(xhr.readyState).toBe(1);
	});
});

describe("DOMException", () => {
	it("has the legacy code and name of Node's", () => {
		for (const name of [
			"AbortError",
			"TimeoutError",
			"SyntaxError",
			"InvalidStateError",
			"Custom",
		]) {
			const ours = new StandardDOMException("m", name);
			const node = new DOMException("m", name);
			expect([ours.name, ours.message, ours.code]).toEqual([
				node.name,
				node.message,
				node.code,
			]);
		}
		expect(new StandardDOMException().name).toBe("Error");
		expect(domException("m", "AbortError").name).toBe("AbortError");
	});
});

function sparse(): number[] {
	const a = [1];
	a[2] = 3;
	return a;
}

describe("structuredClone", () => {
	it("copies what Node copies", () => {
		const value = {
			n: Object(1),
			s: Object("s"),
			b: Object(true),
			big: 10n,
			nested: sparse(),
			error: Object.assign(new RangeError("r"), { cause: "c" }),
			view: new DataView(new ArrayBuffer(4), 1, 2),
			f32: new Float32Array([1.5]),
			blob: new StandardBlob(["x"]),
			proto: Object.create(null),
		};
		const copy = structuredClone(value);
		expect(copy.error).toBeInstanceOf(RangeError);
		expect(copy.error.cause).toBe("c");
		expect(copy.view.byteOffset).toBe(1);
		expect([...copy.f32]).toEqual([1.5]);
		expect(copy.blob).toBeInstanceOf(StandardBlob);
		expect(copy.blob).not.toBe(value.blob);
		expect(1 in copy.nested).toBe(false);
		expect(copy.n.valueOf()).toBe(1);
		expect(() => structuredClone(Symbol("s"))).toThrow();
		expect(() => structuredClone(new WeakMap())).toThrow();
		expect(() => (structuredClone as () => unknown)()).toThrow(TypeError);
		class Point {
			x = 1;
		}
		const p = structuredClone(new Point());
		expect(p).toEqual({ x: 1 });
		expect(p).not.toBeInstanceOf(Point);
	});

	it("keeps an own __proto__ key a key, not the clone's prototype", () => {
		const input = JSON.parse('{"a":1,"__proto__":{"isAdmin":true}}');
		const copy = structuredClone(input) as Record<string, unknown>;
		expect(Object.getPrototypeOf(copy)).toBe(Object.prototype);
		expect(copy.isAdmin).toBeUndefined();
		expect(Object.keys(copy)).toEqual(["a", "__proto__"]);
	});

	it("keeps an array's own __proto__ key a key, as Node does", () => {
		const input = [1];
		Object.defineProperty(input, "__proto__", {
			value: { isAdmin: true },
			enumerable: true,
			writable: true,
			configurable: true,
		});
		for (const copy of [
			structuredClone(input),
			globalThis.structuredClone(input),
		]) {
			expect(Object.getPrototypeOf(copy)).toBe(Array.prototype);
			expect(Reflect.get(copy, "isAdmin")).toBeUndefined();
			expect(Object.keys(copy)).toEqual(["0", "__proto__"]);
		}
	});

	it("clones an error named after an Object.prototype key as a plain Error", () => {
		for (const name of ["constructor", "__proto__", "toString"]) {
			const error = new Error("m");
			error.name = name;
			const copy = structuredClone(error);
			expect(copy).toBeInstanceOf(Error);
			expect(copy.message).toBe("m");
		}
	});
});

afterEach(() => {
	vi.restoreAllMocks();
});
