/**
 * `FormData`, which Hermes does not have. A value is a string or a `File` (a
 * blob given with a name becomes one). As on React Native, it also takes a
 * file of the phone as `{ uri, name, type }`: the upload reads it natively,
 * the bytes never cross into JavaScript (orbit-camera's `appendPicture`).
 */

import { isBlob, type StandardBlob, StandardFile } from "./blob.js";

/** A file of the phone by its `file://` or `content://` URI. */
export interface FilePart {
	uri: string;
	name?: string;
	type?: string;
}

export type FormValue = string | StandardFile | FilePart;

export function isFilePart(value: unknown): value is FilePart {
	return (
		typeof value === "object" &&
		value !== null &&
		typeof Reflect.get(value, "uri") === "string"
	);
}

function entryValue(raw: unknown, filename?: string): FormValue {
	if (isFilePart(raw))
		return filename === undefined
			? raw
			: { uri: raw.uri, name: filename, type: raw.type };
	if (isBlob(raw)) {
		const blob = raw as StandardBlob;
		if (filename === undefined && blob instanceof StandardFile) return blob;
		const named =
			filename ?? (blob instanceof StandardFile ? blob.name : "blob");
		return new StandardFile([blob], named, { type: blob.type });
	}
	return String(raw);
}

export class StandardFormData {
	#list: Array<[string, FormValue]> = [];

	constructor(form?: unknown) {
		if (form !== undefined) {
			throw new TypeError(
				"Failed to construct 'FormData': a form element is not supported here",
			);
		}
	}

	append(name: string, value: unknown, filename?: string): void {
		this.#list.push([String(name), entryValue(value, filename)]);
	}

	set(name: string, value: unknown, filename?: string): void {
		const key = String(name);
		const entry: [string, FormValue] = [key, entryValue(value, filename)];
		const index = this.#list.findIndex(([k]) => k === key);
		if (index < 0) {
			this.#list.push(entry);
			return;
		}
		this.#list[index] = entry;
		this.#list = this.#list.filter(([k], i) => k !== key || i <= index);
	}

	delete(name: string): void {
		const key = String(name);
		this.#list = this.#list.filter(([k]) => k !== key);
	}

	get(name: string): FormValue | null {
		const key = String(name);
		return this.#list.find(([k]) => k === key)?.[1] ?? null;
	}

	getAll(name: string): FormValue[] {
		const key = String(name);
		return this.#list.filter(([k]) => k === key).map(([, v]) => v);
	}

	has(name: string): boolean {
		const key = String(name);
		return this.#list.some(([k]) => k === key);
	}

	forEach(
		callback: (value: FormValue, key: string, parent: StandardFormData) => void,
		thisArg?: unknown,
	): void {
		for (const [k, v] of [...this.#list])
			Reflect.apply(callback, thisArg, [v, k, this]);
	}

	*entries(): IterableIterator<[string, FormValue]> {
		for (const [k, v] of this.#list) yield [k, v];
	}

	*keys(): IterableIterator<string> {
		for (const [k] of this.entries()) yield k;
	}

	*values(): IterableIterator<FormValue> {
		for (const [, v] of this.entries()) yield v;
	}

	[Symbol.iterator](): IterableIterator<[string, FormValue]> {
		return this.entries();
	}

	get [Symbol.toStringTag](): string {
		return "FormData";
	}
}
