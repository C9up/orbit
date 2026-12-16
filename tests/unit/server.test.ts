import { afterEach, describe, expect, it, vi } from "vitest";
import { errors } from "../../src/index.js";
import { connectServer, ServerEventStream } from "../../src/server.js";

const SERVER = "https://app.example";

afterEach(() => {
	vi.unstubAllGlobals();
	vi.useRealTimers();
});

/** React Native's XMLHttpRequest as a stream reads it: the text grows as it arrives. */
class FakeXhr {
	static all: FakeXhr[] = [];
	readyState = 0;
	status = 0;
	responseText = "";
	withCredentials = false;
	onprogress: (() => void) | null = null;
	onreadystatechange: (() => void) | null = null;
	onerror: (() => void) | null = null;
	onload: (() => void) | null = null;
	url = "";
	aborted = false;
	readonly headers: Record<string, string> = {};
	#contentType = "text/event-stream";

	constructor() {
		FakeXhr.all.push(this);
	}
	open(_method: string, url: string): void {
		this.url = url;
		this.readyState = 1;
	}
	setRequestHeader(name: string, value: string): void {
		this.headers[name] = value;
	}
	getResponseHeader(name: string): string | null {
		return name === "content-type" ? this.#contentType : null;
	}
	send(): void {}
	abort(): void {
		this.aborted = true;
	}
	/** The server answers with headers. */
	answer(status = 200, contentType = "text/event-stream"): void {
		this.status = status;
		this.#contentType = contentType;
		this.readyState = 2;
		this.onreadystatechange?.();
	}
	/** More of the body arrives. */
	chunk(text: string): void {
		this.readyState = 3;
		this.responseText += text;
		this.onprogress?.();
	}
	/** The connection ends. */
	end(): void {
		this.readyState = 4;
		this.onload?.();
	}
}

function latest(): FakeXhr {
	const xhr = FakeXhr.all.at(-1);
	if (xhr === undefined) throw new Error("no request");
	return xhr;
}

function record(stream: ServerEventStream, ...types: string[]) {
	const seen: Array<[string, string | undefined]> = [];
	for (const type of types) {
		stream.addEventListener(type, (event) =>
			seen.push([event.type, event.data]),
		);
	}
	return seen;
}

