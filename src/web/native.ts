/**
 * The `OrbitWeb` native module the network APIs run on (orbit's Android
 * library, com.c9up.orbit.web.OrbitWebModule, over OkHttp): one listener
 * per event, each event handed to the request or socket its `id` names.
 */

import { nativeModule } from "../modules.js";

/** A request body as it crosses to the native side. */
export type BodySpec =
	| { text: string }
	| { base64: string }
	| { form: FormPartSpec[] };

export type FormPartSpec =
	| { name: string; value: string }
	| { name: string; filename: string; type: string; base64: string }
	| { name: string; filename: string; type: string; uri: string };

export interface RequestSpec {
	method: string;
	url: string;
	headers: Array<[string, string]>;
	body?: BodySpec;
	/**
	 * `whole`: the body in `httpComplete`, as text when it is UTF-8, base64
	 * otherwise. `text`: decoded chunks in `httpData` as they arrive.
	 * `bytes`: `httpProgress` as they arrive, the body in `httpComplete`.
	 */
	mode: "whole" | "text" | "bytes";
	/** Milliseconds for the whole exchange; 0 for none. */
	timeout: number;
	/** Whether the cookie jar takes part. */
	credentials: boolean;
	redirect: "follow" | "error" | "manual";
}

export interface ResponseEvent {
	id: number;
	status: number;
	statusText: string;
	url: string;
	redirected: boolean;
	headers: Array<[string, string]>;
}

export interface DataEvent {
	id: number;
	text?: string;
	base64?: string;
	loaded?: number;
	total?: number;
	message?: string;
	timeout?: boolean;
	protocol?: string;
	extensions?: string;
	code?: number;
	reason?: string;
	clean?: boolean;
}

interface NativeWeb {
	request(id: number, spec: RequestSpec): void;
	abort(id: number): void;
	socketOpen(id: number, url: string, protocols: string[]): void;
	socketSend(id: number, data: { text?: string; base64?: string }): void;
	socketClose(id: number, code: number, reason: string): void;
	randomBytes(count: number): string;
	addListener(event: string, listener: (payload: unknown) => void): unknown;
}

export type Handler = (
	event: string,
	payload: DataEvent & ResponseEvent,
) => void;

const EVENTS = [
	"httpResponse",
	"httpData",
	"httpProgress",
	"httpComplete",
	"httpError",
	"socketOpen",
	"socketMessage",
	"socketClose",
	"socketError",
];

let module: NativeWeb | undefined;
let nextId = 1;
const handlers = new Map<number, Handler>();

/** @internal Tests give their own module. */
export function useNativeWeb(native: NativeWeb | undefined): void {
	module = native;
	if (native !== undefined) listen(native);
}

/** What `OrbitWeb` emits: each event names the request or socket it is for. */
function isWebEvent(payload: unknown): payload is DataEvent & ResponseEvent {
	return (
		typeof payload === "object" &&
		payload !== null &&
		typeof Reflect.get(payload, "id") === "number"
	);
}

function listen(native: NativeWeb): void {
	for (const event of EVENTS) {
		native.addListener(event, (payload) => {
			if (isWebEvent(payload)) handlers.get(payload.id)?.(event, payload);
		});
	}
}

export function nativeWeb(): NativeWeb {
	if (module === undefined) {
		module = nativeModule<NativeWeb>("OrbitWeb");
		listen(module);
	}
	return module;
}

/** A new id whose events reach `handler`, until `release`. */
export function track(handler: Handler): number {
	const id = nextId++;
	handlers.set(id, handler);
	return id;
}

export function release(id: number): void {
	handlers.delete(id);
}
