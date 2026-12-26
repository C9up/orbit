/**
 * Puts orbit's web APIs on `globalThis` where the engine has none (Hermes
 * started by orbit's own host). Each API is installed only when it is
 * missing, so a browser or React Native keeps its own.
 */

import { installTextDecoder } from "../textDecoder.js";
import { installStandardUrl } from "../url.js";
import { StandardAbortController, StandardAbortSignal } from "./abort.js";
import { atob, btoa } from "./base64.js";
import { StandardBlob, StandardFile } from "./blob.js";
import { standardCrypto } from "./crypto.js";
import { StandardDOMException } from "./domException.js";
import {
	reportError,
	StandardCloseEvent,
	StandardCustomEvent,
	StandardEvent,
	StandardEventTarget,
	StandardMessageEvent,
	StandardProgressEvent,
} from "./events.js";
import { fetch, StandardRequest, StandardResponse } from "./fetch.js";
import { StandardFormData } from "./formData.js";
import { cancelAnimationFrame, requestAnimationFrame } from "./frames.js";
import { StandardHeaders } from "./headers.js";
import { StandardURLSearchParams } from "./searchParams.js";
import { structuredClone } from "./structuredClone.js";
import { StandardWebSocket } from "./webSocket.js";
import { StandardXMLHttpRequest, StandardXMLHttpRequestUpload } from "./xhr.js";

/** Every API installed by name, as `installWebApis` puts them on `globalThis`. */
export const webApis: { readonly [name: string]: unknown } = {
	DOMException: StandardDOMException,
	Event: StandardEvent,
	EventTarget: StandardEventTarget,
	CustomEvent: StandardCustomEvent,
	MessageEvent: StandardMessageEvent,
	CloseEvent: StandardCloseEvent,
	ProgressEvent: StandardProgressEvent,
	AbortController: StandardAbortController,
	AbortSignal: StandardAbortSignal,
	Blob: StandardBlob,
	File: StandardFile,
	URLSearchParams: StandardURLSearchParams,
	Headers: StandardHeaders,
	FormData: StandardFormData,
	Request: StandardRequest,
	Response: StandardResponse,
	fetch,
	XMLHttpRequest: StandardXMLHttpRequest,
	XMLHttpRequestUpload: StandardXMLHttpRequestUpload,
	WebSocket: StandardWebSocket,
	structuredClone,
	btoa,
	atob,
	reportError,
};

/**
 * Installs what is missing; returns the names it installed. The network
 * APIs and `crypto` need the `OrbitWeb` native module (orbit's Android
 * library) when they are called, not when they are installed;
 * `requestAnimationFrame` needs the host's frame primitive and is left out
 * without it.
 */
export function installWebApis(): string[] {
	const installed: string[] = [];
	const missing = (name: string) => Reflect.get(globalThis, name) === undefined;
	for (const [name, value] of Object.entries(webApis)) {
		if (!missing(name)) continue;
		Object.defineProperty(globalThis, name, {
			value,
			writable: true,
			configurable: true,
			enumerable: false,
		});
		installed.push(name);
	}
	// Hermes has btoa and atob, but they throw a plain Error where the web
	// throws an InvalidCharacterError: keep theirs, fail as the web does.
	const codecs: Array<[string, (data: unknown) => string, string]> = [
		["btoa", btoa, "\u0100"],
		["atob", atob, "*"],
	];
	for (const [name, ours, invalid] of codecs) {
		const theirs = Reflect.get(globalThis, name);
		if (typeof theirs !== "function" || theirs === ours) continue;
		if (failsAsTheWebDoes(theirs, invalid)) continue;
		Object.defineProperty(globalThis, name, {
			value: (...args: [data: unknown]) => {
				try {
					return theirs(...args);
				} catch {
					return ours(...args);
				}
			},
			writable: true,
			configurable: true,
			enumerable: false,
		});
		installed.push(name);
	}
	if (installTextDecoder()) installed.push("TextDecoder");
	if (installStandardUrl()) installed.push("URL");
	const crypto: unknown = Reflect.get(globalThis, "crypto");
	if (typeof crypto !== "object" || crypto === null) {
		Reflect.set(globalThis, "crypto", { ...standardCrypto });
		installed.push("crypto");
	} else {
		const { getRandomValues, randomUUID } = standardCrypto;
		if (typeof Reflect.get(crypto, "getRandomValues") !== "function") {
			Object.assign(crypto, { getRandomValues });
			installed.push("crypto.getRandomValues");
		}
		if (typeof Reflect.get(crypto, "randomUUID") !== "function") {
			Object.assign(crypto, { randomUUID });
			installed.push("crypto.randomUUID");
		}
	}
	if (
		missing("requestAnimationFrame") &&
		typeof Reflect.get(globalThis, "__jshostRequestFrame") === "function"
	) {
		Reflect.set(globalThis, "requestAnimationFrame", requestAnimationFrame);
		Reflect.set(globalThis, "cancelAnimationFrame", cancelAnimationFrame);
		installed.push("requestAnimationFrame", "cancelAnimationFrame");
	}
	return installed;
}

function failsAsTheWebDoes(
	codec: (data: unknown) => unknown,
	invalid: string,
): boolean {
	try {
		codec(invalid);
		return false;
	} catch (error) {
		return (
			typeof error === "object" &&
			error !== null &&
			Reflect.get(error, "name") === "InvalidCharacterError"
		);
	}
}
