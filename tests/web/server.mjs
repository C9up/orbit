// The conformance suite's server: HTTP routes and a WebSocket echo, in plain
// Node (no dependency). `node tests/web/server.mjs [port]` serves it alone,
// for the browser and the phone; the tests import `startServer`.
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { extname, join } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = fileURLToPath(new URL(".", import.meta.url));

function body(req) {
	return new Promise((resolve) => {
		const chunks = [];
		req.on("data", (c) => chunks.push(c));
		req.on("end", () => resolve(Buffer.concat(chunks)));
	});
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function route(req, res, url) {
	const path = url.pathname;
	if (path === "/echo") {
		const raw = await body(req);
		res.setHeader("content-type", "application/json");
		res.setHeader("x-custom", "one");
		res.setHeader("access-control-expose-headers", "x-custom");
		res.end(
			JSON.stringify({
				method: req.method,
				path,
				query: url.search,
				headers: req.headers,
				body: raw.toString("utf8"),
				bytes: raw.length,
			}),
		);
		return;
	}
	if (path === "/text") {
		res.setHeader("content-type", "text/plain; charset=utf-8");
		res.end("héllo ✓ 😀");
		return;
	}
	if (path === "/bytes") {
		const n = Number(url.searchParams.get("n") ?? 256);
		const out = Buffer.alloc(n);
		for (let i = 0; i < n; i++) out[i] = i % 256;
		res.setHeader("content-type", "application/octet-stream");
		res.setHeader("content-length", String(n));
		res.end(out);
		return;
	}
	if (path.startsWith("/status/")) {
		const status = Number(path.slice(8));
		res.statusCode = status;
		res.statusMessage = status === 404 ? "Not Found" : "Status";
		res.end(status === 204 || status === 304 ? undefined : `status ${status}`);
		return;
	}
	if (path === "/redirect") {
		res.statusCode = 302;
		res.setHeader("location", "/echo?from=redirect");
		res.end();
		return;
	}
	if (path === "/slow") {
		await sleep(Number(url.searchParams.get("ms") ?? 2000));
		if (!res.destroyed) res.end("late");
		return;
	}
	if (path === "/set-cookie") {
		res.setHeader("set-cookie", "orbit=1; Path=/");
		res.end("set");
		return;
	}
	if (path === "/cookie") {
		res.end(req.headers.cookie ?? "");
		return;
	}
	if (path === "/stream") {
		res.setHeader("content-type", "text/event-stream");
		res.setHeader("cache-control", "no-cache");
		for (let i = 1; i <= 3; i++) {
			res.write(`data: ${i}\n\n`);
			await sleep(150);
		}
		res.end();
		return;
	}
	if (path === "/sse") {
		res.setHeader("content-type", "text/event-stream");
		res.setHeader("cache-control", "no-cache");
		const after = req.headers["last-event-id"];
		// Every line ends with a lone CR, the last one just before the end of
		// the response; the reconnection learns which id it resumes after.
		res.end(
			after === undefined
				? "retry: 50\rid: 42\rdata: complete\r\r"
				: `data: after ${after}\n\n`,
		);
		return;
	}
	if (path === "/sse-listeners") {
		res.setHeader("content-type", "text/event-stream");
		res.setHeader("cache-control", "no-cache");
		// Two events in one chunk, then a third in the next.
		res.write("retry: 10000\ndata: first\n\ndata: second\n\n");
		await sleep(150);
		res.end("data: third\n\n");
		return;
	}
	if (path === "/upload") {
		const raw = await body(req);
		const type = req.headers["content-type"] ?? "";
		const boundary = /boundary=(?:"([^"]+)"|([^;]+))/.exec(type);
		const parts = [];
		if (boundary) {
			const sep = `--${boundary[1] ?? boundary[2]}`;
			for (const chunk of raw.toString("latin1").split(sep).slice(1, -1)) {
				const [head, ...rest] = chunk.replace(/^\r\n/, "").split("\r\n\r\n");
				const value = rest.join("\r\n\r\n").replace(/\r\n$/, "");
				const name = /name="([^"]*)"/.exec(head)?.[1];
				const filename = /filename="([^"]*)"/.exec(head)?.[1];
				const ctype = /content-type: *([^\r\n]+)/i.exec(head)?.[1];
				parts.push({
					name,
					filename,
					type: ctype,
					value: Buffer.from(value, "latin1").toString("utf8"),
					size: Buffer.from(value, "latin1").length,
				});
			}
		}
		res.setHeader("content-type", "application/json");
		res.end(JSON.stringify({ type: type.split(";")[0], parts }));
		return;
	}
	if (path === "/" || path.endsWith(".js") || path.endsWith(".html")) {
		const file = path === "/" ? "index.html" : path.slice(1);
		try {
			const data = await readFile(join(HERE, "www", file));
			res.setHeader(
				"content-type",
				extname(file) === ".js" ? "text/javascript" : "text/html",
			);
			res.end(data);
		} catch {
			res.statusCode = 404;
			res.end();
		}
		return;
	}
	if (path === "/report" && req.method === "POST") {
		const raw = await body(req);
		server.reports.push(JSON.parse(raw.toString("utf8")));
		res.end("ok");
		return;
	}
	res.statusCode = 404;
	res.end("not found");
}

