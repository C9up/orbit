/**
 * `XMLHttpRequest` over the `OrbitWeb` native module, asynchronous only. A
 * text response grows in `responseText` as it arrives, with a
 * `readystatechange` and a `progress` for each chunk (orbit's server-sent
 * events read it so); an `arraybuffer` or `blob` one reports `progress` and
 * is whole at `load` (robledo's downloads). The cookie jar takes part only
 * with `withCredentials`: an app has no origin, so every request is
 * cross-origin, where a browser leaves cookies out without it.
 */

import { StandardBlob } from "./blob.js";
import { dataBytes, dataText, extractBody, withBody } from "./body.js";
import { domException } from "./domException.js";
import {
	StandardEvent,
	StandardEventTarget,
	StandardProgressEvent,
} from "./events.js";
import { FORBIDDEN_METHODS, METHOD, receivedData } from "./fetch.js";
import { StandardHeaders } from "./headers.js";
import { nativeWeb, release, track } from "./native.js";

type ResponseType = "" | "text" | "json" | "arraybuffer" | "blob" | "document";

const UNSENT = 0;
const OPENED = 1;
const HEADERS_RECEIVED = 2;
const LOADING = 3;
const DONE = 4;

type Handler = ((event: StandardEvent) => void) | null;

export class StandardXMLHttpRequestUpload extends StandardEventTarget {
	onloadstart: Handler = null;
	onprogress: Handler = null;
	onabort: Handler = null;
	onerror: Handler = null;
	onload: Handler = null;
	ontimeout: Handler = null;
	onloadend: Handler = null;
}

export class StandardXMLHttpRequest extends StandardEventTarget {
	static readonly UNSENT = UNSENT;
	static readonly OPENED = OPENED;
	static readonly HEADERS_RECEIVED = HEADERS_RECEIVED;
	static readonly LOADING = LOADING;
	static readonly DONE = DONE;
	readonly UNSENT = UNSENT;
	readonly OPENED = OPENED;
	readonly HEADERS_RECEIVED = HEADERS_RECEIVED;
	readonly LOADING = LOADING;
	readonly DONE = DONE;

	onreadystatechange: Handler = null;
	onloadstart: Handler = null;
	onprogress: Handler = null;
	onabort: Handler = null;
	onerror: Handler = null;
	onload: Handler = null;
	ontimeout: Handler = null;
	onloadend: Handler = null;

	readonly upload = new StandardXMLHttpRequestUpload();
	timeout = 0;
	withCredentials = false;

	#state = UNSENT;
	#method = "GET";
	#url = "";
	#headers = new StandardHeaders();
	#sent = false;
	#id = 0;
	#status = 0;
	#statusText = "";
	#responseUrl = "";
	#responseHeaders = new StandardHeaders();
	#responseType: ResponseType = "";
	#text = "";
	#bytes: Uint8Array | null = null;
	#loaded = 0;
	#total = 0;
	#response: unknown = null;
	#responseReady = false;

	get readyState(): number {
		return this.#state;
	}

	get status(): number {
		return this.#status;
	}

	get statusText(): string {
		return this.#statusText;
	}

	get responseURL(): string {
		return this.#responseUrl;
	}

	get responseType(): ResponseType {
		return this.#responseType;
	}

	set responseType(type: ResponseType) {
		if (this.#state === LOADING || this.#state === DONE) {
			throw domException(
				"Failed to set the 'responseType' property on 'XMLHttpRequest': The response type cannot be set if the object's state is LOADING or DONE.",
				"InvalidStateError",
			);
		}
		if (
			["", "text", "json", "arraybuffer", "blob", "document"].includes(type)
		) {
			this.#responseType = type;
		}
	}

	get responseText(): string {
		if (this.#responseType !== "" && this.#responseType !== "text") {
			throw domException(
				`Failed to read the 'responseText' property from 'XMLHttpRequest': The value is only accessible if the object's 'responseType' is '' or 'text' (was '${this.#responseType}').`,
				"InvalidStateError",
			);
		}
		return this.#state === LOADING || this.#state === DONE ? this.#text : "";
	}

	get response(): unknown {
		if (this.#responseType === "" || this.#responseType === "text")
			return this.responseText;
		if (this.#state !== DONE) return null;
		if (!this.#responseReady) {
			this.#responseReady = true;
			const bytes = this.#bytes ?? new Uint8Array(0);
			switch (this.#responseType) {
				case "json":
					try {
						this.#response = JSON.parse(this.#text);
					} catch {
						this.#response = null;
					}
					break;
				case "arraybuffer":
					this.#response = bytes.buffer;
					break;
				case "blob":
					this.#response = new StandardBlob([bytes], {
						type: this.#responseHeaders.get("content-type") ?? "",
					});
					break;
				default:
					this.#response = null;
			}
		}
		return this.#response;
	}

	open(method: string, url: string, async = true): void {
		const verb = String(method);
		if (!METHOD.test(verb)) {
			throw domException(
				`Failed to execute 'open' on 'XMLHttpRequest': '${verb}' is not a valid HTTP method.`,
				"SyntaxError",
			);
		}
		if (FORBIDDEN_METHODS.has(verb.toUpperCase())) {
			throw domException(
				`Failed to execute 'open' on 'XMLHttpRequest': '${verb}' HTTP method is unsupported.`,
				"SecurityError",
			);
		}
		if (async === false) {
			throw domException(
				"orbit's XMLHttpRequest is asynchronous only",
				"InvalidAccessError",
			);
		}
		let href: string;
		try {
			href = new URL(String(url)).href;
		} catch {
			throw domException(
				`Failed to execute 'open' on 'XMLHttpRequest': Invalid URL`,
				"SyntaxError",
			);
		}
		this.#cancel();
		this.#method = verb.toUpperCase();
		this.#url = href;
		this.#headers = new StandardHeaders();
		this.#sent = false;
		this.#reset();
		this.#state = OPENED;
		this.#fire("readystatechange");
	}

