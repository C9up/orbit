/**
 * `structuredClone`, which Hermes does not have: the structured clone
 * algorithm for what an app's state holds (primitives, plain objects,
 * arrays, `Date`, `RegExp`, `Map`, `Set`, `ArrayBuffer`, typed arrays,
 * `DataView`, errors, blobs), shared references and cycles kept. A function,
 * a symbol or a class instance with no clone rule throws a `DataCloneError`.
 */

import { StandardBlob } from "./blob.js";
import { domException } from "./domException.js";

const ERRORS: { [name: string]: ErrorConstructor } = {
	Error,
	EvalError,
	RangeError,
	ReferenceError,
	SyntaxError,
	TypeError,
	URIError,
};

function uncloneable(value: unknown): Error {
	return domException(
		`Failed to execute 'structuredClone': ${String(typeof value === "symbol" ? value.toString() : value)} could not be cloned.`,
		"DataCloneError",
	);
}

/**
 * A data property, as the standard's CreateDataProperty makes it, not an
 * assignment: an own `__proto__` key stays a key, not the copy's prototype.
 */
function define(target: object, key: string, value: unknown): void {
	Object.defineProperty(target, key, {
		value,
		writable: true,
		enumerable: true,
		configurable: true,
	});
}

export function structuredClone<T>(
	...args: [value: T, options?: { transfer?: unknown[] }]
): T {
	const [value] = args;
	if (args.length < 1)
		throw new TypeError("structuredClone requires 1 argument");
	const seen = new Map<unknown, unknown>();

	const clone = (input: unknown): unknown => {
		if (typeof input === "symbol" || typeof input === "function")
			throw uncloneable(input);
		if (typeof input !== "object" || input === null) return input;
		const known = seen.get(input);
		if (known !== undefined) return known;
		const tag = Object.prototype.toString.call(input);
		let out: unknown;
		switch (tag) {
			case "[object Boolean]":
			case "[object Number]":
			case "[object String]":
			case "[object BigInt]":
				out = Object(input.valueOf());
				seen.set(input, out);
				return out;
			case "[object Date]":
				out = new Date((input as Date).getTime());
				seen.set(input, out);
				return out;
			case "[object RegExp]": {
				const re = input as RegExp;
				out = new RegExp(re.source, re.flags);
				seen.set(input, out);
				return out;
			}
			case "[object ArrayBuffer]":
				out = (input as ArrayBuffer).slice(0);
				seen.set(input, out);
				return out;
			case "[object DataView]": {
				const view = input as DataView;
				const buffer = clone(view.buffer) as ArrayBuffer;
				out = new DataView(buffer, view.byteOffset, view.byteLength);
				seen.set(input, out);
				return out;
			}
			case "[object Map]": {
				const map = new Map();
				seen.set(input, map);
				for (const [k, v] of input as Map<unknown, unknown>)
					map.set(clone(k), clone(v));
				return map;
			}
			case "[object Set]": {
				const set = new Set();
				seen.set(input, set);
				for (const v of input as Set<unknown>) set.add(clone(v));
				return set;
			}
			case "[object Error]": {
				const error = input as Error;
				// Own names only: `constructor` or `__proto__` is no error type.
				const Type = Object.hasOwn(ERRORS, error.name)
					? (ERRORS[error.name] as ErrorConstructor)
					: Error;
				const copy = new Type(error.message);
				seen.set(input, copy);
				if (error.stack !== undefined) copy.stack = error.stack;
				if ("cause" in error)
					Object.assign(copy, { cause: clone(error.cause) });
				return copy;
			}
			case "[object Array]": {
				const source = input as unknown[];
				const array: unknown[] = new Array(source.length);
				seen.set(input, array);
				for (const key of Object.keys(source)) {
					define(array, key, clone(Reflect.get(source, key)));
				}
				return array;
			}
		}
		if (ArrayBuffer.isView(input)) {
			const view = input as unknown as {
				buffer: ArrayBuffer;
				byteOffset: number;
				length: number;
				constructor: new (b: ArrayBuffer, o: number, l: number) => unknown;
			};
			const buffer = clone(view.buffer) as ArrayBuffer;
			out = new view.constructor(buffer, view.byteOffset, view.length);
			seen.set(input, out);
			return out;
		}
		if (input instanceof StandardBlob) {
			out = input.slice(0, input.size, input.type);
			seen.set(input, out);
			return out;
		}
		const proto = Object.getPrototypeOf(input);
		if (
			tag !== "[object Object]" ||
			(proto !== Object.prototype && proto !== null)
		) {
			// A class instance: its own enumerable fields, as a browser copies a plain object;
			// a platform object (a promise, a weak map) cannot be cloned.
			if (tag !== "[object Object]") throw uncloneable(input);
		}
		const object: Record<string, unknown> = {};
		seen.set(input, object);
		for (const key of Object.keys(input)) {
			define(object, key, clone(Reflect.get(input, key)));
		}
		return object;
	};

	return clone(value) as T;
}
