/** An app's icon in the sizes and the files each system wants, from one PNG. */
import { crc32, deflateSync, inflateSync } from "node:zlib";

const SIGNATURE = Buffer.from("89504e470d0a1a0a", "hex");

/** @typedef {{ size: number, rgba: Buffer }} Icon */

/** A square PNG, 8 bits a channel, as most tools write it. @returns {Icon} */
export function read(png) {
	const bad = (why) => new Error(`the icon ${why}`);
	if (!png.subarray(0, 8).equals(SIGNATURE)) throw bad("is not a PNG");
	const [width, height] = [png.readUInt32BE(16), png.readUInt32BE(20)];
	const [depth, type, , , interlaced] = png.subarray(24, 29);
	const channels = { 2: 3, 6: 4 }[type];
	if (width !== height) throw bad(`is ${width} × ${height}: not a square`);
	if (width < 256) throw bad(`is ${width} px wide: it needs 256, or better 1024`);
	if (depth !== 8 || !channels || interlaced)
		throw bad("must be an RGB or RGBA PNG, 8 bits a channel, not interlaced");
	const data = [];
	for (let at = 8; at < png.length; ) {
		const length = png.readUInt32BE(at);
		if (png.toString("latin1", at + 4, at + 8) === "IDAT")
			data.push(png.subarray(at + 8, at + 8 + length));
		at += length + 12;
	}
	const raw = inflateSync(Buffer.concat(data));
	const stride = width * channels;
	const rgba = Buffer.alloc(width * width * 4, 255);
	let above = Buffer.alloc(stride);
	for (let y = 0; y < height; y++) {
		const from = y * (stride + 1);
		const filter = raw[from];
		const line = raw.subarray(from + 1, from + 1 + stride);
		for (let x = 0; x < stride; x++) {
			const left = x < channels ? 0 : line[x - channels];
			const up = above[x];
			const corner = x < channels ? 0 : above[x - channels];
			line[x] += [
				() => 0,
				() => left,
				() => up,
				() => (left + up) >> 1,
				() => paeth(left, up, corner),
			][filter]();
		}
		for (let x = 0; x < width; x++)
			line.copy(rgba, (y * width + x) * 4, x * channels, (x + 1) * channels);
		above = line;
	}
	return { size: width, rgba };
}

function paeth(left, up, corner) {
	const guess = left + up - corner;
	const [a, b, c] = [left, up, corner].map((near) => Math.abs(guess - near));
	if (a <= b && a <= c) return left;
	return b <= c ? up : corner;
}

/** Smaller, each pixel the mean of those it covers. @returns {Icon} */
export function resize({ size: from, rgba }, size) {
	const out = Buffer.alloc(size * size * 4);
	const by = from / size;
	for (let y = 0; y < size; y++)
		for (let x = 0; x < size; x++) {
			const sum = [0, 0, 0, 0];
			let area = 0;
			for (let v = Math.floor(y * by); v < (y + 1) * by; v++)
				for (let u = Math.floor(x * by); u < (x + 1) * by; u++) {
					const covered =
						(Math.min(v + 1, (y + 1) * by) - Math.max(v, y * by)) *
						(Math.min(u + 1, (x + 1) * by) - Math.max(u, x * by));
					const at = (v * from + u) * 4;
					// What is transparent has no colour to give.
					const alpha = rgba[at + 3] * covered;
					for (let c = 0; c < 3; c++) sum[c] += rgba[at + c] * alpha;
					sum[3] += alpha;
					area += covered;
				}
			const at = (y * size + x) * 4;
			for (let c = 0; c < 3; c++)
				out[at + c] = sum[3] ? Math.round(sum[c] / sum[3]) : 0;
			out[at + 3] = Math.round(sum[3] / area);
		}
	return { size, rgba: out };
}

/** @param {Icon} icon */
export function write({ size, rgba }) {
	const chunk = (name, body) => {
		const out = Buffer.alloc(body.length + 12);
		out.writeUInt32BE(body.length, 0);
		out.write(name, 4, "latin1");
		body.copy(out, 8);
		out.writeUInt32BE(crc32(out.subarray(4, -4)), body.length + 8);
		return out;
	};
	const header = Buffer.from([0, 0, 0, 0, 0, 0, 0, 0, 8, 6, 0, 0, 0]);
	header.writeUInt32BE(size, 0);
	header.writeUInt32BE(size, 4);
	const lines = Buffer.alloc(size * (size * 4 + 1));
	for (let y = 0; y < size; y++)
		rgba.copy(lines, y * (size * 4 + 1) + 1, y * size * 4, (y + 1) * size * 4);
	return Buffer.concat([
		SIGNATURE,
		chunk("IHDR", header),
		chunk("IDAT", deflateSync(lines, { level: 9 })),
		chunk("IEND", Buffer.alloc(0)),
	]);
}

/** PNGs by size, none larger than what was given. */
export function sizes(icon, wanted) {
	const fit = wanted.filter((size) => size <= icon.size);
	return new Map(fit.map((size) => [size, write(resize(icon, size))]));
}

/** Windows' icon file. */
export function ico(icon) {
	const all = [...sizes(icon, [16, 24, 32, 48, 64, 128, 256])];
	const head = Buffer.alloc(6 + 16 * all.length);
	head.writeUInt16LE(1, 2);
	head.writeUInt16LE(all.length, 4);
	let at = head.length;
	for (const [index, [size, png]] of all.entries()) {
		const entry = 6 + 16 * index;
		// 256 is written 0.
		head[entry] = head[entry + 1] = size % 256;
		head.writeUInt16LE(1, entry + 4);
		head.writeUInt16LE(32, entry + 6);
		head.writeUInt32LE(png.length, entry + 8);
		head.writeUInt32LE(at, entry + 12);
		at += png.length;
	}
	return Buffer.concat([head, ...all.map(([, png]) => png)]);
}

/** A Mac's. */
export function icns(icon) {
	const kinds = [
		["icp4", 16],
		["icp5", 32],
		["ic11", 32],
		["ic12", 64],
		["ic07", 128],
		["ic08", 256],
		["ic13", 256],
		["ic09", 512],
		["ic14", 512],
		["ic10", 1024],
	].filter(([, size]) => size <= icon.size);
	const pngs = sizes(icon, [...new Set(kinds.map(([, size]) => size))]);
	const part = (kind, body) => {
		const head = Buffer.alloc(8);
		head.write(kind, 0, "latin1");
		head.writeUInt32BE(body.length + 8, 4);
		return Buffer.concat([head, body]);
	};
	return part(
		"icns",
		Buffer.concat(kinds.map(([kind, size]) => part(kind, pngs.get(size)))),
	);
}
