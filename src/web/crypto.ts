/**
 * `crypto.getRandomValues` and `crypto.randomUUID`, which Hermes does not
 * have: bytes from the platform's secure generator (SecureRandom), through
 * the `OrbitWeb` native module. No `crypto.subtle`.
 */

import { base64ToBytes } from "./base64.js";
import { domException } from "./domException.js";
import { nativeWeb } from "./native.js";

/** The integer arrays the engine has (an engine may lack the BigInt ones). */
const INTEGER_ARRAYS = [
	"Int8Array",
	"Uint8Array",
	"Uint8ClampedArray",
	"Int16Array",
	"Uint16Array",
	"Int32Array",
	"Uint32Array",
	"BigInt64Array",
	"BigUint64Array",
]
	.map((name): unknown => Reflect.get(globalThis, name))
	.filter(
		(Type): Type is abstract new (...args: never[]) => unknown =>
			typeof Type === "function",
	);

export function getRandomValues<T extends ArrayBufferView | null>(array: T): T {
	if (
		!ArrayBuffer.isView(array) ||
		!INTEGER_ARRAYS.some((Type) => array instanceof Type)
	) {
		throw domException(
			"Failed to execute 'getRandomValues' on 'Crypto': The provided ArrayBufferView is of type that is not an integer array type.",
			"TypeMismatchError",
		);
	}
	const view: ArrayBufferView = array;
	if (view.byteLength > 65536) {
		throw domException(
			`Failed to execute 'getRandomValues' on 'Crypto': The ArrayBufferView's byte length (${view.byteLength}) exceeds the number of bytes of entropy available via this API (65536).`,
			"QuotaExceededError",
		);
	}
	if (view.byteLength === 0) return array;
	const bytes = base64ToBytes(nativeWeb().randomBytes(view.byteLength));
	if (bytes === null || bytes.length !== view.byteLength) {
		throw domException("the platform gave no random bytes", "OperationError");
	}
	new Uint8Array(view.buffer, view.byteOffset, view.byteLength).set(bytes);
	return array;
}

export function randomUUID(): string {
	const bytes = getRandomValues(new Uint8Array(16));
	bytes[6] = ((bytes[6] ?? 0) & 0x0f) | 0x40;
	bytes[8] = ((bytes[8] ?? 0) & 0x3f) | 0x80;
	const hex = [...bytes].map((b) => b.toString(16).padStart(2, "0")).join("");
	return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

export const standardCrypto = { getRandomValues, randomUUID };
