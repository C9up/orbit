/**
 * `fetch`, `Request` and `Response` over the `OrbitWeb` native module. The
 * promise settles when the headers arrive; the body follows, whole (no
 * `ReadableStream`: `response.body` is null, read it with `text()`,
 * `json()`, `arrayBuffer()`, `bytes()` or `blob()`). Cookies are kept for
 * the app's run unless `credentials: "omit"`. A network failure rejects
 * with a `TypeError`, an abort with the signal's reason.
 */

import { StandardAbortSignal } from "./abort.js";
import { base64ToBytes } from "./base64.js";
import { StandardBlob } from "./blob.js";
import {
	type Data,
	dataBytes,
	dataText,
	type Extracted,
	extractBody,
	withBody,
} from "./body.js";
import { StandardHeaders } from "./headers.js";
import { nativeWeb, release, track } from "./native.js";

type Source = Promise<Data | null> | Data | null;

/** What a method must be: an HTTP token. */
export const METHOD = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;
/** Methods Fetch and XHR refuse, upper-cased. */
export const FORBIDDEN_METHODS = new Set(["CONNECT", "TRACE", "TRACK"]);
const NORMALIZED = new Set([
	"DELETE",
	"GET",
	"HEAD",
	"OPTIONS",
	"POST",
	"PUT",
	"PATCH",
]);

interface AbortLike {
	readonly aborted: boolean;
	readonly reason: unknown;
	addEventListener(
		type: "abort",
		listener: () => void,
		options?: { once?: boolean },
	): void;
	removeEventListener(type: "abort", listener: () => void): void;
}

function isSignal(value: unknown): value is AbortLike {
	return (
		typeof value === "object" &&
		value !== null &&
		typeof Reflect.get(value, "aborted") === "boolean" &&
		typeof Reflect.get(value, "addEventListener") === "function"
	);
}

class Body {
	#source: Source;
	#used = false;
	/** The `content-type` the body gave, kept for `blob()`. */
	protected readonly headersRef: StandardHeaders;

	constructor(source: Source, headers: StandardHeaders) {
		this.#source = source;
		this.headersRef = headers;
	}

	get body(): null {
		return null;
	}

	get bodyUsed(): boolean {
		return this.#used;
	}

	/** @internal */
	static source(body: Body): Source {
		return body.#source;
	}

	async #consume(): Promise<Data | null> {
		if (this.#used)
			throw new TypeError("Body is unusable: Body has already been read");
		this.#used = true;
		return await this.#source;
	}

