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

	it("starts a new connection at an event boundary once one has carried a MiB", () => {
		vi.useFakeTimers();
		FakeXhr.all = [];
		vi.stubGlobal("XMLHttpRequest", FakeXhr);
		const stream = new ServerEventStream(`${SERVER}/events`);
		const seen = record(stream, "error", "message");
		const first = latest();
		first.answer();
		const comment = `:${"x".repeat(1 << 20)}\n`;
		first.chunk(`id: 7\ndata: a\n\n${comment}data: b`);
		// Mid-event: the connection is kept until the event ends.
		expect(first.aborted).toBe(false);
		first.chunk("\n\n");
		expect(first.aborted).toBe(true);
		expect(seen).toEqual([
			["message", "a"],
			["message", "b"],
			["error", undefined],
		]);
		vi.advanceTimersByTime(0);
		expect(FakeXhr.all).toHaveLength(2);
		expect(latest().headers["last-event-id"]).toBe("7");
		stream.close();
	});

	it("keeps a connection until its event ends, however large, and delivers it", () => {
		vi.useFakeTimers();
		FakeXhr.all = [];
		vi.stubGlobal("XMLHttpRequest", FakeXhr);
		const stream = new ServerEventStream(`${SERVER}/events`);
		const seen = record(stream, "error", "message");
		const first = latest();
		first.answer();
		first.chunk("id: 7\ndata: a\n\n");
		// A comment brings the connection just under twice the bound, then
		// event 8 starts and its data line crosses it, with no blank line yet.
		const comment = `:${"x".repeat(2 * (1 << 20) - first.responseText.length - 40)}\n`;
		first.chunk(`${comment}id: 8\ndata: par`);
		expect(first.responseText.length).toBeLessThan(2 * (1 << 20));
		first.chunk(`tial${"y".repeat(40)}\n`);
		expect(first.responseText.length).toBeGreaterThan(2 * (1 << 20));
		vi.advanceTimersByTime(0);
		expect(first.aborted).toBe(false);
		expect(FakeXhr.all).toHaveLength(1);
		first.chunk("\n");
		expect(seen).toEqual([
			["message", "a"],
			["message", `partial${"y".repeat(40)}`],
			["error", undefined],
		]);
		expect(first.aborted).toBe(true);
		vi.advanceTimersByTime(0);
		expect(FakeXhr.all).toHaveLength(2);
		expect(latest().headers["last-event-id"]).toBe("8");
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
