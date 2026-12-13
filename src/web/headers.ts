/**
 * `Headers`, which Hermes does not have. Names are lowercased; a name given
 * twice holds its values joined by ", ", except `set-cookie`, whose values
 * stay apart (`getSetCookie`). Unlike a browser's, a response's `set-cookie`
 * stays readable: orbit's server connection reads its XSRF token there, as
 * it did on React Native.
 */

type Init =
	| StandardHeaders
	| Iterable<readonly [string, string]>
	| Record<string, string>;

const TOKEN = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;

function name(value: string): string {
	const text = String(value);
	if (!TOKEN.test(text)) {
		throw new TypeError(
			`Failed to execute on 'Headers': Invalid name '${text}'`,
		);
	}
	return text.toLowerCase();
}

/** `raw` trimmed, for the header `key` (already checked, so safe to name). */
function value(key: string, raw: string): string {
	const text = String(raw).replace(/^[\t\n\r ]+|[\t\n\r ]+$/g, "");
	if (/[\0\n\r]/.test(text)) {
		throw new TypeError(
			// The value is left out: it may be a token, and the error reaches the log.
			`Failed to execute on 'Headers': Invalid value for header '${key}'`,
		);
	}
	return text;
}

export class StandardHeaders {
	#map = new Map<string, string[]>();

	constructor(init?: Init) {
		if (init === undefined || init === null) return;
		if (init instanceof StandardHeaders) {
			for (const [k, list] of init.#map) this.#map.set(k, [...list]);
		} else if (typeof init === "object" && Symbol.iterator in init) {
			for (const pair of init as Iterable<readonly [string, string]>) {
				const entry = [...pair];
				if (entry.length !== 2) {
					throw new TypeError(
						"Failed to construct 'Headers': Each header pair must be an iterable [name, value] tuple",
					);
				}
				this.append(String(entry[0]), String(entry[1]));
			}
		} else if (typeof init === "object") {
			for (const key of Object.keys(init)) {
				this.append(key, String((init as Record<string, string>)[key]));
			}
		} else {
			throw new TypeError(
				"Failed to construct 'Headers': The provided value is not of type 'HeadersInit'",
			);
		}
	}

	append(key: string, raw: string): void {
		const k = name(key);
		const list = this.#map.get(k) ?? [];
		list.push(value(k, raw));
		this.#map.set(k, list);
	}

	set(key: string, raw: string): void {
		const k = name(key);
		this.#map.set(k, [value(k, raw)]);
	}

	delete(key: string): void {
		this.#map.delete(name(key));
	}

	has(key: string): boolean {
		return this.#map.has(name(key));
	}

	get(key: string): string | null {
		const list = this.#map.get(name(key));
		return list === undefined ? null : list.join(", ");
	}

	getSetCookie(): string[] {
		return [...(this.#map.get("set-cookie") ?? [])];
	}

	forEach(
		callback: (value: string, key: string, parent: StandardHeaders) => void,
		thisArg?: unknown,
	): void {
		for (const [k, v] of this.entries())
			Reflect.apply(callback, thisArg, [v, k, this]);
	}

	*entries(): IterableIterator<[string, string]> {
		const keys = [...this.#map.keys()].sort();
		for (const k of keys) {
			const list = this.#map.get(k);
			if (list === undefined) continue;
			if (k === "set-cookie") for (const v of list) yield [k, v];
			else yield [k, list.join(", ")];
		}
	}

	*keys(): IterableIterator<string> {
		for (const [k] of this.entries()) yield k;
	}

	*values(): IterableIterator<string> {
		for (const [, v] of this.entries()) yield v;
	}

	[Symbol.iterator](): IterableIterator<[string, string]> {
		return this.entries();
	}

	get [Symbol.toStringTag](): string {
		return "Headers";
	}
}

/** Any headers the caller gave (ours, the platform's, pairs or a record) as a list of pairs. */
export function headerPairs(init: unknown): Array<[string, string]> {
	if (init === undefined || init === null) return [];
	return [...new StandardHeaders(init as Init)];
}
