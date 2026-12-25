/**
 * What `fetch`, `XMLHttpRequest` and `Response` do with a body: turn the
 * caller's (string, bytes, blob, form, search params) into what crosses to
 * the native side, and read a received one as text, bytes or JSON.
 */

import { bytesToBase64 } from "./base64.js";
import { isBlob, StandardBlob } from "./blob.js";
import { isFilePart, StandardFormData } from "./formData.js";
import type { BodySpec, FormPartSpec } from "./native.js";
import { StandardURLSearchParams } from "./searchParams.js";

/** A body held in JavaScript: text, or bytes. */
export type Data = { text: string } | { bytes: Uint8Array };

export interface Extracted {
	data: Data | null;
	form: FormPartSpec[] | null;
	type: string | null;
}

const encoder = (): { encode(text: string): Uint8Array } =>
	new (
		Reflect.get(globalThis, "TextEncoder") as new () => {
			encode(text: string): Uint8Array;
		}
	)();

const decoder = (): { decode(input: Uint8Array): string } =>
	new (
		Reflect.get(globalThis, "TextDecoder") as new () => {
			decode(input: Uint8Array): string;
		}
	)();

function isSearchParams(value: unknown): boolean {
	if (value instanceof StandardURLSearchParams) return true;
	const Platform: unknown = Reflect.get(globalThis, "URLSearchParams");
	return typeof Platform === "function" && value instanceof Platform;
}

function isFormData(value: unknown): value is StandardFormData {
	if (value instanceof StandardFormData) return true;
	const Platform: unknown = Reflect.get(globalThis, "FormData");
	return typeof Platform === "function" && value instanceof Platform;
}

function formParts(form: StandardFormData): FormPartSpec[] {
	const parts: FormPartSpec[] = [];
	for (const [name, value] of form.entries()) {
		if (typeof value === "string") {
			parts.push({ name, value });
		} else if (isFilePart(value)) {
			parts.push({
				name,
				filename: value.name ?? "file",
				type: value.type ?? "application/octet-stream",
				uri: value.uri,
			});
		} else {
			parts.push({
				name,
				filename: value.name,
				type: value.type || "application/octet-stream",
				base64: bytesToBase64(StandardBlob.bytesOf(value)),
			});
		}
	}
	return parts;
}

export function extractBody(body: unknown): Extracted {
	if (body === undefined || body === null)
		return { data: null, form: null, type: null };
	if (typeof body === "string") {
		return {
			data: { text: body },
			form: null,
			type: "text/plain;charset=UTF-8",
		};
	}
	if (isSearchParams(body)) {
		return {
			data: { text: String(body) },
			form: null,
			type: "application/x-www-form-urlencoded;charset=UTF-8",
		};
	}
	if (isFormData(body))
		return { data: null, form: formParts(body), type: null };
	if (isBlob(body)) {
		// Its bytes are not in memory, and are read only by asking.
		if (isFilePart(body))
			throw new TypeError(
				"a file of the user is sent in a FormData, or as its arrayBuffer()",
			);
		const blob = body as StandardBlob;
		return {
			data: { bytes: StandardBlob.bytesOf(blob).slice() },
			form: null,
			type: blob.type === "" ? null : blob.type,
		};
	}
	if (body instanceof ArrayBuffer) {
		return {
			data: { bytes: new Uint8Array(body.slice(0)) },
			form: null,
			type: null,
		};
	}
	if (ArrayBuffer.isView(body)) {
		return {
			data: {
				bytes: new Uint8Array(
					body.buffer.slice(body.byteOffset, body.byteOffset + body.byteLength),
				),
			},
			form: null,
			type: null,
		};
	}
	return {
		data: { text: String(body) },
		form: null,
		type: "text/plain;charset=UTF-8",
	};
}

export function bodySpec(extracted: Extracted): BodySpec | undefined {
	if (extracted.form !== null) return { form: extracted.form };
	const { data } = extracted;
	if (data === null) return undefined;
	return "text" in data
		? { text: data.text }
		: { base64: bytesToBase64(data.bytes) };
}

/** `{ body }` for a request spec, or nothing when there is no body. */
export function withBody(extracted: Extracted): { body?: BodySpec } {
	const body = bodySpec(extracted);
	return body === undefined ? {} : { body };
}

export function dataText(data: Data | null): string {
	if (data === null) return "";
	if ("text" in data)
		return data.text.startsWith("﻿") ? data.text.slice(1) : data.text;
	return decoder().decode(data.bytes);
}

export function dataBytes(data: Data | null): Uint8Array {
	if (data === null) return new Uint8Array(0);
	return "text" in data ? encoder().encode(data.text) : data.bytes.slice();
}
