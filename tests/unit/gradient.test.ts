import { describe, expect, it } from "vitest";
import { linearGradient } from "../../src/gradient.js";

type Rgba = [number, number, number, number];

/** `#rrggbbaa` as the reader orbit hands `linearGradient`. */
function hex(token: string): Rgba | undefined {
	const m = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(
		token,
	);
	if (!m) return undefined;
	return [m[1], m[2], m[3], m[4]].map(
		(x) => Number.parseInt(x ?? "0", 16) / 255,
	) as Rgba;
}

function read(value: string) {
	const out = linearGradient(value, hex);
	if (out === null) return null;
	const n = out.split(" ").map(Number);
	const stops: Array<{ argb: number; at: number }> = [];
	for (let i = 3; i < n.length; i += 2)
		stops.push({ argb: n[i] ?? 0, at: n[i + 1] ?? 0 });
	return { angle: n[0], corner: [n[1], n[2]], stops };
}

const RED = 0xffff0000;
const BLUE = 0xff0000ff;

describe("linearGradient", () => {
	it("goes down by default, and reads sides, corners and angles", () => {
		expect(read("linear-gradient(#ff0000ff, #0000ffff)")).toMatchObject({
			angle: 180,
			corner: [0, 0],
		});
		expect(read("linear-gradient(to right, #ff0000ff, #0000ffff)")?.angle).toBe(
			90,
		);
		expect(read("linear-gradient(to top, #ff0000ff, #0000ffff)")?.angle).toBe(
			0,
		);
		expect(read("linear-gradient(to left, #ff0000ff, #0000ffff)")?.angle).toBe(
			270,
		);
		expect(
			read("linear-gradient(to bottom right, #ff0000ff, #0000ffff)")?.corner,
		).toEqual([1, 1]);
		expect(
			read("linear-gradient(to left top, #ff0000ff, #0000ffff)")?.corner,
		).toEqual([-1, -1]);
		expect(read("linear-gradient(-45deg, #ff0000ff, #0000ffff)")?.angle).toBe(
			-45,
		);
		expect(read("linear-gradient(0.25turn, #ff0000ff, #0000ffff)")?.angle).toBe(
			90,
		);
		expect(read("linear-gradient(100grad, #ff0000ff, #0000ffff)")?.angle).toBe(
			90,
		);
	});

	it("keeps sRGB stops as they are when their alphas are equal", () => {
		expect(
			read("linear-gradient(to right, #ff0000ff, #0000ffff)")?.stops,
		).toEqual([
			{ argb: RED, at: 0 },
			{ argb: BLUE, at: 1 },
		]);
	});

	it("follows oklab between two stops, as Chromium does with `in oklab`", () => {
		const g = read("linear-gradient(to bottom in oklab, #ff0000ff, #0000ffff)");
		expect(g?.stops).toHaveLength(9);
		expect(g?.stops[0]).toEqual({ argb: RED, at: 0 });
		expect(g?.stops[8]).toEqual({ argb: BLUE, at: 1 });
		// Half-way, oklab's red to blue is a violet, not sRGB's dark #800080.
		const mid = g?.stops[4];
		expect(mid?.at).toBe(0.5);
		const argb = mid?.argb ?? 0;
		expect([(argb >>> 16) & 255, (argb >>> 8) & 255, argb & 255]).toEqual([
			140, 83, 162,
		]);
	});

	it("fades to transparent without going grey (premultiplied alpha)", () => {
		const g = read("linear-gradient(#ffffffff, #00000000)");
		const mid = g?.stops[4]?.argb ?? 0;
		expect(mid >>> 24).toBe(128);
		expect(mid & 0xffffff).toBe(0xffffff);
		// The transparent end keeps the hue: the platform's straight alpha
		// would go grey between white and transparent black.
		expect(g?.stops.at(-1)).toEqual({ argb: 0x00ffffff, at: 1 });
	});

	it("turns a transparent stop between two colours into a hard stop of hues", () => {
		const g = read("linear-gradient(in srgb, #ff0000ff, #00000000, #0000ffff)");
		expect(g?.stops.filter((s) => s.argb >>> 24 === 0)).toEqual([
			{ argb: 0x00ff0000, at: 0.5 },
			{ argb: 0x000000ff, at: 0.5 },
		]);
	});

	it("places stops as CSS does: first 0, last 1, never backwards, the rest spread", () => {
		const at = (v: string) =>
			read(v)
				?.stops.filter((s) => [RED, BLUE, 0xff00ff00].includes(s.argb))
				.map((s) => s.at);
		expect(
			at("linear-gradient(#ff0000ff 10%, #00ff00ff, #0000ffff 90%)"),
		).toEqual([0.1, 0.5, 0.9]);
		expect(
			at("linear-gradient(#ff0000ff 60%, #00ff00ff 20%, #0000ffff)"),
		).toEqual([0.6, 0.6, 1]);
		// Two positions make two stops of one colour.
		expect(at("linear-gradient(#ff0000ff 0% 30%, #0000ffff 30%)")).toEqual([
			0, 0.3, 0.3,
		]);
	});

	it("keeps only what the box shows of a line that runs past it", () => {
		const g = read(
			"linear-gradient(to right, #ff0000ff -100%, #0000ffff 100%)",
		);
		expect(g?.stops[0]?.at).toBe(0);
		expect(g?.stops.at(-1)).toEqual({ argb: BLUE, at: 1 });
		// At 0 the line is half-way from red to blue.
		expect(g?.stops[0]?.argb).toBe(0xff800080);
	});

	it("leaves what it does not draw", () => {
		for (const v of [
			"none",
			"url(a.png)",
			"radial-gradient(#ff0000ff, #0000ffff)",
			"linear-gradient(#ff0000ff)",
			"linear-gradient(#ff0000ff, 30%, #0000ffff)",
			"linear-gradient(#ff0000ff 10px, #0000ffff)",
			"linear-gradient(to middle, #ff0000ff, #0000ffff)",
			"linear-gradient(45, #ff0000ff, #0000ffff)",
			`linear-gradient(${Array(40).fill("#ff0000ff").join(", ")})`,
		])
			expect(linearGradient(v, hex), v).toBeNull();
	});
});
