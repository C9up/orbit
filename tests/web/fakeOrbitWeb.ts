/// <reference types="node" />
/**
 * The `OrbitWeb` native module in Node, for orbit's tests: the same calls and
 * events as the Kotlin module (com.c9up.orbit.web.OrbitWebModule), over
 * node:http and Node's own WebSocket, so the conformance suite can run orbit's
 * fetch, XMLHttpRequest and WebSocket against a real server.
 */
import { randomBytes } from "node:crypto";
import { request as httpRequest, type IncomingMessage } from "node:http";
import type { FakeModules } from "../../src/modulesTesting.js";
import type { BodySpec, RequestSpec } from "../../src/web/native.js";

const NodeTextDecoder = globalThis.TextDecoder;

interface Socket {
	send(opcode: number, payload: Buffer): void;
	end(): void;
	sentClose?: () => void;
}

/** A masked frame, as a client sends it. */
function clientFrame(opcode: number, payload: Buffer): Buffer {
	const len = payload.length;
	const head =
		len < 126
			? Buffer.from([0x80 | opcode, 0x80 | len])
			: Buffer.from([0x80 | opcode, 0x80 | 126, len >> 8, len & 255]);
	const mask = randomBytes(4);
	const body = Buffer.from(payload);
	for (let i = 0; i < len; i++) body[i] = (body[i] ?? 0) ^ (mask[i % 4] ?? 0);
	return Buffer.concat([head, mask, body]);
}

/** One unmasked server frame at the start of `buffer`, or null until it is whole. */
function readFrame(
	buffer: Buffer,
): { opcode: number; payload: Buffer; size: number } | null {
	if (buffer.length < 2) return null;
	let len = (buffer[1] ?? 0) & 127;
	let off = 2;
	if (len === 126) {
		if (buffer.length < 4) return null;
		len = buffer.readUInt16BE(2);
		off = 4;
	} else if (len === 127) {
		if (buffer.length < 10) return null;
		len = Number(buffer.readBigUInt64BE(2));
		off = 10;
	}
	if (buffer.length < off + len) return null;
	return {
		opcode: (buffer[0] ?? 0) & 15,
		payload: Buffer.from(buffer.subarray(off, off + len)),
		size: off + len,
	};
}

type Emit = (event: string, payload: Record<string, unknown>) => void;

function multipart(parts: Extract<BodySpec, { form: unknown }>["form"]): {
	body: Buffer;
	type: string;
} {
	const boundary = `----orbit${randomBytes(8).toString("hex")}`;
	const chunks: Buffer[] = [];
	for (const part of parts) {
		let head = `--${boundary}\r\nContent-Disposition: form-data; name="${part.name}"`;
		let value: Buffer;
		if ("value" in part) {
			value = Buffer.from(part.value, "utf8");
			head += "\r\n\r\n";
		} else {
			head += `; filename="${part.filename}"\r\nContent-Type: ${part.type}\r\n\r\n`;
			value =
				"base64" in part ? Buffer.from(part.base64, "base64") : Buffer.alloc(0);
		}
		chunks.push(Buffer.from(head, "utf8"), value, Buffer.from("\r\n"));
	}
	chunks.push(Buffer.from(`--${boundary}--\r\n`));
	return {
		body: Buffer.concat(chunks),
		type: `multipart/form-data; boundary=${boundary}`,
	};
}

function isUtf8(bytes: Buffer): string | null {
	try {
		return new NodeTextDecoder("utf-8", { fatal: true }).decode(bytes);
	} catch {
		return null;
	}
}

