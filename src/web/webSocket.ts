/** `WebSocket` over the `OrbitWeb` native module (OkHttp's client). */

import { base64ToBytes, bytesToBase64 } from "./base64.js";
import { isBlob, StandardBlob } from "./blob.js";
import { domException } from "./domException.js";
import {
	StandardCloseEvent,
	StandardEvent,
	StandardEventTarget,
	StandardMessageEvent,
} from "./events.js";
import { nativeWeb, release, track } from "./native.js";

const CONNECTING = 0;
const OPEN = 1;
const CLOSING = 2;
const CLOSED = 3;

type Handler = ((event: StandardEvent) => void) | null;

function socketUrl(raw: string): URL {
	let url: URL;
	try {
		url = new URL(String(raw));
	} catch {
		throw domException(
			`Failed to construct 'WebSocket': The URL '${raw}' is invalid.`,
			"SyntaxError",
		);
	}
	if (url.protocol === "http:") url.protocol = "ws:";
	else if (url.protocol === "https:") url.protocol = "wss:";
	if (url.protocol !== "ws:" && url.protocol !== "wss:") {
		throw domException(
			`Failed to construct 'WebSocket': The URL's scheme must be either 'http', 'https', 'ws', or 'wss'. '${url.protocol}' is not allowed.`,
			"SyntaxError",
		);
	}
	if (url.hash !== "") {
		throw domException(
			`Failed to construct 'WebSocket': The URL contains a fragment identifier ('${url.hash}'). Fragment identifiers are not allowed in WebSocket URLs.`,
			"SyntaxError",
		);
	}
	return url;
}

export class StandardWebSocket extends StandardEventTarget {
	static readonly CONNECTING = CONNECTING;
	static readonly OPEN = OPEN;
	static readonly CLOSING = CLOSING;
	static readonly CLOSED = CLOSED;
	readonly CONNECTING = CONNECTING;
	readonly OPEN = OPEN;
	readonly CLOSING = CLOSING;
	readonly CLOSED = CLOSED;

	readonly url: string;
	onopen: Handler = null;
	onmessage: Handler = null;
	onerror: Handler = null;
	onclose: Handler = null;
	#state = CONNECTING;
	#protocol = "";
	#extensions = "";
	#binaryType: "blob" | "arraybuffer" = "blob";
	#id: number;
	#origin: string;

	constructor(url: string | URL, protocols: string | string[] = []) {
		super();
		const parsed = socketUrl(String(url));
		this.url = parsed.href;
		this.#origin = parsed.origin;
		const list = typeof protocols === "string" ? [protocols] : [...protocols];
		if (
			new Set(list).size !== list.length ||
			list.some((p) => !/^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/.test(p))
		) {
			throw domException(
				"Failed to construct 'WebSocket': The subprotocol is invalid or duplicated.",
				"SyntaxError",
			);
		}
		this.#id = track((event, payload) => {
			switch (event) {
				case "socketOpen":
					if (this.#state !== CONNECTING) return;
					this.#state = OPEN;
					this.#protocol = payload.protocol ?? "";
					this.#extensions = payload.extensions ?? "";
					this.dispatchEvent(new StandardEvent("open"));
					break;
				case "socketMessage":
					if (this.#state !== OPEN) return;
					this.dispatchEvent(
						new StandardMessageEvent("message", {
							data: this.#data(payload),
							origin: this.#origin,
						}),
					);
					break;
				case "socketError":
					this.dispatchEvent(new StandardEvent("error"));
					break;
				case "socketClose":
					this.#state = CLOSED;
					release(this.#id);
					this.dispatchEvent(
						new StandardCloseEvent("close", {
							code: payload.code ?? 1006,
							reason: payload.reason ?? "",
							wasClean: payload.clean ?? false,
						}),
					);
					break;
			}
		});
		nativeWeb().socketOpen(this.#id, this.url, list);
	}

	#data(payload: { text?: string; base64?: string }): unknown {
		if (typeof payload.text === "string") return payload.text;
		const bytes = base64ToBytes(payload.base64 ?? "") ?? new Uint8Array(0);
		return this.#binaryType === "arraybuffer"
			? bytes.buffer
			: new StandardBlob([bytes]);
	}

	get readyState(): number {
		return this.#state;
	}

	get protocol(): string {
		return this.#protocol;
	}

	get extensions(): string {
		return this.#extensions;
	}

	get bufferedAmount(): number {
		return 0;
	}

	get binaryType(): "blob" | "arraybuffer" {
		return this.#binaryType;
	}

	set binaryType(type: "blob" | "arraybuffer") {
		if (type === "blob" || type === "arraybuffer") this.#binaryType = type;
	}

	send(data: unknown): void {
		if (this.#state === CONNECTING) {
			throw domException(
				"Failed to execute 'send' on 'WebSocket': Still in CONNECTING state.",
				"InvalidStateError",
			);
		}
		if (this.#state !== OPEN) return;
		if (typeof data === "string") {
			nativeWeb().socketSend(this.#id, { text: data });
			return;
		}
		let bytes: Uint8Array;
		if (isBlob(data)) bytes = StandardBlob.bytesOf(data as StandardBlob);
		else if (data instanceof ArrayBuffer) bytes = new Uint8Array(data);
		else if (ArrayBuffer.isView(data))
			bytes = new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
		else {
			nativeWeb().socketSend(this.#id, { text: String(data) });
			return;
		}
		nativeWeb().socketSend(this.#id, { base64: bytesToBase64(bytes) });
	}

	close(code?: number, reason?: string): void {
		if (code !== undefined && code !== 1000 && (code < 3000 || code > 4999)) {
			throw domException(
				`Failed to execute 'close' on 'WebSocket': The close code must be either 1000, or between 3000 and 4999. ${code} is neither.`,
				"InvalidAccessError",
			);
		}
		const text = reason === undefined ? "" : String(reason);
		if (
			new (
				Reflect.get(globalThis, "TextEncoder") as new () => {
					encode(t: string): Uint8Array;
				}
			)().encode(text).length > 123
		) {
			throw domException(
				"Failed to execute 'close' on 'WebSocket': The message must not be greater than 123 bytes.",
				"SyntaxError",
			);
		}
		if (this.#state === CLOSING || this.#state === CLOSED) return;
		this.#state = CLOSING;
		nativeWeb().socketClose(this.#id, code ?? 1000, text);
	}

	get [Symbol.toStringTag](): string {
		return "WebSocket";
	}
}
