/**
 * The web API conformance suite: the same checks run in Chromium (its own
 * APIs), in Node (orbit's, over a JS stand-in for the native module) and on
 * the phone (orbit's, over OrbitWeb in Kotlin). It reaches everything through
 * `globalThis`, so it runs wherever the APIs are installed. `base` is the
 * conformance server (tests/web/server.mjs), e.g. "http://127.0.0.1:8765".
 */

export interface Result {
	name: string;
	ok: boolean;
	error?: string;
	skipped?: boolean;
}

class Failure extends Error {}

function eq(actual: unknown, expected: unknown, what = "value"): void {
	const a = JSON.stringify(actual);
	const e = JSON.stringify(expected);
	if (a !== e) throw new Failure(`${what}: expected ${e}, got ${a}`);
}

function ok(condition: unknown, what: string): void {
	if (!condition) throw new Failure(what);
}

async function rejects(
	promise: Promise<unknown>,
	check: (error: unknown) => void,
): Promise<void> {
	try {
		await promise;
	} catch (error) {
		check(error);
		return;
	}
	throw new Failure("expected a rejection");
}

function throws(fn: () => unknown, name: string): void {
	try {
		fn();
	} catch (error) {
		eq((error as Error).name, name, "error name");
		return;
	}
	throw new Failure(`expected ${name} to be thrown`);
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

function withTimeout<T>(
	promise: Promise<T>,
	ms: number,
	what: string,
): Promise<T> {
	return new Promise((resolve, reject) => {
		const timer = setTimeout(
			() => reject(new Failure(`${what} timed out`)),
			ms,
		);
		promise.then(
			(v) => {
				clearTimeout(timer);
				resolve(v);
			},
			(e) => {
				clearTimeout(timer);
				reject(e);
			},
		);
	});
}

type Test = [name: string, run: () => Promise<void> | void, needs?: string];

function xhr(
	method: string,
	url: string,
	setup?: (x: XMLHttpRequest) => void,
	body?: unknown,
): Promise<{ x: XMLHttpRequest; events: string[]; states: number[] }> {
	return new Promise((resolve) => {
		const x = new XMLHttpRequest();
		const events: string[] = [];
		const states: number[] = [];
		x.onreadystatechange = () => states.push(x.readyState);
		for (const type of [
			"loadstart",
			"progress",
			"load",
			"error",
			"abort",
			"timeout",
			"loadend",
		]) {
			x.addEventListener(type, () => {
				if (events.at(-1) !== type || type !== "progress") events.push(type);
				if (type === "loadend") resolve({ x, events, states });
			});
		}
		x.open(method, url);
		setup?.(x);
		x.send(body as XMLHttpRequestBodyInit);
	});
}

/** The data and last event id of the first `count` messages of an event stream, closed after. */
function messages(
	url: string,
	count: number,
	setup?: (source: EventSource) => void,
): Promise<string[][]> {
	const source = new EventSource(url);
	setup?.(source);
	const seen: string[][] = [];
	return withTimeout(
		new Promise<string[][]>((resolve) => {
			source.addEventListener("message", (event) => {
				seen.push([event.data, event.lastEventId]);
				if (seen.length === count) resolve(seen);
			});
		}),
		5000,
		"event stream",
	).finally(() => source.close());
}

function socket(url: string, protocols?: string[]): Promise<WebSocket> {
	return withTimeout(
		new Promise((resolve, reject) => {
			const ws = new WebSocket(url, protocols);
			ws.onopen = () => resolve(ws);
			ws.onerror = () => reject(new Failure("socket error"));
		}),
		5000,
		"socket open",
	);
}

function next(ws: WebSocket, type: "message" | "close"): Promise<Event> {
	return withTimeout(
		new Promise((resolve) =>
			ws.addEventListener(type, resolve, { once: true }),
		),
		5000,
		type,
	);
}

export function tests(base: string): Test[] {
	const ws = base.replace(/^http/, "ws");
	return [
		[
			"timers and promises run in the browser's order",
			async () => {
				const log: string[] = [];
				setTimeout(() => log.push("t1"), 0);
				setTimeout(() => {
					log.push("t2");
					Promise.resolve().then(() => log.push("p2"));
				}, 0);
				setTimeout(() => log.push("t3"), 0);
				Promise.resolve().then(() => log.push("p1"));
				queueMicrotask(() => log.push("m1"));
				log.push("s");
				await sleep(30);
				eq(log, ["s", "p1", "m1", "t1", "t2", "p2", "t3"]);
			},
		],
		[
			"timers fire by delay, then by order, and clear",
			async () => {
				const log: number[] = [];
				setTimeout(() => log.push(30), 30);
				setTimeout(() => log.push(10), 10);
				const id = setTimeout(() => log.push(-1), 5);
				clearTimeout(id);
				let n = 0;
				const iv = setInterval(() => {
					n++;
					if (n === 3) clearInterval(iv);
				}, 5);
				await sleep(80);
				eq(log, [10, 30]);
				eq(n, 3, "interval runs");
			},
		],
		[
			"requestAnimationFrame gives increasing frame times",
			async () => {
				const times: number[] = [];
				await withTimeout(
					new Promise<void>((resolve) => {
						const tick = (t: number) => {
							times.push(t);
							if (times.length < 3) requestAnimationFrame(tick);
							else resolve();
						};
						requestAnimationFrame(tick);
					}),
					2000,
					"frames",
				);
				ok(
					Number(times[0]) < Number(times[1]) &&
						Number(times[1]) < Number(times[2]),
					`frame times ${times}`,
				);
				ok(
					Math.abs(Number(times[2]) - performance.now()) < 200,
					"frame time in performance.now()'s clock",
				);
				let ran = false;
				const id = requestAnimationFrame(() => {
					ran = true;
				});
				cancelAnimationFrame(id);
				await sleep(60);
				ok(!ran, "cancelled frame ran");
			},
			"requestAnimationFrame",
		],
		[
			"TextEncoder and TextDecoder round-trip UTF-8",
			() => {
				const bytes = new TextEncoder().encode("é✓😀");
				eq(bytes.length, 9, "byte length");
				eq(new TextDecoder().decode(bytes), "é✓😀");
				eq(new TextDecoder().decode(new Uint8Array([0xff])), "�");
				throws(
					() =>
						new TextDecoder("utf-8", { fatal: true }).decode(
							new Uint8Array([0xff]),
						),
					"TypeError",
				);
			},
		],
		[
			"URL and URLSearchParams",
			() => {
				const url = new URL("../b?x=1#h", "https://a.example/p/q/r");
				eq(url.href, "https://a.example/p/b?x=1#h");
				url.searchParams.append("y", "a b");
				eq(url.search, "?x=1&y=a+b");
				const params = new URLSearchParams({ a: "1", b: "é" });
				eq(params.toString(), "a=1&b=%C3%A9");
				eq([...new URLSearchParams("a=1&a=2&b").getAll("a")], ["1", "2"]);
			},
		],
		[
			"btoa and atob",
			() => {
				eq(btoa("hello"), "aGVsbG8=");
				eq(atob("aGVsbG8="), "hello");
				throws(() => btoa("é✓"), "InvalidCharacterError");
				throws(() => atob("***"), "InvalidCharacterError");
			},
		],
		[
			"crypto.getRandomValues and randomUUID",
			() => {
				const a = crypto.getRandomValues(new Uint8Array(32));
				const b = crypto.getRandomValues(new Uint8Array(32));
				ok(
					a.some((v, i) => v !== b[i]),
					"two draws differ",
				);
				ok(
					/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(
						crypto.randomUUID(),
					),
					"uuid v4",
				);
				throws(
					() => crypto.getRandomValues(new Uint8Array(65537)),
					"QuotaExceededError",
				);
			},
		],
		[
			"structuredClone keeps types, shared references and cycles",
			() => {
				const shared = { n: 1 };
				const source: Record<string, unknown> = {
					date: new Date(5),
					map: new Map([["k", shared]]),
					set: new Set([1, 2]),
					bytes: new Uint8Array([1, 2, 3]),
					re: /a+/gi,
					list: [shared, shared],
				};
				source.self = source;
				const copy = structuredClone(source);
				ok(copy !== source, "a new object");
				ok(copy.self === copy, "cycle kept");
				ok((copy.date as Date).getTime() === 5, "date");
				const list = copy.list as unknown[];
				ok(list[0] === list[1], "shared reference kept");
				ok(list[0] !== shared, "deep copy");
				eq([...(copy.bytes as Uint8Array)], [1, 2, 3]);
				eq((copy.re as RegExp).flags, "gi");
				throws(() => structuredClone({ f() {} }), "DataCloneError");
			},
		],
		[
			"EventTarget, Event and AbortController",
			() => {
				const target = new EventTarget();
				const log: string[] = [];
				target.addEventListener("x", () => log.push("a"));
				target.addEventListener("x", () => log.push("once"), { once: true });
				target.addEventListener("x", (e) => {
					log.push("c");
					e.stopImmediatePropagation();
				});
				target.addEventListener("x", () => log.push("never"));
				target.dispatchEvent(new Event("x"));
				target.dispatchEvent(new Event("x"));
				eq(log, ["a", "once", "c", "a", "c"]);
				const controller = new AbortController();
				let reason: unknown;
				controller.signal.addEventListener("abort", () => {
					reason = controller.signal.reason;
				});
				controller.abort();
				eq((reason as Error).name, "AbortError");
				throws(() => controller.signal.throwIfAborted(), "AbortError");
			},
		],
		[
			"AbortSignal.timeout and AbortSignal.any",
			async () => {
				const signal = AbortSignal.timeout(20);
				const any = AbortSignal.any([new AbortController().signal, signal]);
				await sleep(60);
				ok(signal.aborted && any.aborted, "aborted");
				eq((any.reason as Error).name, "TimeoutError");
			},
		],
		[
			"Blob, File and Headers",
			async () => {
				const blob = new Blob(["ab", new Uint8Array([99])], {
					type: "Text/Plain",
				});
				eq(blob.size, 3);
				eq(blob.type, "text/plain");
				eq(await blob.slice(1).text(), "bc");
				const file = new File(["x"], "a.txt", { type: "text/plain" });
				eq(file.name, "a.txt");
				const headers = new Headers({ "X-A": "1" });
				headers.append("x-a", "2");
				headers.append("set-cookie", "a=1");
				headers.append("set-cookie", "b=2");
				eq(headers.get("X-A"), "1, 2");
				eq(headers.getSetCookie(), ["a=1", "b=2"]);
				throws(() => headers.append("bad name", "v"), "TypeError");
			},
		],
		[
			"Response and Request without the network",
			async () => {
				const json = Response.json({ a: 1 }, { status: 201 });
				eq(json.status, 201);
				eq(json.headers.get("content-type"), "application/json");
				eq(await json.json(), { a: 1 });
				ok(json.bodyUsed, "body used");
				await rejects(json.text(), (e) => eq((e as Error).name, "TypeError"));
				const redirect = Response.redirect("https://a.example/x", 301);
				eq(redirect.headers.get("location"), "https://a.example/x");
				const request = new Request("https://a.example/", {
					method: "post",
					body: "x",
				});
				eq(request.method, "POST");
				eq(await request.clone().text(), "x");
				throws(
					() => new Request("https://a.example/", { method: "GET", body: "x" }),
					"TypeError",
				);
			},
		],
		[
			"fetch: JSON body, headers, status",
			async () => {
				const response = await fetch(`${base}/echo?q=1`, {
					method: "POST",
					headers: { "x-test": "yes" },
					body: JSON.stringify({ a: 1 }),
				});
				eq(response.status, 200);
				ok(response.ok, "ok");
				eq(response.headers.get("x-custom"), "one");
				const echo = (await response.json()) as {
					method: string;
					query: string;
					headers: Record<string, string>;
					body: string;
				};
				eq(echo.method, "POST");
				eq(echo.query, "?q=1");
				eq(echo.headers["x-test"], "yes");
				eq(echo.headers["content-type"], "text/plain;charset=UTF-8");
				eq(echo.body, '{"a":1}');
			},
		],
		[
			"fetch: UTF-8 text, binary bytes, 404, redirect",
			async () => {
				eq(await (await fetch(`${base}/text`)).text(), "héllo ✓ 😀");
				const bytes = new Uint8Array(
					await (await fetch(`${base}/bytes?n=300`)).arrayBuffer(),
				);
				eq(bytes.length, 300);
				eq([bytes[0], bytes[255], bytes[256], bytes[299]], [0, 255, 0, 43]);
				const missing = await fetch(`${base}/status/404`);
				eq(
					[missing.status, missing.ok, missing.statusText],
					[404, false, "Not Found"],
				);
				const moved = await fetch(`${base}/redirect`);
				ok(moved.redirected, "redirected");
				ok(moved.url.endsWith("/echo?from=redirect"), `url ${moved.url}`);
				const empty = await fetch(`${base}/status/204`);
				eq(await empty.text(), "");
			},
		],
		[
			"fetch: URLSearchParams, FormData and Blob bodies",
			async () => {
				const form = await (
					await fetch(`${base}/echo`, {
						method: "POST",
						body: new URLSearchParams({ a: "1 2" }),
					})
				).json();
				eq((form as { body: string }).body, "a=1+2");
				eq(
					(form as { headers: Record<string, string> }).headers["content-type"],
					"application/x-www-form-urlencoded;charset=UTF-8",
				);
				const data = new FormData();
				data.append("name", "é");
				data.append("file", new Blob(["abc"], { type: "text/plain" }), "a.txt");
				const upload = (await (
					await fetch(`${base}/upload`, { method: "POST", body: data })
				).json()) as {
					type: string;
					parts: Array<{
						name: string;
						filename?: string;
						type?: string;
						value: string;
					}>;
				};
				eq(upload.type, "multipart/form-data");
				eq(
					upload.parts.map((p) => [p.name, p.filename ?? null, p.value]),
					[
						["name", null, "é"],
						["file", "a.txt", "abc"],
					],
				);
				eq(upload.parts[1]?.type, "text/plain");
				const blob = (await (
					await fetch(`${base}/echo`, {
						method: "PUT",
						body: new Blob([new Uint8Array([1, 2, 3])]),
					})
				).json()) as { bytes: number };
				eq(blob.bytes, 3);
			},
		],
		[
			"fetch: abort and network failure",
			async () => {
				const controller = new AbortController();
				const pending = fetch(`${base}/slow?ms=3000`, {
					signal: controller.signal,
				});
				setTimeout(() => controller.abort(), 50);
				await rejects(pending, (e) => eq((e as Error).name, "AbortError"));
				await rejects(
					fetch(`${base}/slow`, {
						signal: AbortSignal.abort(new Error("why")),
					}),
					(e) => eq((e as Error).message, "why"),
				);
				await rejects(fetch("http://127.0.0.1:1/"), (e) =>
					eq((e as Error).name, "TypeError"),
				);
			},
		],
		[
			"fetch: cookies kept, and left out with credentials omit",
			async () => {
				await fetch(`${base}/set-cookie`, { credentials: "include" });
				eq(
					await (
						await fetch(`${base}/cookie`, { credentials: "include" })
					).text(),
					"orbit=1",
				);
				eq(
					await (await fetch(`${base}/cookie`, { credentials: "omit" })).text(),
					"",
				);
			},
		],
		[
			"XMLHttpRequest: text grows as it arrives",
			async () => {
				const seen: string[] = [];
				const { x, events, states } = await xhr(
					"GET",
					`${base}/stream`,
					(r) => {
						r.addEventListener("progress", () => seen.push(r.responseText));
					},
				);
				eq(x.status, 200);
				eq(x.responseText, "data: 1\n\ndata: 2\n\ndata: 3\n\n");
				ok(seen.length >= 2, `progress steps ${seen.length}`);
				ok(
					String(seen[0]).length < x.responseText.length,
					"partial text first",
				);
				eq(events[0], "loadstart");
				eq(events.slice(-2), ["load", "loadend"]);
				eq([states[0], states[1], states.at(-1)], [1, 2, 4]);
				ok(states.includes(3), "LOADING seen");
				eq(x.getResponseHeader("Content-Type"), "text/event-stream");
			},
		],
		[
			"EventSource: a lone CR ends a line, the last one before the end too",
			async () => {
				eq(await messages(`${base}/sse`, 2), [
					["complete", "42"],
					["after 42", "42"],
				]);
			},
			"EventSource",
		],
		[
			"EventSource: a listener's exception stops neither the other listeners nor the stream",
			async () => {
				const thrown = (source: EventSource) =>
					source.addEventListener("message", (event) => {
						if (event.data === "first") throw new Error("expected failure");
					});
				eq(await messages(`${base}/sse-listeners`, 3, thrown), [
					["first", ""],
					["second", ""],
					["third", ""],
				]);
			},
			"EventSource",
		],
		[
			"XMLHttpRequest: arraybuffer, json, POST body",
			async () => {
				const bin = await xhr("GET", `${base}/bytes?n=1000`, (r) => {
					r.responseType = "arraybuffer";
				});
				const bytes = new Uint8Array(bin.x.response as ArrayBuffer);
				eq([bytes.length, bytes[999]], [1000, 999 % 256]);
				const json = await xhr(
					"POST",
					`${base}/echo`,
					(r) => {
						r.responseType = "json";
						r.setRequestHeader("content-type", "application/json");
					},
					'{"b":2}',
				);
				eq((json.x.response as { body: string }).body, '{"b":2}');
				throws(() => json.x.responseText, "InvalidStateError");
			},
		],
		[
			"XMLHttpRequest: timeout, abort, error",
			async () => {
				const slow = await xhr("GET", `${base}/slow?ms=3000`, (r) => {
					r.timeout = 50;
				});
				eq(slow.events.slice(-2), ["timeout", "loadend"]);
				eq(slow.x.status, 0);
				const aborted = new Promise<string[]>((resolve) => {
					const r = new XMLHttpRequest();
					const events: string[] = [];
					for (const t of ["abort", "loadend", "load"])
						r.addEventListener(t, () => events.push(t));
					r.addEventListener("loadend", () => resolve(events));
					r.open("GET", `${base}/slow?ms=3000`);
					r.send();
					setTimeout(() => r.abort(), 30);
				});
				eq(await aborted, ["abort", "loadend"]);
				const failed = await xhr("GET", "http://127.0.0.1:1/");
				eq(failed.events.slice(-2), ["error", "loadend"]);
			},
		],
		[
			"WebSocket: text and binary echo, subprotocol, server close",
			async () => {
				const s = await socket(`${ws}/ws`, ["orbit.v1"]);
				eq(s.protocol, "orbit.v1");
				eq(s.readyState, WebSocket.OPEN);
				s.send("héllo");
				eq(((await next(s, "message")) as MessageEvent).data, "héllo");
				s.binaryType = "arraybuffer";
				s.send(new Uint8Array([1, 2, 250]));
				const data = ((await next(s, "message")) as MessageEvent)
					.data as ArrayBuffer;
				eq([...new Uint8Array(data)], [1, 2, 250]);
				s.send("close");
				const close = (await next(s, "close")) as CloseEvent;
				eq([close.code, close.reason, close.wasClean], [4001, "bye", true]);
				eq(s.readyState, WebSocket.CLOSED);
			},
		],
		[
			"WebSocket: client close and bad URLs",
			async () => {
				const s = await socket(`${ws}/ws`);
				s.close(1000, "done");
				eq(s.readyState, WebSocket.CLOSING);
				const close = (await next(s, "close")) as CloseEvent;
				eq([close.code, close.wasClean], [1000, true]);
				throws(() => new WebSocket("ftp://a.example/"), "SyntaxError");
				throws(() => s.close(1001), "InvalidAccessError");
				const refused = new WebSocket("ws://127.0.0.1:1/");
				const events: string[] = [];
				refused.onerror = () => events.push("error");
				await withTimeout(
					new Promise((r) => {
						refused.onclose = (e) => {
							events.push(`close ${(e as CloseEvent).code}`);
							r(null);
						};
					}),
					5000,
					"refused close",
				);
				eq(events, ["error", "close 1006"]);
			},
		],
	];
}

/** Runs every test in order; a test whose `needs` global is missing is skipped. */
export async function run(base: string, only?: RegExp): Promise<Result[]> {
	const results: Result[] = [];
	for (const [name, fn, needs] of tests(base)) {
		if (only !== undefined && !only.test(name)) continue;
		if (needs !== undefined && Reflect.get(globalThis, needs) === undefined) {
			results.push({ name, ok: true, skipped: true });
			continue;
		}
		try {
			await withTimeout(Promise.resolve().then(fn), 15000, name);
			results.push({ name, ok: true });
		} catch (error) {
			results.push({
				name,
				ok: false,
				error:
					error instanceof Error
						? `${error.name}: ${error.message}`
						: String(error),
			});
		}
	}
	return results;
}