describe("connectServer", () => {
	it("keeps to the server's origin, sends the cookie, and echoes the XSRF token on mutations only", async () => {
		const calls: Array<{ url: string; init: RequestInit }> = [];
		vi.stubGlobal(
			"fetch",
			vi.fn(async (url: string, init: RequestInit) => {
				calls.push({ url, init });
				return new Response(JSON.stringify({ ok: true }), {
					headers: { "set-cookie": "XSRF-TOKEN=ab.cd; Path=/" },
				});
			}),
		);
		const server = connectServer(SERVER);
		expect(server.url("/rpc")).toBe(`${SERVER}/rpc`);
		expect(() => server.url("https://evil.example/x")).toThrow(
			errors.E_ORBIT_FOREIGN_ORIGIN,
		);
		await expect(server.fetch("//evil.example/x")).rejects.toThrow(
			errors.E_ORBIT_FOREIGN_ORIGIN,
		);
		await expect(server.fetch("//evil.example/x")).rejects.toMatchObject({
			code: "E_ORBIT_FOREIGN_ORIGIN",
		});

		await server.fetch("/");
		expect(server.xsrf()).toBe("ab.cd");
		expect(calls[0]?.init.credentials).toBe("include");
		expect(new Headers(calls[0]?.init.headers).has("x-xsrf-token")).toBe(false);

		await expect(server.json("/rpc", { jsonrpc: "2.0" })).resolves.toEqual({
			ok: true,
		});
		const post = calls[1];
		expect(post?.url).toBe(`${SERVER}/rpc`);
		expect(new Headers(post?.init.headers).get("x-xsrf-token")).toBe("ab.cd");
		expect(post?.init.body).toBe('{"jsonrpc":"2.0"}');

		// An API token goes with every request, and with the event stream.
		server.authorize("jwt-1");
		await server.fetch("/me");
		expect(new Headers(calls[2]?.init.headers).get("authorization")).toBe(
			"Bearer jwt-1",
		);
		FakeXhr.all = [];
		vi.stubGlobal("XMLHttpRequest", FakeXhr);
		server.stream("/__relay/events");
		expect(latest().headers).toMatchObject({
			authorization: "Bearer jwt-1",
			"x-xsrf-token": "ab.cd",
		});
		server.authorize(null);
		await server.fetch("/me");
		expect(new Headers(calls[3]?.init.headers).has("authorization")).toBe(
			false,
		);
	});

	it("takes no XSRF token from an answer a redirect brought from another origin", async () => {
		let from = `${SERVER}/`;
		let set = "XSRF-TOKEN=own";
		vi.stubGlobal(
			"fetch",
			vi.fn(async () => {
				const response = new Response(null, {
					headers: { "set-cookie": `${set}; Path=/` },
				});
				Object.defineProperty(response, "url", { value: from });
				return response;
			}),
		);
		const server = connectServer(SERVER);
		await server.fetch("/");
		expect(server.xsrf()).toBe("own");
		from = "https://evil.example/landing";
		set = "XSRF-TOKEN=attacker";
		await server.fetch("/moved");
		expect(server.xsrf()).toBe("own");
	});

	it("answers nothing for a 204, and throws on an empty failure", async () => {
		let status = 204;
		vi.stubGlobal(
			"fetch",
			vi.fn(async () => new Response(null, { status })),
		);
		const server = connectServer(SERVER);
		await expect(server.json("/rpc", {})).resolves.toBeUndefined();
		status = 500;
		await expect(server.json("/rpc", {})).rejects.toThrow(/HTTP 500/);
		await expect(server.json("/rpc", {})).rejects.toMatchObject({
			code: "E_ORBIT_SERVER_REQUEST_FAILED",
		});
	});

	it("refuses plain http to anything but this machine or the emulator's host", () => {
		expect(() => connectServer("http://app.example")).toThrow(
			expect.objectContaining({ code: "E_ORBIT_INSECURE_SERVER" }),
		);
		expect(connectServer("http://localhost:3333").origin).toBe(
			"http://localhost:3333",
		);
	});
});

describe("connectServer's token store", () => {
	it("keeps the token authorize sets, and restores it at the next launch", async () => {
		const calls: Array<{ init: RequestInit }> = [];
		vi.stubGlobal(
			"fetch",
			vi.fn(async (_url: string, init: RequestInit) => {
				calls.push({ init });
				return new Response("{}");
			}),
		);
		let kept: string | null = null;
		const tokenStore = {
			get: async () => kept,
			set: async (token: string | null) => {
				kept = token;
			},
		};
		const first = connectServer(SERVER, { tokenStore });
		expect(await first.restore()).toBe(false);
		await first.authorize("jwt-7");
		expect(kept).toBe("jwt-7");

		// A new launch: a new connection, the token read back.
		const next = connectServer(SERVER, { tokenStore });
		expect(await next.restore()).toBe(true);
		await next.fetch("/me");
		expect(new Headers(calls.at(-1)?.init.headers).get("authorization")).toBe(
			"Bearer jwt-7",
		);

		await next.authorize(null);
		expect(kept).toBeNull();
		expect(await connectServer(SERVER).restore()).toBe(false);
	});
});