export function fakeOrbitWeb(emitLater: () => FakeModules) {
	const emit: Emit = (event, payload) =>
		emitLater().emit("OrbitWeb", event, payload);
	const live = new Map<number, () => void>();
	const sockets = new Map<number, Socket>();
	const jar = new Map<string, Map<string, string>>();

	const send = (
		id: number,
		spec: RequestSpec,
		url: URL,
		method: string,
		body: Buffer | null,
		type: string | null,
		redirected: boolean,
		hops: number,
	) => {
		const headers: Record<string, string> = {};
		for (const [k, v] of spec.headers)
			headers[k] = headers[k] === undefined ? v : `${headers[k]}, ${v}`;
		if (type !== null) headers["content-type"] = type;
		if (body !== null) headers["content-length"] = String(body.length);
		const cookies = jar.get(url.host);
		if (spec.credentials && cookies !== undefined && cookies.size > 0) {
			headers.cookie = [...cookies].map(([k, v]) => `${k}=${v}`).join("; ");
		}
		const req = httpRequest(
			url,
			{ method, headers },
			(res: IncomingMessage) => {
				const status = res.statusCode ?? 0;
				if (spec.credentials) {
					for (const line of res.headers["set-cookie"] ?? []) {
						const pair = line.split(";")[0] ?? "";
						const at = pair.indexOf("=");
						const map = jar.get(url.host) ?? new Map();
						map.set(pair.slice(0, at).trim(), pair.slice(at + 1).trim());
						jar.set(url.host, map);
					}
				}
				const location = res.headers.location;
				if (
					[301, 302, 303, 307, 308].includes(status) &&
					location !== undefined &&
					spec.redirect !== "manual"
				) {
					res.resume();
					if (spec.redirect === "error" || hops > 20) {
						emit("httpError", { id, message: "redirect", timeout: false });
						live.delete(id);
						return;
					}
					const keep =
						status === 307 ||
						status === 308 ||
						(method !== "POST" && status !== 303);
					send(
						id,
						spec,
						new URL(location, url),
						keep ? method : method === "HEAD" ? "HEAD" : "GET",
						keep ? body : null,
						keep ? type : null,
						true,
						hops + 1,
					);
					return;
				}
				const pairs: Array<[string, string]> = [];
				for (let i = 0; i < res.rawHeaders.length; i += 2) {
					pairs.push([
						String(res.rawHeaders[i]).toLowerCase(),
						String(res.rawHeaders[i + 1]),
					]);
				}
				emit("httpResponse", {
					id,
					status,
					statusText: res.statusMessage ?? "",
					url: url.href,
					redirected,
					headers: pairs,
				});
				const total = Number(res.headers["content-length"] ?? -1);
				const chunks: Buffer[] = [];
				let loaded = 0;
				const decoder = new NodeTextDecoder();
				res.on("data", (chunk: Buffer) => {
					loaded += chunk.length;
					if (spec.mode === "text")
						emit("httpData", {
							id,
							text: decoder.decode(chunk, { stream: true }),
							loaded,
						});
					else {
						chunks.push(chunk);
						if (spec.mode === "bytes")
							emit("httpProgress", { id, loaded, total });
					}
				});
				res.on("end", () => {
					if (!live.has(id)) return;
					live.delete(id);
					if (spec.mode === "text") {
						const tail = decoder.decode();
						if (tail !== "") emit("httpData", { id, text: tail, loaded });
						emit("httpComplete", { id });
						return;
					}
					const all = Buffer.concat(chunks);
					const text = spec.mode === "whole" ? isUtf8(all) : null;
					emit(
						"httpComplete",
						text !== null
							? { id, text }
							: { id, base64: all.toString("base64") },
					);
				});
			},
		);
		req.on("error", (error) => {
			if (!live.has(id)) return;
			live.delete(id);
			emit("httpError", { id, message: error.message, timeout: false });
		});
		live.set(id, () => req.destroy());
		req.end(body ?? undefined);
	};

	return {
		request(id: number, spec: RequestSpec): void {
			let body: Buffer | null = null;
			let type: string | null = null;
			if (spec.body !== undefined) {
				if ("text" in spec.body) body = Buffer.from(spec.body.text, "utf8");
				else if ("base64" in spec.body)
					body = Buffer.from(spec.body.base64, "base64");
				else ({ body, type } = multipart(spec.body.form));
			}
			if (spec.timeout > 0) {
				const timer = setTimeout(() => {
					const stop = live.get(id);
					if (stop === undefined) return;
					live.delete(id);
					stop();
					emit("httpError", { id, message: "timeout", timeout: true });
				}, spec.timeout);
				timer.unref?.();
			}
			try {
				send(id, spec, new URL(spec.url), spec.method, body, type, false, 0);
			} catch (error) {
				setTimeout(() =>
					emit("httpError", { id, message: String(error), timeout: false }),
				);
			}
		},
		abort(id: number): void {
			const stop = live.get(id);
			live.delete(id);
			stop?.();
		},
		socketOpen(id: number, url: string, protocols: string[]): void {
			const target = new URL(url);
			target.protocol = target.protocol === "wss:" ? "https:" : "http:";
			const req = httpRequest(target, {
				headers: {
					connection: "Upgrade",
					upgrade: "websocket",
					"sec-websocket-version": "13",
					"sec-websocket-key": randomBytes(16).toString("base64"),
					...(protocols.length
						? { "sec-websocket-protocol": protocols.join(", ") }
						: {}),
				},
			});
			let closed = false;
			const close = (code: number, reason: string, clean: boolean) => {
				if (closed) return;
				closed = true;
				sockets.delete(id);
				emit("socketClose", { id, code, reason, clean });
			};
			req.on("error", (error) => {
				emit("socketError", { id, message: error.message });
				close(1006, "", false);
			});
			req.on("upgrade", (res, socket) => {
				sockets.set(id, {
					send: (opcode, payload) => socket.write(clientFrame(opcode, payload)),
					end: () => socket.end(),
				});
				emit("socketOpen", {
					id,
					protocol: res.headers["sec-websocket-protocol"] ?? "",
					extensions: "",
				});
				let buffer = Buffer.alloc(0);
				let sentClose = false;
				const entry = sockets.get(id);
				if (entry)
					entry.sentClose = () => {
						sentClose = true;
					};
				socket.on("data", (data: Buffer) => {
					buffer = Buffer.concat([buffer, data]);
					for (;;) {
						const frame = readFrame(buffer);
						if (frame === null) return;
						buffer = buffer.subarray(frame.size);
						if (frame.opcode === 1)
							emit("socketMessage", {
								id,
								text: frame.payload.toString("utf8"),
							});
						else if (frame.opcode === 2)
							emit("socketMessage", {
								id,
								base64: frame.payload.toString("base64"),
							});
						else if (frame.opcode === 8) {
							const code =
								frame.payload.length >= 2
									? frame.payload.readUInt16BE(0)
									: 1005;
							const reason = frame.payload.subarray(2).toString("utf8");
							if (!sentClose) socket.write(clientFrame(8, frame.payload));
							socket.end();
							close(code, reason, true);
						}
					}
				});
				socket.on("close", () => close(1006, "", false));
				socket.on("error", () => {});
			});
			req.end();
		},
		socketSend(id: number, data: { text?: string; base64?: string }): void {
			const ws = sockets.get(id);
			if (ws === undefined) return;
			if (data.text !== undefined) ws.send(1, Buffer.from(data.text, "utf8"));
			else ws.send(2, Buffer.from(data.base64 ?? "", "base64"));
		},
		socketClose(id: number, code: number, reason: string): void {
			const ws = sockets.get(id);
			if (ws === undefined) return;
			const r = Buffer.from(reason, "utf8");
			const payload = Buffer.alloc(2 + r.length);
			payload.writeUInt16BE(code, 0);
			r.copy(payload, 2);
			ws.sentClose?.();
			ws.send(8, payload);
		},
		randomBytes(count: number): string {
			return randomBytes(count).toString("base64");
		},
	};
}
