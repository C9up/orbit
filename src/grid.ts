// CSS grid's values, as the host reads them: lengths in dp, `repeat(3, …)`
// written out. What it has no word for (named lines, `subgrid`) is left out.

/** As many tracks, and as far a line, as a grid may ask for. */
const MOST = 1000;

/** Split at the top level: not inside parentheses. */
export type Split = (value: string, by: "," | " ") => string[];
export type Length = (value: string) => number | string | undefined;

function call(value: string, name: string): string | undefined {
	return value.startsWith(`${name}(`) && value.endsWith(")")
		? value.slice(name.length + 1, -1)
		: undefined;
}

function size(value: string, len: Length): string | undefined {
	if (value === "auto" || value === "min-content" || value === "max-content")
		return value;
	if (/^\d*\.?\d+fr$/.test(value)) return value;
	const dp = len(value);
	return dp === undefined ? undefined : String(dp);
}

function track(value: string, split: Split, len: Length): string | undefined {
	const fit = call(value, "fit-content");
	if (fit !== undefined) {
		const most = len(fit.trim());
		return most === undefined ? undefined : `fit-content(${most})`;
	}
	const range = call(value, "minmax");
	if (range === undefined) return size(value, len);
	const [least, most] = split(range, ",").map((part) => size(part, len));
	return least === undefined || most === undefined || least.endsWith("fr")
		? undefined
		: `minmax(${least},${most})`;
}

/**
 * A track list, its tracks separated by spaces; one that fills the width
 * (`repeat(auto-fill, …)`) as `auto-fill(a|b)`. Undefined for what is not one.
 */
export function tracks(
	value: string,
	split: Split,
	len: Length,
): string | undefined {
	if (value === "none") return "";
	const out: string[] = [];
	for (const part of split(value, " ")) {
		// A line's name.
		if (/^\[.*\]$/.test(part)) continue;
		const repeated = call(part, "repeat");
		const [count = "", ...rest] =
			repeated === undefined ? [] : split(repeated, ",");
		const each = repeated === undefined ? [part] : split(rest.join(","), " ");
		const list: string[] = [];
		for (const one of each) {
			const said = track(one, split, len);
			if (said === undefined) return undefined;
			list.push(said);
		}
		if (count === "auto-fill" || count === "auto-fit") {
			out.push(`${count}(${list.join("|")})`);
			continue;
		}
		const times = repeated === undefined ? 1 : Number(count);
		if (!Number.isInteger(times) || times < 1) return undefined;
		for (let i = 0; i < times && out.length < MOST; i++) out.push(...list);
	}
	return out.slice(0, MOST).join(" ");
}

/** A line of the grid: `3`, `-1`, `span 2`, or `auto`. */
export function line(value: string): string {
	const said = /^(span\s+)?(-?\d+)$/.exec(value.trim());
	const at = Number(said?.[2] ?? 0);
	if (!said || at === 0 || (said[1] && at < 0)) return "auto";
	const held = Math.max(-MOST, Math.min(MOST, at));
	return said[1] ? `span ${held}` : String(held);
}
