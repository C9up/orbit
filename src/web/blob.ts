/**
 * `Blob` and `File`, which Hermes does not have: bytes held in memory. A part
 * is a string (UTF-8), an `ArrayBuffer`, a view or another blob.
 */

type Part = string | ArrayBuffer | ArrayBufferView | StandardBlob;

const encoder = (): { encode(text: string): Uint8Array } =>
	new (
		Reflect.get(globalThis, "TextEncoder") as new () => {
			encode(text: string): Uint8Array;
		}
	)();

function bytesOf(part: Part): Uint8Array {
	if (typeof part === "string") return encoder().encode(part);
	if (part instanceof StandardBlob) return StandardBlob.bytesOf(part);
	if (part instanceof ArrayBuffer) return new Uint8Array(part.slice(0));
	if (ArrayBuffer.isView(part)) {
		return new Uint8Array(
			part.buffer.slice(part.byteOffset, part.byteOffset + part.byteLength),
		);
	}
	return encoder().encode(String(part));
}

function normalizeType(type: string | undefined): string {
	const value = String(type ?? "");
	return /[^ -~]/.test(value) ? "" : value.toLowerCase();
}

export class StandardBlob {
	readonly type: string;
	#bytes: Uint8Array;

	constructor(parts: Iterable<Part> = [], options: { type?: string } = {}) {
		if (typeof parts !== "object" || parts === null) {
			throw new TypeError(
				"Failed to construct 'Blob': The provided value cannot be converted to a sequence.",
			);
		}
		const chunks = [...parts].map(bytesOf);
		const size = chunks.reduce((sum, chunk) => sum + chunk.length, 0);
		this.#bytes = new Uint8Array(size);
		let at = 0;
		for (const chunk of chunks) {
			this.#bytes.set(chunk, at);
			at += chunk.length;
		}
		this.type = normalizeType(options.type);
	}

	get size(): number {
		return this.#bytes.length;
	}

	slice(start?: number, end?: number, type?: string): StandardBlob {
		const size = this.#bytes.length;
		const clamp = (value: number | undefined, fallback: number) => {
			if (value === undefined) return fallback;
			const n = Math.trunc(Number(value)) || 0;
			return n < 0 ? Math.max(size + n, 0) : Math.min(n, size);
		};
		const from = clamp(start, 0);
		const to = Math.max(clamp(end, size), from);
		return new StandardBlob([this.#bytes.subarray(from, to)], {
			type: type ?? "",
		});
	}

	async arrayBuffer(): Promise<ArrayBuffer> {
		return this.#bytes.slice().buffer;
	}

	async bytes(): Promise<Uint8Array> {
		return this.#bytes.slice();
	}

	async text(): Promise<string> {
		const Decoder = Reflect.get(globalThis, "TextDecoder") as new () => {
			decode(input: Uint8Array): string;
		};
		return new Decoder().decode(this.#bytes);
	}

	get [Symbol.toStringTag](): string {
		return "Blob";
	}

	/** @internal The blob's own bytes, not a copy. */
	static bytesOf(blob: StandardBlob): Uint8Array {
		return blob.#bytes;
	}
}

export class StandardFile extends StandardBlob {
	readonly name: string;
	readonly lastModified: number;
	readonly webkitRelativePath = "";

	constructor(
		...args: [
			parts: Iterable<Part>,
			name: string,
			options?: { type?: string; lastModified?: number },
		]
	) {
		const [parts, name, options = {}] = args;
		super(parts, options);
		if (args.length < 2) {
			throw new TypeError("Failed to construct 'File': 2 arguments required.");
		}
		this.name = String(name);
		this.lastModified = options.lastModified ?? Date.now();
	}

	override get [Symbol.toStringTag](): string {
		return "File";
	}
}

/** Any blob: ours, or the platform's when it has one (for `instanceof` checks). */
export function isBlob(value: unknown): value is StandardBlob {
	if (value instanceof StandardBlob) return true;
	const Platform: unknown = Reflect.get(globalThis, "Blob");
	return typeof Platform === "function" && value instanceof Platform;
}
