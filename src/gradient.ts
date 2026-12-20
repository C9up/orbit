/**
 * CSS `linear-gradient()` as the host draws it: one string of numbers,
 *
 *     "<angle> <cornerX> <cornerY> <argb> <offset> <argb> <offset> ..."
 *
 * - `angle` in degrees, CSS's: 0 points up, 90 right, clockwise;
 * - `cornerX`/`cornerY` -1 or 1 for `to <corner>`, whose angle depends on the
 *   box (the gradient line is perpendicular to the diagonal between the two
 *   other corners), 0 otherwise;
 * - stops as unsigned ARGB and an offset along the gradient line, 0 to 1.
 *
 * The platform interpolates between stops in sRGB with straight alpha; CSS
 * interpolates in the gradient's colour space (`in oklab`, Tailwind's) with
 * premultiplied alpha. The stops are given in between, close enough that the
 * platform's straight lines follow CSS's curve.
 */

type Rgba = [number, number, number, number];
type Space = "srgb" | "oklab" | "oklch";

/** Between two stops: CSS's colours this many steps apart. */
const STEPS = 8;
/** Past this many stops the gradient is refused: a style table has a handful. */
const MAX_STOPS = 32;

const SIDES: Record<string, [number, number]> = {
	top: [0, -1],
	bottom: [0, 1],
	left: [-1, 0],
	right: [1, 0],
};

/**
 * The host's string for a `background-image` value, null when it is not a
 * linear gradient orbit draws (`none`, `url()`, a radial gradient, a length
 * position): the box then has no gradient.
 */
export function linearGradient(
	value: string,
	color: (token: string) => Rgba | undefined,
): string | null {
	const m = /^linear-gradient\((.*)\)$/s.exec(value.trim());
	if (!m) return null;
	const args = splitTop(m[1] ?? "", ",");
	if (args.length === 0) return null;
	let angle = 180;
	let corner: [number, number] = [0, 0];
	let space: Space = "srgb";
	const head = parseHead(args[0] ?? "");
	if (head) {
		args.shift();
		angle = head.angle;
		corner = head.corner;
		space = head.space;
	}
	const stops: Array<{ c: Rgba; at: number | null }> = [];
	for (const arg of args) {
		const [token, ...positions] = splitTop(arg, " ");
		if (token === undefined || positions.length > 2) return null;
		const c = color(token);
		// A lone position is an interpolation hint, which orbit does not draw.
		if (!c) return null;
		if (positions.length === 0) stops.push({ c, at: null });
		for (const p of positions) {
			const at = percent(p);
			if (at === null) return null;
			stops.push({ c, at });
		}
	}
	if (stops.length < 2 || stops.length > MAX_STOPS) return null;
	const placed = place(stops);
	const drawn = tint(clip(interpolate(placed, space), space));
	let out = `${round(angle)} ${corner[0]} ${corner[1]}`;
	for (const s of drawn) out += ` ${toArgb(s.c)} ${round(s.at)}`;
	return out;
}

function parseHead(
	arg: string,
): { angle: number; corner: [number, number]; space: Space } | null {
	const words = splitTop(arg, " ");
	let angle: number | null = null;
	let corner: [number, number] = [0, 0];
	let space: Space | null = null;
	for (let i = 0; i < words.length; i++) {
		const w = (words[i] ?? "").toLowerCase();
		if (w === "in") {
			const s = (words[++i] ?? "").toLowerCase();
			space = s === "srgb" || s === "oklch" ? s : "oklab";
			// A hue method (`shorter hue`): oklch takes the shorter way.
			if (words[i + 2]?.toLowerCase() === "hue") i += 2;
		} else if (w === "to") {
			let x = 0;
			let y = 0;
			while (
				i + 1 < words.length &&
				SIDES[(words[i + 1] ?? "").toLowerCase()]
			) {
				const [sx, sy] = SIDES[(words[++i] ?? "").toLowerCase()] ?? [0, 0];
				x ||= sx;
				y ||= sy;
			}
			if (x === 0 && y === 0) return null;
			if (x !== 0 && y !== 0) corner = [x, y];
			else angle = x === 1 ? 90 : x === -1 ? 270 : y === -1 ? 0 : 180;
		} else {
			const a = degrees(w);
			if (a === null) return null;
			angle = a;
		}
	}
	if (angle === null && corner[0] === 0 && space === null) return null;
	return { angle: angle ?? 180, corner, space: space ?? "srgb" };
}