describe("ServerEventStream", () => {
	it("parses events as EventSource does, across chunks", () => {
		FakeXhr.all = [];
		vi.stubGlobal("XMLHttpRequest", FakeXhr);
		const stream = new ServerEventStream(`${SERVER}/__relay/events`, () => ({
			"x-xsrf-token": "tok",
		}));
		const seen = record(stream, "open", "message", "connected", "orders");
		const xhr = latest();
		expect(xhr.withCredentials).toBe(true);
		expect(xhr.headers).toMatchObject({
			accept: "text/event-stream",
			"x-xsrf-token": "tok",
		});

		xhr.answer();
		expect(stream.readyState).toBe(ServerEventStream.OPEN);
		xhr.chunk(': keep-alive\n\nevent: connected\ndata: {"uid":');
		xhr.chunk('"u1"}\n\nevent: orders\r');
		xhr.chunk("\ndata: line one\ndata: line two\r\n\r\ndata: plain\n\n");
		expect(seen).toEqual([
			["open", undefined],
			["connected", '{"uid":"u1"}'],
			["orders", "line one\nline two"],
			["message", "plain"],
		]);
	});

	it("ends a line at a lone CR at once, even the last one before the connection ends", () => {
		vi.useFakeTimers();
		FakeXhr.all = [];
		vi.stubGlobal("XMLHttpRequest", FakeXhr);
		const stream = new ServerEventStream(`${SERVER}/events`);
		const seen: Array<[string | undefined, string | undefined]> = [];
		stream.addEventListener("message", (event) =>
			seen.push([event.data, event.lastEventId]),
		);
		const first = latest();
		first.answer();
		// The event is whole on its last CR: no later text is waited for.
		first.chunk("retry: 0\rid: 42\rdata: complete\r\r");
		expect(seen).toEqual([["complete", "42"]]);
		// A CR, then a LF at the start of the next chunk: one line end.
		first.chunk("data: a\r");
		first.chunk("\ndata: b\r");
		first.chunk("\n\r");
		expect(seen).toEqual([
			["complete", "42"],
			["a\nb", "42"],
		]);
		// An event with no blank line before the end stays unfinished.
		first.chunk("id: 43\rdata: cut\r");
		first.end();
		vi.advanceTimersByTime(0);
		expect(FakeXhr.all).toHaveLength(2);
		expect(latest().headers["last-event-id"]).toBe("42");

		// The last CR before the end of a response ends the event as well.
		latest().answer();
		latest().chunk("id: 44\rdata: last\r\r");
		latest().end();
		vi.advanceTimersByTime(0);
		expect(latest().headers["last-event-id"]).toBe("44");
		expect(seen).toEqual([
			["complete", "42"],
			["a\nb", "42"],
			["last", "44"],
		]);
		stream.close();
	});

	it("reports a listener's exception, and goes on with the other listeners and the next events", () => {
		FakeXhr.all = [];
		vi.stubGlobal("XMLHttpRequest", FakeXhr);
		const reported: unknown[] = [];
		vi.stubGlobal("reportError", (error: unknown) => reported.push(error));
		const stream = new ServerEventStream(`${SERVER}/events`);
		const failure = new Error("listener failed");
		stream.addEventListener("message", (event) => {
			if (event.data === "first") throw failure;
		});
		const seen = record(stream, "message");
		latest().answer();
		expect(() =>
			latest().chunk("data: first\n\ndata: second\n\n"),
		).not.toThrow();
		latest().chunk("data: third\n\n");
		expect(reported).toEqual([failure]);
		expect(seen).toEqual([
			["message", "first"],
			["message", "second"],
			["message", "third"],
		]);
		stream.close();
	});

	it("reconnects after a dropped connection, with Last-Event-ID and the server's retry", () => {
		vi.useFakeTimers();
		FakeXhr.all = [];
		vi.stubGlobal("XMLHttpRequest", FakeXhr);
		const stream = new ServerEventStream(`${SERVER}/events`);
		const seen = record(stream, "error", "message");
		latest().answer();
		latest().chunk("retry: 500\nid: 42\ndata: a\n\n");
		latest().end();
		expect(seen).toEqual([
			["message", "a"],
			["error", undefined],
		]);
		expect(stream.readyState).toBe(ServerEventStream.CONNECTING);
		vi.advanceTimersByTime(499);
		expect(FakeXhr.all).toHaveLength(1);
		vi.advanceTimersByTime(1);
		expect(FakeXhr.all).toHaveLength(2);
		expect(latest().headers["last-event-id"]).toBe("42");

		// Closed: no reconnect any more.
		stream.close();
		expect(latest().aborted).toBe(true);
		vi.advanceTimersByTime(10_000);
		expect(FakeXhr.all).toHaveLength(2);
	});

	it("starts a new connection once a chunk past a MiB crosses an event boundary", () => {
		vi.useFakeTimers();
		FakeXhr.all = [];
		vi.stubGlobal("XMLHttpRequest", FakeXhr);
		const stream = new ServerEventStream(`${SERVER}/events`);
		const seen = record(stream, "error", "message");
		const first = latest();
		first.answer();
		const comment = `:${"x".repeat(1 << 20)}\n`;
		// The chunk completes event 7 and the comment, then starts another:
		// 7 is dispatched, the unfinished tail is given up.
		first.chunk(`id: 7\ndata: a\n\n${comment}id: 8\ndata: b`);
		expect(first.aborted).toBe(true);
		expect(seen).toEqual([
			["message", "a"],
			["error", undefined],
		]);
		vi.advanceTimersByTime(0);
		expect(FakeXhr.all).toHaveLength(2);
		expect(latest().headers["last-event-id"]).toBe("7");
		stream.close();
	});

	it("gives up the event a cut interrupts, so a replaying server sends it again", () => {
		vi.useFakeTimers();
		FakeXhr.all = [];
		vi.stubGlobal("XMLHttpRequest", FakeXhr);
		const stream = new ServerEventStream(`${SERVER}/events`);
		const seen = record(stream, "error", "message");
		const first = latest();
		first.answer();
		first.chunk("id: 7\ndata: a\n\n");
		// A comment brings the connection just under twice the bound along
		// with event 8's first line, then its data line crosses it.
		const comment = `:${"x".repeat(2 * (1 << 20) - first.responseText.length - 40)}\n`;
		first.chunk(`${comment}id: 8\ndata: par`);
		expect(first.aborted).toBe(true);
		vi.advanceTimersByTime(0);
		expect(FakeXhr.all).toHaveLength(2);
		expect(latest().headers["last-event-id"]).toBe("7");
		latest().answer();
		latest().chunk("id: 8\ndata: partial\n\n");
		expect(seen).toEqual([
			["message", "a"],
			["error", undefined],
			["message", "partial"],
		]);
		stream.close();
	});

	it("delivers an event larger than a MiB whole when nothing precedes it", () => {
		vi.useFakeTimers();
		FakeXhr.all = [];
		vi.stubGlobal("XMLHttpRequest", FakeXhr);
		const stream = new ServerEventStream(`${SERVER}/events`);
		const seen = record(stream, "error", "message");
		const first = latest();
		first.answer();
		const line = "x".repeat(1 << 19);
		for (let i = 0; i < 3; i++) first.chunk(`data: ${line}\n`);
		expect(first.aborted).toBe(false);
		first.chunk("\n");
		expect(seen).toEqual([
			["message", [line, line, line].join("\n")],
			["error", undefined],
		]);
		expect(first.aborted).toBe(true);
		stream.close();
	});

	it("keeps a continuous stream bounded, losing and repeating no event, when chunks end mid-line", () => {
		vi.useFakeTimers();
		FakeXhr.all = [];
		vi.stubGlobal("XMLHttpRequest", FakeXhr);
		const stream = new ServerEventStream(`${SERVER}/events`);
		const ids: Array<string | undefined> = [];
		stream.addEventListener("message", (event) => ids.push(event.lastEventId));
		const total = 2500;
		const half = "x".repeat(500);
		let connections = 0;
		// A server that replays from Last-Event-ID, every chunk ending in the
		// middle of an event's data line.
		while (ids.length < total) {
			const xhr = latest();
			connections++;
			let next = Number(xhr.headers["last-event-id"] ?? "0") + 1;
			xhr.answer();
			xhr.chunk(`id: ${next}\ndata: ${half}`);
			while (!xhr.aborted && next <= total) {
				expect(xhr.responseText.length).toBeLessThan((1 << 20) + 2048);
				const more = next < total ? `id: ${next + 1}\ndata: ${half}` : "";
				xhr.chunk(`${half}\n\n${more}`);
				next++;
			}
			vi.advanceTimersByTime(0);
		}
		expect(ids).toEqual(Array.from({ length: total }, (_, i) => String(i + 1)));
		expect(connections).toBeGreaterThanOrEqual(3);
		stream.close();
	});

	it("drops an event with no id that never ends, and reconnects from the last one that did", () => {
		vi.useFakeTimers();
		FakeXhr.all = [];
		vi.stubGlobal("XMLHttpRequest", FakeXhr);
		const stream = new ServerEventStream(`${SERVER}/events`);
		const seen = record(stream, "error", "message");
		const first = latest();
		first.answer();
		first.chunk("retry: 100\nid: 7\ndata: a\n\n");
		const line = `data: ${"x".repeat(1 << 16)}\n`;
		while (!first.aborted) {
			expect(first.responseText.length).toBeLessThan(
				2 * (1 << 20) + 2 * line.length,
			);
			first.chunk(line);
		}
		expect(seen).toEqual([
			["message", "a"],
			["error", undefined],
		]);
		vi.advanceTimersByTime(99);
		expect(FakeXhr.all).toHaveLength(1);
		vi.advanceTimersByTime(1);
		expect(FakeXhr.all).toHaveLength(2);
		const second = latest();
		expect(second.headers["last-event-id"]).toBe("7");

		// One endless line, never a line break, is dropped as well.
		second.answer();
		second.chunk("data: ");
		while (!second.aborted) {
			expect(second.responseText.length).toBeLessThan(
				2 * (1 << 20) + 2 * line.length,
			);
			second.chunk("x".repeat(1 << 16));
		}
		vi.advanceTimersByTime(100);
		expect(latest().headers["last-event-id"]).toBe("7");
		stream.close();
	});

	it("resumes after a dropped oversized event whose id it read, so a replaying server moves on", () => {
		vi.useFakeTimers();
		FakeXhr.all = [];
		vi.stubGlobal("XMLHttpRequest", FakeXhr);
		const stream = new ServerEventStream(`${SERVER}/events`);
		const seen = record(stream, "error", "message");
		const line = `data: ${"x".repeat(1 << 16)}\n`;
		// A replaying server: event 7, then event 8 of 3 MiB, then event 9.
		const serve = (xhr: FakeXhr) => {
			const after = xhr.headers["last-event-id"] ?? "";
			xhr.answer();
			if (after === "") xhr.chunk("retry: 100\nid: 7\ndata: a\n\n");
			if (after === "" || after === "7") {
				xhr.chunk("id: 8\n");
				for (let i = 0; i < 48 && !xhr.aborted; i++) xhr.chunk(line);
				if (xhr.aborted) return;
				xhr.chunk("\n");
			}
			xhr.chunk("id: 9\ndata: c\n\n");
		};
		serve(latest());
		expect(latest().aborted).toBe(true);
		vi.advanceTimersByTime(100);
		expect(FakeXhr.all).toHaveLength(2);
		expect(latest().headers["last-event-id"]).toBe("8");
		serve(latest());
		expect(latest().aborted).toBe(false);
		expect(seen).toEqual([
			["message", "a"],
			["error", undefined],
			["message", "c"],
		]);
		stream.close();
	});

	it("sends the id of the last event that ended, not of one cut off", () => {
		vi.useFakeTimers();
		FakeXhr.all = [];
		vi.stubGlobal("XMLHttpRequest", FakeXhr);
		const stream = new ServerEventStream(`${SERVER}/events`);
		const seen = record(stream, "message");
		latest().answer();
		latest().chunk("retry: 0\nid: 7\ndata: a\n\nid: 8\ndata: b\n");
		latest().end();
		vi.advanceTimersByTime(0);
		expect(FakeXhr.all).toHaveLength(2);
		expect(latest().headers["last-event-id"]).toBe("7");
		// An id with no data still moves the cursor once its event ends.
		latest().answer();
		latest().chunk("id: 9\n\n");
		latest().end();
		vi.advanceTimersByTime(0);
		expect(latest().headers["last-event-id"]).toBe("9");
		expect(seen).toEqual([["message", "a"]]);
		stream.close();
	});

	it("fails for good on an answer that is not an event stream", () => {
		vi.useFakeTimers();
		FakeXhr.all = [];
		vi.stubGlobal("XMLHttpRequest", FakeXhr);
		const stream = new ServerEventStream(`${SERVER}/events`);
		const seen = record(stream, "error");
		latest().answer(403, "application/json");
		expect(seen).toEqual([["error", undefined]]);
		expect(stream.readyState).toBe(ServerEventStream.CLOSED);
		vi.advanceTimersByTime(10_000);
		expect(FakeXhr.all).toHaveLength(1);
	});

	it("refuses to open a stream on a platform with no XMLHttpRequest", () => {
		vi.stubGlobal("XMLHttpRequest", undefined);
		expect(() => new ServerEventStream(`${SERVER}/events`)).toThrow(
			expect.objectContaining({ code: "E_ORBIT_NO_XHR" }),
		);
	});
});