	setRequestHeader(name: string, value: string): void {
		if (this.#state !== OPENED || this.#sent) {
			throw domException(
				"Failed to execute 'setRequestHeader' on 'XMLHttpRequest': The object's state must be OPENED.",
				"InvalidStateError",
			);
		}
		this.#headers.append(name, value);
	}

	overrideMimeType(_mime: string): void {}

	getResponseHeader(name: string): string | null {
		if (this.#state < HEADERS_RECEIVED) return null;
		return this.#responseHeaders.get(name);
	}

	getAllResponseHeaders(): string {
		if (this.#state < HEADERS_RECEIVED) return "";
		let out = "";
		for (const [k, v] of this.#responseHeaders) out += `${k}: ${v}\r\n`;
		return out;
	}

	send(body?: unknown): void {
		if (this.#state !== OPENED || this.#sent) {
			throw domException(
				"Failed to execute 'send' on 'XMLHttpRequest': The object's state must be OPENED.",
				"InvalidStateError",
			);
		}
		const extracted =
			this.#method === "GET" || this.#method === "HEAD"
				? extractBody(null)
				: extractBody(body);
		if (extracted.type !== null && !this.#headers.has("content-type")) {
			this.#headers.set("content-type", extracted.type);
		}
		this.#sent = true;
		this.#fireProgress("loadstart");
		const text =
			this.#responseType === "" ||
			this.#responseType === "text" ||
			this.#responseType === "json";
		this.#id = track((event, payload) => {
			switch (event) {
				case "httpResponse":
					this.#status = payload.status;
					this.#statusText = payload.statusText;
					this.#responseUrl = payload.url;
					this.#responseHeaders = new StandardHeaders(payload.headers);
					this.#total =
						Number(this.#responseHeaders.get("content-length") ?? 0) || 0;
					this.#state = HEADERS_RECEIVED;
					this.#fire("readystatechange");
					break;
				case "httpData":
					this.#text += payload.text ?? "";
					this.#loaded = payload.loaded ?? this.#loaded;
					this.#loading();
					break;
				case "httpProgress":
					this.#loaded = payload.loaded ?? this.#loaded;
					if (payload.total !== undefined && payload.total >= 0) {
						this.#total = payload.total;
					}
					this.#loading();
					break;
				case "httpComplete": {
					const data = receivedData(payload);
					if (data !== null) {
						if (text) this.#text = dataText(data);
						else this.#bytes = dataBytes(data);
					}
					this.#finish();
					if (this.#state !== DONE) {
						this.#state = DONE;
						this.#fire("readystatechange");
						this.#fireProgress("load");
						this.#fireProgress("loadend");
					}
					break;
				}
				case "httpError":
					this.#finish();
					this.#failed(payload.timeout ? "timeout" : "error");
					break;
			}
		});
		nativeWeb().request(this.#id, {
			method: this.#method,
			url: this.#url,
			headers: [...this.#headers],
			...withBody(extracted),
			mode: text ? "text" : "bytes",
			timeout: Math.max(0, Number(this.timeout) || 0),
			credentials: this.withCredentials,
			redirect: "follow",
		});
	}

	abort(): void {
		const active = this.#cancel();
		if (active) {
			this.#state = DONE;
			this.#status = 0;
			this.#fire("readystatechange");
			this.#fireProgress("abort");
			this.#fireProgress("loadend");
		}
		if (this.#state === DONE) this.#state = UNSENT;
	}

	/** Stops the request in flight, if any; true when there was one. */
	#cancel(): boolean {
		if (this.#id === 0) return false;
		nativeWeb().abort(this.#id);
		this.#finish();
		return true;
	}

	#finish(): void {
		if (this.#id !== 0) release(this.#id);
		this.#id = 0;
	}

	#reset(): void {
		this.#status = 0;
		this.#statusText = "";
		this.#responseUrl = "";
		this.#responseHeaders = new StandardHeaders();
		this.#text = "";
		this.#bytes = null;
		this.#loaded = 0;
		this.#total = 0;
		this.#response = null;
		this.#responseReady = false;
	}

	#loading(): void {
		this.#state = LOADING;
		this.#fire("readystatechange");
		this.#fireProgress("progress");
	}

	#failed(kind: "error" | "timeout"): void {
		this.#reset();
		this.#state = DONE;
		this.#fire("readystatechange");
		this.#fireProgress(kind);
		this.#fireProgress("loadend");
	}

	#fire(type: string): void {
		this.dispatchEvent(new StandardEvent(type));
	}

	#fireProgress(type: string): void {
		this.dispatchEvent(
			new StandardProgressEvent(type, {
				lengthComputable: this.#total > 0,
				loaded: this.#loaded,
				total: this.#total,
			}),
		);
	}

	get [Symbol.toStringTag](): string {
		return "XMLHttpRequest";
	}
}