function degrees(w: string): number | null {
	const m = /^(-?\d*\.?\d+)(deg|grad|rad|turn)?$/.exec(w);
	if (!m) return null;
	const n = Number(m[1]);
	switch (m[2]) {
		case "deg":
			return n;
		case "grad":
			return (n * 360) / 400;
		case "rad":
			return (n * 180) / Math.PI;
		case "turn":
			return n * 360;
		default:
			// A bare number is an angle only when it is zero.
			return n === 0 ? 0 : null;
	}
}

function percent(p: string): number | null {
	const m = /^(-?\d*\.?\d+)%$/.exec(p);
	if (m) return Number(m[1]) / 100;
	return p === "0" ? 0 : null;
}

/** CSS's stop fix-up: first 0, last 1, never backwards, the rest spread evenly. */
function place(stops: Array<{ c: Rgba; at: number | null }>): Stop[] {
	const at = stops.map((s) => s.at);
	if (at[0] === null) at[0] = 0;
	if (at[at.length - 1] === null) at[at.length - 1] = 1;
	let max = Number.NEGATIVE_INFINITY;
	for (let i = 0; i < at.length; i++) {
		const v = at[i];
		if (v === null || v === undefined) continue;
		max = Math.max(max, v);
		at[i] = max;
	}
	for (let i = 1; i < at.length; i++) {
		if (at[i] !== null) continue;
		let j = i;
		while (at[j] === null) j++;
		const from = at[i - 1] ?? 0;
		const to = at[j] ?? from;
		for (let k = i; k < j; k++)
			at[k] = from + ((to - from) * (k - i + 1)) / (j - i + 1);
		i = j;
	}
	return stops.map((s, i) => ({ c: s.c, at: at[i] ?? 0 }));
}

type Stop = { c: Rgba; at: number };

function interpolate(stops: Stop[], space: Space): Stop[] {
	const out: Stop[] = [];
	for (let i = 0; i < stops.length; i++) {
		const a = stops[i] as Stop;
		out.push(a);
		const b = stops[i + 1];
		if (!b || b.at <= a.at || same(a.c, b.c)) continue;
		// sRGB with premultiplied alpha differs from the platform's straight
		// alpha only when the two alphas differ.
		if (space === "srgb" && a.c[3] === b.c[3]) continue;
		for (let k = 1; k < STEPS; k++) {
			const t = k / STEPS;
			out.push({ c: mix(a.c, b.c, t, space), at: a.at + (b.at - a.at) * t });
		}
	}
	return out;
}

/**
 * A transparent stop takes the colour of its neighbours: the platform
 * interpolates straight alpha, so a fade to `transparent` (transparent black)
 * would turn grey on its way out, where CSS, premultiplied, keeps the hue.
 * Between two neighbours of different colours, it becomes a hard stop.
 */
function tint(stops: Stop[]): Stop[] {
	const out: Stop[] = [];
	stops.forEach((s, i) => {
		if (s.c[3] > 0) {
			out.push(s);
			return;
		}
		const sides = [stops[i - 1], stops[i + 1]].filter(
			(n): n is Stop => n !== undefined && n.c[3] > 0,
		);
		if (sides.length === 0) out.push(s);
		for (const n of sides) {
			const c: Rgba = [n.c[0], n.c[1], n.c[2], 0];
			const prev = out[out.length - 1];
			if (!prev || prev.at !== s.at || !same(prev.c, c))
				out.push({ c, at: s.at });
		}
	});
	return out;
}

/** The part of the gradient line between 0 and 1, which is all the box shows. */
function clip(stops: Stop[], space: Space): Stop[] {
	const at = (x: number): Rgba => {
		const after = stops.findIndex((s) => s.at >= x);
		if (after <= 0) return (stops[after < 0 ? stops.length - 1 : 0] as Stop).c;
		const a = stops[after - 1] as Stop;
		const b = stops[after] as Stop;
		return mix(a.c, b.c, (x - a.at) / (b.at - a.at), space);
	};
	const first = stops[0] as Stop;
	const last = stops[stops.length - 1] as Stop;
	if (first.at >= 0 && last.at <= 1) return stops;
	const inside = stops.filter((s) => s.at > 0 && s.at < 1);
	return [{ c: at(0), at: 0 }, ...inside, { c: at(1), at: 1 }];
}

