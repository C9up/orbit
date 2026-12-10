/**
 * `URLSearchParams`, which Hermes does not have: the
 * `application/x-www-form-urlencoded` list a URL's query is, as WHATWG's URL
 * standard parses and serializes it.
 */

type Init =
	| string
	| Iterable<readonly [string, string]>
	| Record<string, string>
	| StandardURLSearchParams;

function decode(text: string): string {
	const bytes: number[] = [];
	const plus = text.replace(/\+/g, " ");
	for (let i = 0; i < plus.length; i++) {
		const c = plus.charCodeAt(i);
		if (c === 0x25 && /^[0-9A-Fa-f]{2}$/.test(plus.slice(i + 1, i + 3))) {
			bytes.push(Number.parseInt(plus.slice(i + 1, i + 3), 16));
			i += 2;
		} else if (c < 0x80) {
			bytes.push(c);
		} else {
			const point = plus.codePointAt(i) ?? 0xfffd;
			if (point > 0xffff) i++;
			const encoded = encodeURIComponent(String.fromCodePoint(point));
			for (const hex of encoded.slice(1).split("%"))
				bytes.push(Number.parseInt(hex, 16));
		}
	}
	const Decoder = Reflect.get(globalThis, "TextDecoder") as new () => {
		decode(input: Uint8Array): string;
	};
	return new Decoder().decode(new Uint8Array(bytes));
}

/** The urlencoded serializer: `*-._` and alphanumerics kept, space as `+`. */
function encode(text: string): string {
	return encodeURIComponent(
		text.replace(/[\uD800-\uDFFF]/g, (c, at: number, all: string) => {
			const code = c.charCodeAt(0);
			const next = all.charCodeAt(at + 1);
			const prev = all.charCodeAt(at - 1);
			if (code <= 0xdbff && next >= 0xdc00 && next <= 0xdfff) return c;
			if (code >= 0xdc00 && prev >= 0xd800 && prev <= 0xdbff) return c;
			return "�";
		}),
	)
		.replace(/%20/g, "+")
		.replace(
			/[!'()~]/g,
			(c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`,
		);
}

export class StandardURLSearchParams {
	#list: Array<[string, string]> = [];
	/** Called after each change: a URL's `searchParams` writes back its `search`. */
	#onChange: (() => void) | undefined;

	constructor(init: Init = "", onChange?: () => void) {
		if (typeof init === "string") {
			this.#parse(init.startsWith("?") ? init.slice(1) : init);
		} else if (init instanceof StandardURLSearchParams) {
			this.#list = init.#list.map(([k, v]) => [k, v]);
		} else if (typeof init === "object" && init !== null) {
			if (Symbol.iterator in init) {
				for (const pair of init as Iterable<readonly [string, string]>) {
					const entry = [...pair];
					if (entry.length !== 2) {
						throw new TypeError(
							"Failed to construct 'URLSearchParams': Each query pair must be an iterable [name, value] tuple",
						);
					}
					this.#list.push([String(entry[0]), String(entry[1])]);
				}
			} else {
				for (const key of Object.keys(init)) {
					this.#list.push([key, String((init as Record<string, string>)[key])]);
				}
			}
		} else if (init !== undefined && init !== null) {
			this.#parse(String(init));
		}
		this.#onChange = onChange;
	}

	#parse(query: string): void {
		this.#list = [];
		for (const part of query.split("&")) {
			if (part === "") continue;
			const eq = part.indexOf("=");
			const name = eq < 0 ? part : part.slice(0, eq);
			const value = eq < 0 ? "" : part.slice(eq + 1);
			this.#list.push([decode(name), decode(value)]);
		}
	}

	/** @internal A URL replaces its list when its `search` is set. */
	static reset(params: StandardURLSearchParams, query: string): void {
		params.#parse(query.startsWith("?") ? query.slice(1) : query);
	}

	#changed(): void {
		this.#onChange?.();
	}

	get size(): number {
		return this.#list.length;
	}

	append(name: string, value: string): void {
		this.#list.push([String(name), String(value)]);
		this.#changed();
	}

	delete(name: string, value?: string): void {
		const key = String(name);
		this.#list = this.#list.filter(
			([k, v]) => k !== key || (value !== undefined && v !== String(value)),
		);
		this.#changed();
	}

	get(name: string): string | null {
		const key = String(name);
		return this.#list.find(([k]) => k === key)?.[1] ?? null;
	}

	getAll(name: string): string[] {
		const key = String(name);
		return this.#list.filter(([k]) => k === key).map(([, v]) => v);
	}

	has(name: string, value?: string): boolean {
		const key = String(name);
		return this.#list.some(
			([k, v]) => k === key && (value === undefined || v === String(value)),
		);
	}

	set(name: string, value: string): void {
		const key = String(name);
		const index = this.#list.findIndex(([k]) => k === key);
		if (index < 0) {
			this.#list.push([key, String(value)]);
		} else {
			this.#list[index] = [key, String(value)];
			this.#list = this.#list.filter(([k], i) => k !== key || i <= index);
		}
		this.#changed();
	}

	sort(): void {
		// Stable, by UTF-16 code units, as the standard says.
		this.#list = this.#list
			.map((entry, i) => [entry, i] as const)
			.sort(([a, i], [b, j]) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : i - j))
			.map(([entry]) => entry);
		this.#changed();
	}

	forEach(
		callback: (
			value: string,
			key: string,
			parent: StandardURLSearchParams,
		) => void,
		thisArg?: unknown,
	): void {
		for (const [k, v] of [...this.#list])
			Reflect.apply(callback, thisArg, [v, k, this]);
	}

	*entries(): IterableIterator<[string, string]> {
		for (const [k, v] of this.#list) yield [k, v];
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

	toString(): string {
		return this.#list.map(([k, v]) => `${encode(k)}=${encode(v)}`).join("&");
	}

	get [Symbol.toStringTag](): string {
		return "URLSearchParams";
	}
}
