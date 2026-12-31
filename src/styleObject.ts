/**
 * A style object (`style=${{ … }}`) on a native element, each value going
 * where its phase starts:
 *
 * - `opacity`, `translateX`, `translateY`, `scale`, `visible` are motion
 *   values: a signal sets one, which the host applies on its next frame, with
 *   no commit at all;
 * - the others go over what the classes give, in the element's own style: a
 *   change patches its node's props, and the host lays out again only for a
 *   layout property.
 *
 * aurora reads and checks the object, by the same rules as in the browser.
 */
import {
	checkStyleValue,
	effect,
	isMotionKey,
	isStyleObject,
	MotionNode,
	type MotionStyle,
	MotionValue,
	readStyleObject,
	type StyleEntry,
} from "@c9up/aurora/core";
import type { Style } from "./node.js";

/** The style object of an element, split by how the host is told. */
export interface StyleObject {
	readonly motion: readonly StyleEntry[];
	readonly box: readonly StyleEntry[];
}

/** Read a `style=${…}` value: null for one that is not an object (its text is ignored). */
export function readStyle(value: unknown): StyleObject | null {
	if (!isStyleObject(value)) return null;
	const entries = readStyleObject(value);
	return {
		motion: entries.filter(([key]) => isMotionKey(key)),
		box: entries.filter(([key]) => !isMotionKey(key)),
	};
}

const now = (source: unknown): unknown =>
	typeof source === "function" ? source() : source;

/** What an inline shorthand replaces: the host reads a side before its shorthand. */
const COVERED: { [shorthand: string]: readonly string[] } = {
	padding: sidesOf("padding"),
	margin: sidesOf("margin"),
	gap: ["rowGap", "columnGap"],
};

function sidesOf(name: string): readonly string[] {
	return ["Horizontal", "Vertical", "Top", "Right", "Bottom", "Left"].map(
		(side) => name + side,
	);
}

/** `box`, the style object's own values over it (reactive). */
export function withBox(box: Style, entries: readonly StyleEntry[]): Style {
	const out: Style = { ...box };
	for (const [key, source] of entries) {
		const value = checkStyleValue(key, now(source));
		if (value === null) continue;
		for (const covered of COVERED[key] ?? []) delete out[covered];
		out[key] = value;
	}
	return out;
}

/**
 * The motion values that drive a style object's motion properties: its own, or
 * one that follows a signal or holds a constant. `rest` is what a property is
 * worth when its value is null.
 */
export function motionOf(
	entries: readonly StyleEntry[],
	rest: (key: string) => number,
	onEnd: (end: () => void) => void,
): MotionStyle {
	const style: MotionStyle = {};
	for (const [key, source] of entries) {
		if (!isMotionKey(key)) continue;
		if (source instanceof MotionNode) {
			style[key] = source;
			continue;
		}
		const read = () => Number(checkStyleValue(key, now(source)) ?? rest(key));
		const value = new MotionValue(rest(key));
		effect(() => value.set(read()));
		onEnd(() => value.dispose());
		style[key] = value;
	}
	return style;
}
