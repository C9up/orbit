/** `atob` and `btoa`, and the byte <-> base64 conversions the network APIs use. */

import { domException } from "./domException.js";

const ALPHABET =
	"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const VALUES = new Int16Array(128).fill(-1);
for (let i = 0; i < ALPHABET.length; i++) VALUES[ALPHABET.charCodeAt(i)] = i;

export function bytesToBase64(bytes: Uint8Array): string {
	const at = (index: number) => bytes[index] ?? 0;
	const char = (value: number) => ALPHABET.charAt(value & 63);
	let out = "";
	let i = 0;
	for (; i + 2 < bytes.length; i += 3) {
		const n = (at(i) << 16) | (at(i + 1) << 8) | at(i + 2);
		out += char(n >> 18) + char(n >> 12) + char(n >> 6) + char(n);
	}
	const rest = bytes.length - i;
	if (rest === 1) {
		const n = at(i) << 16;
		out += `${char(n >> 18)}${char(n >> 12)}==`;
	} else if (rest === 2) {
		const n = (at(i) << 16) | (at(i + 1) << 8);
		out += `${char(n >> 18)}${char(n >> 12)}${char(n >> 6)}=`;
	}
	return out;
}

/** The bytes of `text` in base64, or null when it is not base64 (forgiving-base64 decode). */
export function base64ToBytes(text: string): Uint8Array | null {
	let data = text.replace(/[\t\n\f\r ]/g, "");
	if (data.length % 4 === 0) data = data.replace(/==?$/, "");
	if (data.length % 4 === 1 || /[^A-Za-z0-9+/]/.test(data)) return null;
	const out = new Uint8Array(Math.floor((data.length * 3) / 4));
	let buffer = 0;
	let bits = 0;
	let o = 0;
	for (let i = 0; i < data.length; i++) {
		buffer = (buffer << 6) | (VALUES[data.charCodeAt(i)] ?? 0);
		bits += 6;
		if (bits >= 8) {
			bits -= 8;
			out[o++] = (buffer >> bits) & 0xff;
		}
	}
	return out;
}

export function btoa(...args: [data: unknown]): string {
	if (args.length < 1) throw new TypeError("btoa requires 1 argument");
	const [data] = args;
	const text = String(data);
	const bytes = new Uint8Array(text.length);
	for (let i = 0; i < text.length; i++) {
		const code = text.charCodeAt(i);
		if (code > 0xff) {
			throw domException(
				"Failed to execute 'btoa': The string to be encoded contains characters outside of the Latin1 range.",
				"InvalidCharacterError",
			);
		}
		bytes[i] = code;
	}
	return bytesToBase64(bytes);
}

export function atob(...args: [data: unknown]): string {
	if (args.length < 1) throw new TypeError("atob requires 1 argument");
	const [data] = args;
	const bytes = base64ToBytes(String(data));
	if (bytes === null) {
		throw domException(
			"Failed to execute 'atob': The string to be decoded is not correctly encoded.",
			"InvalidCharacterError",
		);
	}
	let out = "";
	for (let i = 0; i < bytes.length; i += 8192) {
		out += String.fromCharCode(...bytes.subarray(i, i + 8192));
	}
	return out;
}