	async text(): Promise<string> {
		return dataText(await this.#consume());
	}

	async json(): Promise<unknown> {
		return JSON.parse(await this.text());
	}

	async arrayBuffer(): Promise<ArrayBuffer> {
		return dataBytes(await this.#consume()).buffer as ArrayBuffer;
	}

	async bytes(): Promise<Uint8Array> {
		return dataBytes(await this.#consume());
	}

	async blob(): Promise<StandardBlob> {
		const bytes = dataBytes(await this.#consume());
		return new StandardBlob([bytes], {
			type: this.headersRef.get("content-type") ?? "",
		});
	}

	async formData(): Promise<never> {
		await this.#consume();
		throw new TypeError("formData() is not supported by orbit's fetch");
	}
}

function dataOf(extracted: Extracted): Data | null {
	if (extracted.form !== null) {
		throw new TypeError("a FormData body can only be sent, not read back");
	}
	return extracted.data;
}

export interface RequestInit {
	method?: string;
	headers?: unknown;
	body?: unknown;
	signal?: AbortLike | null;
	credentials?: "omit" | "same-origin" | "include";
	redirect?: "follow" | "error" | "manual";
	cache?: string;
	mode?: string;
	referrer?: string;
	referrerPolicy?: string;
	integrity?: string;
	keepalive?: boolean;
}

export class StandardRequest extends Body {
	readonly url: string;
	readonly method: string;
	readonly headers: StandardHeaders;
	readonly signal: AbortLike;
	readonly credentials: "omit" | "same-origin" | "include";
	readonly redirect: "follow" | "error" | "manual";
	readonly cache: string;
	readonly mode: string;
	readonly referrer: string;
	readonly referrerPolicy: string;
	readonly integrity: string;
	readonly keepalive: boolean;
	readonly destination = "";
	/** @internal What the native side sends. */
	readonly extracted: Extracted;

	constructor(
		input: string | { href: string } | StandardRequest,
		init: RequestInit = {},
	) {
		const from = input instanceof StandardRequest ? input : null;
		const raw =
			from !== null
				? from.url
				: typeof input === "string"
					? input
					: String(input);
		let url: string;
		try {
			url = new URL(raw).href;
		} catch {
			throw new TypeError(
				`Failed to construct 'Request': Invalid URL '${raw}'`,
			);
		}
		let method = String(init.method ?? from?.method ?? "GET");
		if (!METHOD.test(method)) {
			throw new TypeError(`'${method}' is not a valid HTTP method.`);
		}
		if (FORBIDDEN_METHODS.has(method.toUpperCase())) {
			throw new TypeError(`'${method}' HTTP method is unsupported.`);
		}
		if (NORMALIZED.has(method.toUpperCase())) method = method.toUpperCase();
		const headers = new StandardHeaders(
			(init.headers ?? from?.headers) as ConstructorParameters<
				typeof StandardHeaders
			>[0],
		);
		let extracted: Extracted = { data: null, form: null, type: null };
		if (init.body !== undefined && init.body !== null) {
			if (method === "GET" || method === "HEAD") {
				throw new TypeError("Request with GET/HEAD method cannot have body.");
			}
			extracted = extractBody(init.body);
			if (extracted.type !== null && !headers.has("content-type")) {
				headers.set("content-type", extracted.type);
			}
		} else if (from !== null) {
			if (from.bodyUsed)
				throw new TypeError(
					"Cannot construct a Request with a Request whose body has already been used.",
				);
			extracted = from.extracted;
		}
		super(extracted.form !== null ? null : extracted.data, headers);
		this.extracted = extracted;
		this.url = url;
		this.method = method;
		this.headers = headers;
		const signal = init.signal ?? from?.signal;
		this.signal = isSignal(signal) ? signal : StandardAbortSignal.signal();
		this.credentials = init.credentials ?? from?.credentials ?? "same-origin";
		this.redirect = init.redirect ?? from?.redirect ?? "follow";
		this.cache = init.cache ?? from?.cache ?? "default";
		this.mode = init.mode ?? from?.mode ?? "cors";
		this.referrer = init.referrer ?? from?.referrer ?? "about:client";
		this.referrerPolicy = init.referrerPolicy ?? from?.referrerPolicy ?? "";
		this.integrity = init.integrity ?? from?.integrity ?? "";
		this.keepalive = init.keepalive ?? from?.keepalive ?? false;
	}

	clone(): StandardRequest {
		if (this.bodyUsed)
			throw new TypeError(
				"Failed to execute 'clone' on 'Request': Request body is already used",
			);
		return new StandardRequest(this);
	}

	get [Symbol.toStringTag](): string {
		return "Request";
	}
}

export interface ResponseInit {
	status?: number;
	statusText?: string;
	headers?: unknown;
}

const REDIRECTS = new Set([301, 302, 303, 307, 308]);
const NULL_BODY = new Set([101, 103, 204, 205, 304]);

export class StandardResponse extends Body {
	readonly status: number;
	readonly statusText: string;
	readonly headers: StandardHeaders;
	readonly type: "basic" | "default" | "error";
	readonly url: string;
	readonly redirected: boolean;

	constructor(
		body?: unknown,
		init: ResponseInit = {},
		meta?: {
			source: Source;
			url: string;
			redirected: boolean;
			type: "basic" | "error";
		},
	) {
		const status = init.status ?? 200;
		if (meta === undefined && (status < 200 || status > 599)) {
			throw new RangeError(
				`Failed to construct 'Response': The status provided (${status}) is outside the range [200, 599].`,
			);
		}
		const headers = new StandardHeaders(
			init.headers as ConstructorParameters<typeof StandardHeaders>[0],
		);
		let source: Source = null;
		if (meta !== undefined) {
			source = meta.source;
		} else if (body !== undefined && body !== null) {
			if (NULL_BODY.has(status)) {
				throw new TypeError("Response with null body status cannot have body");
			}
			const extracted = extractBody(body);
			source = dataOf(extracted);
			if (extracted.type !== null && !headers.has("content-type")) {
				headers.set("content-type", extracted.type);
			}
		}
		super(source, headers);
		this.status = status;
		this.statusText = String(init.statusText ?? "");
		this.headers = headers;
		this.type = meta?.type ?? "default";
		this.url = meta?.url ?? "";
		this.redirected = meta?.redirected ?? false;
	}

	get ok(): boolean {
		return this.status >= 200 && this.status <= 299;
	}

	clone(): StandardResponse {
		if (this.bodyUsed)
			throw new TypeError(
				"Failed to execute 'clone' on 'Response': Response body is already used",
			);
		return new StandardResponse(
			null,
			{
				status: this.status,
				statusText: this.statusText,
				headers: this.headers,
			},
			{
				source: Body.source(this),
				url: this.url,
				redirected: this.redirected,
				type: this.type === "error" ? "error" : "basic",
			},
		);
	}

	static error(): StandardResponse {
		return new StandardResponse(
			null,
			{ status: 0 },
			{
				source: null,
				url: "",
				redirected: false,
				type: "error",
			},
		);
	}

	static redirect(url: string, status = 302): StandardResponse {
		if (!REDIRECTS.has(status))
			throw new RangeError(`Invalid status code ${status}`);
		const location = new URL(String(url)).href;
		return new StandardResponse(null, { status, headers: { location } });
	}

	static json(data: unknown, init: ResponseInit = {}): StandardResponse {
		const text = JSON.stringify(data);
		if (text === undefined)
			throw new TypeError("Value is not JSON serializable");
		const headers = new StandardHeaders(
			init.headers as ConstructorParameters<typeof StandardHeaders>[0],
		);
		if (!headers.has("content-type"))
			headers.set("content-type", "application/json");
		return new StandardResponse(text, { ...init, headers });
	}

	get [Symbol.toStringTag](): string {
		return "Response";
	}
}

/** The body the native side sent at the end: text when it was UTF-8, bytes otherwise. */
export function receivedData(event: {
	text?: string;
	base64?: string;
}): Data | null {
	if (typeof event.text === "string") return { text: event.text };
	if (typeof event.base64 === "string")
		return { bytes: base64ToBytes(event.base64) ?? new Uint8Array(0) };
	return null;
}

export function fetch(
	input: string | { href: string } | StandardRequest,
	init?: RequestInit,
): Promise<StandardResponse> {
	return new Promise((resolve, reject) => {
		const request = new StandardRequest(input, init);
		const { signal } = request;
		if (signal.aborted) {
			reject(signal.reason);
			return;
		}
		let settleBody: ((data: Data | null) => void) | undefined;
		let failBody: ((error: unknown) => void) | undefined;
		let answered = false;
		const fail = (error: unknown) => {
			if (answered) failBody?.(error);
			else reject(error);
			finish();
		};
		const onAbort = () => {
			nativeWeb().abort(id);
			fail(signal.reason);
		};
		const finish = () => {
			release(id);
			signal.removeEventListener("abort", onAbort);
		};
		const id = track((event, payload) => {
			switch (event) {
				case "httpResponse": {
					answered = true;
					const body = new Promise<Data | null>((ok, ko) => {
						settleBody = ok;
						failBody = ko;
					});
					// An unread body that fails must not surface as an unhandled rejection.
					body.catch(() => undefined);
					resolve(
						new StandardResponse(
							null,
							{
								status: payload.status,
								statusText: payload.statusText,
								headers: payload.headers,
							},
							{
								source:
									request.method === "HEAD" || NULL_BODY.has(payload.status)
										? Promise.resolve(null)
										: body,
								url: payload.url,
								redirected: payload.redirected,
								type: "basic",
							},
						),
					);
					break;
				}
				case "httpComplete":
					settleBody?.(receivedData(payload));
					finish();
					break;
				case "httpError":
					fail(
						new TypeError(
							`Failed to fetch: ${payload.message ?? "network error"}`,
						),
					);
					break;
			}
		});
		signal.addEventListener("abort", onAbort, { once: true });
		nativeWeb().request(id, {
			method: request.method,
			url: request.url,
			headers: [...request.headers],
			...withBody(request.extracted),
			mode: "whole",
			timeout: 0,
			credentials: request.credentials !== "omit",
			redirect: request.redirect,
		});
	});
}
