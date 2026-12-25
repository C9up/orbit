/**
 * A box's `background-image`, when it is a linear gradient. A desktop paints
 * it over the background colour; it is not sent to a phone. The others
 * (radial, conic, `url()`) paint nothing.
 */

/** A colour (as the host takes them), and where it is: a share of the gradient's line, and dp past it. */
export type Stop = [color: number, at?: [share: number, dp: number]];

export interface Gradient {
	/** Clockwise from straight up, in degrees. */
	angle?: number;
	/** To this corner instead: right or left, down or up (1 or -1). */
	corner?: [x: number, y: number];
	/** Mixed in Oklab, as Tailwind's are; else in sRGB. */
	oklab?: true;
	repeats?: true;
	stops: Stop[];
}

const SIDES: { [side: string]: [x: number, y: number] } = {
	top: [0, -1],
	right: [1, 0],
	bottom: [0, 1],
	left: [-1, 0],
};

const TURNS: { [unit: string]: number } = {
	deg: 1,
	grad: 0.9,
	rad: 180 / Math.PI,
	turn: 360,
};

/** Its direction, or null when `words` say none. */
function direction(
	words: readonly string[],
): Pick<Gradient, "angle" | "corner"> | null {
	const [first = "", ...sides] = words;
	if (first === "to") {
		let [x, y] = [0, 0];
		for (const side of sides) {
			const by = SIDES[side];
			if (!by) return null;
			x += by[0];
			y += by[1];
		}
		if (x !== 0 && y !== 0) return { corner: [x, y] };
		return { angle: x === 0 ? (y < 0 ? 0 : 180) : x > 0 ? 90 : 270 };
	}
	const turn = /^(-?[\d.]+)(deg|grad|rad|turn)$/.exec(first);
	if (!turn || sides.length > 0) return null;
	return { angle: Number(turn[1]) * (TURNS[turn[2] ?? ""] ?? 1) };
}

/**
 * Read `value`, its variables replaced; undefined for what is not painted.
 * `split` cuts at the top-level commas or spaces, `color` reads a colour and
 * `length` a length in dp.
 */
export function gradientOf(
	value: string,
	split: (text: string, by: "," | " ") => string[],
	color: (text: string) => number | undefined,
	length: (text: string) => number | undefined,
): Gradient | undefined {
	const whole = /^(repeating-)?linear-gradient\(([\s\S]*)\)$/.exec(
		value.trim(),
	);
	if (!whole) return undefined;
	const parts = split(whole[2] ?? "", ",");
	const out: Gradient = { angle: 180, stops: [] };
	if (whole[1]) out.repeats = true;
	const words = split(parts[0] ?? "", " ");
	const space = words.indexOf("in");
	const towards = direction(space < 0 ? words : words.slice(0, space));
	if (towards?.corner) delete out.angle;
	Object.assign(out, towards);
	if (space >= 0 && words[space + 1] === "oklab") out.oklab = true;
	if (towards || space >= 0) parts.shift();
	for (const part of parts) {
		const [said = "", ...places] = split(part, " ");
		const paint = color(said);
		// A hint between two colours, or what is not one here.
		if (paint === undefined || places.length > 2) return undefined;
		if (places.length === 0) out.stops.push([paint]);
		for (const place of places) {
			const share = /^(-?[\d.]+)%$/.exec(place);
			const dp = share ? 0 : length(place);
			if (dp === undefined) return undefined;
			out.stops.push([paint, [share ? Number(share[1]) / 100 : 0, dp]]);
		}
	}
	return out.stops.length > 1 ? out : undefined;
}
