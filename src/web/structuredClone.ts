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

/** The built-ins cloned by their tag, which holds for a value of another realm too. */
interface Tagged {
	"[object ArrayBuffer]": ArrayBuffer;
	"[object Array]": unknown[];
	"[object DataView]": DataView;
	"[object Date]": Date;
	"[object Error]": Error;
	"[object Map]": Map<unknown, unknown>;
	"[object RegExp]": RegExp;
	"[object Set]": Set<unknown>;
}

function is<K extends keyof Tagged>(
	value: unknown,
	name: K,
	tag: string = Object.prototype.toString.call(value),
): value is Tagged[K] {
	return tag === name;
}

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

	const cloneBuffer = (buffer: ArrayBufferLike): ArrayBuffer => {
		const copy = clone(buffer);
		if (!is(copy, "[object ArrayBuffer]")) throw uncloneable(buffer);
		return copy;
	};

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
		}
		if (is(input, "[object Date]", tag)) {
			out = new Date(input.getTime());
			seen.set(input, out);
			return out;
		}
		if (is(input, "[object RegExp]", tag)) {
			out = new RegExp(input.source, input.flags);
			seen.set(input, out);
			return out;
		}
		if (is(input, "[object ArrayBuffer]", tag)) {
			out = input.slice(0);
			seen.set(input, out);
			return out;
		}
		if (is(input, "[object DataView]", tag)) {
			const buffer = cloneBuffer(input.buffer);
			out = new DataView(buffer, input.byteOffset, input.byteLength);
			seen.set(input, out);
			return out;
		}
		if (is(input, "[object Map]", tag)) {
			const map = new Map();
			seen.set(input, map);
			for (const [k, v] of input) map.set(clone(k), clone(v));
			return map;
		}
		if (is(input, "[object Set]", tag)) {
			const set = new Set();
			seen.set(input, set);
			for (const v of input) set.add(clone(v));
			return set;
		}
		if (is(input, "[object Error]", tag)) {
			// Own names only: `constructor` or `__proto__` is no error type.
			const Type =
				(Object.hasOwn(ERRORS, input.name) ? ERRORS[input.name] : undefined) ??
				Error;
			const copy = new Type(input.message);
			seen.set(input, copy);
			if (input.stack !== undefined) copy.stack = input.stack;
			if ("cause" in input) Object.assign(copy, { cause: clone(input.cause) });
			return copy;
		}
		if (is(input, "[object Array]", tag)) {
			const array: unknown[] = new Array(input.length);
			seen.set(input, array);
			for (const key of Object.keys(input)) {
				define(array, key, clone(Reflect.get(input, key)));
			}
			return array;
		}
		if (ArrayBuffer.isView(input)) {
			const buffer = cloneBuffer(input.buffer);
			const Type: unknown = input.constructor;
			if (typeof Type !== "function") throw uncloneable(input);
			const length: unknown = Reflect.get(input, "length");
			out = Reflect.construct(Type, [buffer, input.byteOffset, length]);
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