function same(a: Rgba, b: Rgba): boolean {
	return a[0] === b[0] && a[1] === b[1] && a[2] === b[2] && a[3] === b[3];
}

/** CSS's colour between `a` and `b` at `t`, premultiplied in `space`. */
function mix(a: Rgba, b: Rgba, t: number, space: Space): Rgba {
	const alpha = a[3] + (b[3] - a[3]) * t;
	if (alpha === 0) return [0, 0, 0, 0];
	const pa = toSpace(a, space);
	const pb = toSpace(b, space);
	if (space === "oklch") {
		// A grey has no hue: it takes the other colour's.
		if (pa[1] < 1e-4) pa[2] = pb[2];
		if (pb[1] < 1e-4) pb[2] = pa[2];
		let dh = pb[2] - pa[2];
		if (dh > 180) dh -= 360;
		else if (dh < -180) dh += 360;
		const l = (pa[0] * a[3] + (pb[0] * b[3] - pa[0] * a[3]) * t) / alpha;
		const c = (pa[1] * a[3] + (pb[1] * b[3] - pa[1] * a[3]) * t) / alpha;
		return fromSpace([l, c, pa[2] + dh * t], alpha, space);
	}
	const v = [0, 1, 2].map(
		(i) =>
			((pa[i] ?? 0) * a[3] + ((pb[i] ?? 0) * b[3] - (pa[i] ?? 0) * a[3]) * t) /
			alpha,
	) as [number, number, number];
	return fromSpace(v, alpha, space);
}

function toSpace(c: Rgba, space: Space): [number, number, number] {
	if (space === "srgb") return [c[0], c[1], c[2]];
	const lab = oklab(c);
	if (space === "oklab") return lab;
	const chroma = Math.hypot(lab[1], lab[2]);
	const hue = (Math.atan2(lab[2], lab[1]) * 180) / Math.PI;
	return [lab[0], chroma, hue < 0 ? hue + 360 : hue];
}

function fromSpace(
	v: [number, number, number],
	alpha: number,
	space: Space,
): Rgba {
	if (space === "srgb") return [v[0], v[1], v[2], alpha];
	let lab = v;
	if (space === "oklch") {
		const h = (v[2] * Math.PI) / 180;
		lab = [v[0], v[1] * Math.cos(h), v[1] * Math.sin(h)];
	}
	const [r, g, b] = fromOklab(lab);
	return [r, g, b, alpha];
}

const toLinear = (c: number) =>
	c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
const fromLinear = (c: number) =>
	c <= 0.0031308
		? 12.92 * c
		: 1.055 * Math.sign(c) * Math.abs(c) ** (1 / 2.4) - 0.055;

function oklab(c: Rgba): [number, number, number] {
	const r = toLinear(c[0]);
	const g = toLinear(c[1]);
	const b = toLinear(c[2]);
	const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
	const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
	const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
	return [
		0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
		1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
		0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
	];
}

function fromOklab([L, a, b]: [number, number, number]): [
	number,
	number,
	number,
] {
	const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
	const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
	const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
	return [
		fromLinear(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
		fromLinear(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
		fromLinear(-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s),
	];
}

function toArgb(c: Rgba): number {
	const byte = (n: number) => Math.max(0, Math.min(255, Math.round(n * 255)));
	return (
		((byte(c[3]) << 24) |
			(byte(c[0]) << 16) |
			(byte(c[1]) << 8) |
			byte(c[2])) >>>
		0
	);
}

function round(n: number): number {
	return Math.round(n * 10000) / 10000;
}

/** Split at top-level `by`, outside parentheses. */
function splitTop(value: string, by: "," | " "): string[] {
	const out: string[] = [];
	let depth = 0;
	let start = 0;
	for (let i = 0; i < value.length; i++) {
		const c = value[i];
		if (c === "(") depth++;
		else if (c === ")") depth--;
		else if (depth === 0 && (by === "," ? c === "," : /\s/.test(c ?? ""))) {
			const part = value.slice(start, i).trim();
			if (part) out.push(part);
			start = i + 1;
		}
	}
	const last = value.slice(start).trim();
	if (last) out.push(last);
	return out;
}
