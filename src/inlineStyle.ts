/**
 * What an element's own `style` says (`style="…"`, or aurora's `.style="${…}"`),
 * written as the style table writes a class's: the same reader takes both.
 */

const hex = (n: number) =>
	Math.round(Math.min(Math.max(n, 0), 255))
		.toString(16)
		.padStart(2, "0");

const share = (text: string, whole: number) =>
	text.endsWith("%") ? (Number.parseFloat(text) / 100) * whole : Number(text);

function fromHsl(h: number, s: number, l: number): [number, number, number] {
	const a = s * Math.min(l, 1 - l);
	const at = (n: number) => {
		const k = (((n + h / 30) % 12) + 12) % 12;
		return 255 * (l - a * Math.max(-1, Math.min(k - 3, 9 - k, 1)));
	};
	return [at(0), at(8), at(4)];
}

/** `#rgb`, `rgb()`, `hsl()` as `#rrggbbaa`; anything else as it is. */
function color(text: string): string {
	if (text === "transparent") return "#00000000";
	const short = /^#([0-9a-f]{3,4})$/i.exec(text)?.[1];
	if (short) return color(`#${[...short].map((c) => c + c).join("")}`);
	if (/^#[0-9a-f]{6}$/i.test(text)) return `${text}ff`;
	const [, name, inside] = /^(rgb|hsl)a?\(([^()]*)\)$/i.exec(text) ?? [];
	const [a = "", b = "", c = "", alpha = "1"] =
		inside?.split(/[\s,/]+/).filter(Boolean) ?? [];
	if (name === undefined || c === "") return text;
	const rgb =
		name.toLowerCase() === "rgb"
			? [share(a, 255), share(b, 255), share(c, 255)]
			: fromHsl(
					Number.parseFloat(a),
					Number.parseFloat(b) / 100,
					Number.parseFloat(c) / 100,
				);
	const all = [...rgb, share(alpha, 1) * 255];
	return all.every(Number.isFinite) ? `#${all.map(hex).join("")}` : text;
}

/** A gradient's colours, wherever they are in it. */
const COLORS =
	/(?:rgb|hsl)a?\([^()]*\)|#[0-9a-f]{3,8}(?![\w-])|\btransparent\b/gi;

/** Split at the `by` that no parenthesis holds. */
function apart(text: string, by: RegExp): string[] {
	const out = [""];
	let depth = 0;
	for (const c of text) {
		if (c === "(") depth += 1;
		else if (c === ")") depth -= 1;
		if (depth === 0 && by.test(c)) out.push("");
		else out[out.length - 1] += c;
	}
	return out.map((part) => part.trim()).filter(Boolean);
}

/** `transform`'s moves, turn and scale as the properties of their own. */
function transform(value: string): Array<[string, string]> {
	const move = ["0px", "0px"];
	const out: Array<[string, string]> = [];
	for (const part of apart(value, /\s/)) {
		const [, name = "", inside = ""] = /^(\w+)\((.*)\)$/s.exec(part) ?? [];
		const [a = "0px", b = "0px"] = apart(inside, /,/);
		if (name === "translate" || name === "translate3d") {
			move[0] = a;
			move[1] = b;
		} else if (name === "translateX") move[0] = a;
		else if (name === "translateY") move[1] = a;
		else if (name === "rotate") out.push(["rotate", a]);
		else if (name === "scale") out.push(["scale", a]);
	}
	return [["translate", move.join(" ")], ...out];
}

/** The declarations of `style`, in order; what does not read is left out. */
export function inlineDeclarations(style: string): Array<[string, string]> {
	const out: Array<[string, string]> = [];
	for (const one of apart(style, /;/)) {
		const colon = one.indexOf(":");
		if (colon <= 0) continue;
		const name = one.slice(0, colon).trim();
		const value = one
			.slice(colon + 1)
			.replace(/\s*!important\s*$/i, "")
			.trim();
		if (value === "") continue;
		if (name.startsWith("--")) out.push([name, color(value)]);
		else if (/^transform$/i.test(name)) out.push(...transform(value));
		else if (/^background(-image)?$/i.test(name) && value.includes("gradient("))
			out.push(["background-image", value.replace(COLORS, color)]);
		else if (/^background$/i.test(name))
			out.push(["background-color", color(value)]);
		else out.push([name.toLowerCase(), color(value)]);
	}
	return out;
}