/** One WebSocket frame to send: text (1), binary (2) or close (8). */
function frame(opcode, payload) {
	const len = payload.length;
	const head =
		len < 126
			? Buffer.from([0x80 | opcode, len])
			: len < 65536
				? Buffer.from([0x80 | opcode, 126, len >> 8, len & 255])
				: (() => {
						const b = Buffer.alloc(10);
						b[0] = 0x80 | opcode;
						b[1] = 127;
						b.writeBigUInt64BE(BigInt(len), 2);
						return b;
					})();
	return Buffer.concat([head, payload]);
}

function closeFrame(code, reason) {
	const r = Buffer.from(reason, "utf8");
	const p = Buffer.alloc(2 + r.length);
	p.writeUInt16BE(code, 0);
	r.copy(p, 2);
	return frame(8, p);
}

/** The echo socket: text and binary come back as sent; "close" closes with 4001 "bye". */
function upgrade(req, socket) {
	const key = req.headers["sec-websocket-key"];
	const accept = createHash("sha1")
		.update(`${key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`)
		.digest("base64");
	const offered = String(req.headers["sec-websocket-protocol"] ?? "")
		.split(",")
		.map((s) => s.trim())
		.filter(Boolean);
	const lines = [
		"HTTP/1.1 101 Switching Protocols",
		"Upgrade: websocket",
		"Connection: Upgrade",
		`Sec-WebSocket-Accept: ${accept}`,
	];
	if (offered.includes("orbit.v1"))
		lines.push("Sec-WebSocket-Protocol: orbit.v1");
	socket.write(`${lines.join("\r\n")}\r\n\r\n`);
	let buffer = Buffer.alloc(0);
	let closed = false;
	socket.on("error", () => {});
	socket.on("data", (data) => {
		buffer = Buffer.concat([buffer, data]);
		while (buffer.length >= 2) {
			const opcode = buffer[0] & 15;
			let len = buffer[1] & 127;
			let off = 2;
			if (len === 126) {
				if (buffer.length < 4) return;
				len = buffer.readUInt16BE(2);
				off = 4;
			} else if (len === 127) {
				if (buffer.length < 10) return;
				len = Number(buffer.readBigUInt64BE(2));
				off = 10;
			}
			const masked = (buffer[1] & 128) !== 0;
			const mask = masked ? buffer.subarray(off, off + 4) : null;
			if (masked) off += 4;
			if (buffer.length < off + len) return;
			const payload = Buffer.from(buffer.subarray(off, off + len));
			if (mask) for (let i = 0; i < len; i++) payload[i] ^= mask[i % 4];
			buffer = buffer.subarray(off + len);
			if (opcode === 1) {
				const text = payload.toString("utf8");
				if (text === "close") {
					closed = true;
					socket.write(closeFrame(4001, "bye"));
				} else socket.write(frame(1, payload));
			} else if (opcode === 2) {
				socket.write(frame(2, payload));
			} else if (opcode === 8) {
				if (!closed) socket.write(frame(8, payload));
				socket.end();
			} else if (opcode === 9) {
				socket.write(frame(10, payload));
			}
		}
	});
}

let server;

export function startServer(port = 0) {
	return new Promise((resolve) => {
		server = createServer((req, res) => {
			const url = new URL(req.url, "http://localhost");
			route(req, res, url).catch((error) => {
				res.statusCode = 500;
				res.end(String(error));
			});
		});
		server.reports = [];
		const sockets = new Set();
		server.on("upgrade", (req, socket) => {
			sockets.add(socket);
			socket.on("close", () => sockets.delete(socket));
			if (req.url.startsWith("/ws")) upgrade(req, socket);
			else socket.destroy();
		});
		server.listen(port, "127.0.0.1", () => {
			const { port: actual } = server.address();
			resolve({
				port: actual,
				reports: server.reports,
				close: () =>
					new Promise((r) => {
						server.closeAllConnections?.();
						for (const s of sockets) s.destroy();
						server.close(() => r());
					}),
			});
		});
	});
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
	const { port } = await startServer(Number(process.argv[2] ?? 8765));
	console.log(`conformance server on http://127.0.0.1:${port}`);
}
