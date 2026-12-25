/**
 * How a box is finished: corners of their own, a turn, a scale, and how its
 * changes play. One prop, `finish`, which the platform reads and plays by
 * itself, so that nothing waits for the JS thread. Only a host with
 * `semantics` (a desktop) is sent it; a phone draws boxes as before.
 */
import { effect } from "@c9up/aurora/core";
import { currentHost } from "./host.js";
import type { NativeNode } from "./node.js";

/** A cubic Bézier's two inner points. */
type Ease = [number, number, number, number];

interface Timing {
	ms: number;
	delay: number;
	ease: Ease;
}

/** Dp, and percents of the element's own size: x, then y. */
type Shift = [dpX: number, percentX: number, dpY: number, percentY: number];

export interface Finish {
	/** Top left, top right, bottom right, bottom left. */
	corners?: [number, number, number, number];
	/** The borders' widths, from the top, clockwise, when not all alike. */
	edges?: number[];
	/** `what`: the sum of what plays, `COLORS`… */
	transition?: Timing & { what: number };
	/** The `translate` in the frame, when it plays. */
	shift?: Shift;
	scale?: number;
	/** In degrees. */
	turn?: number;
	animation?: Timing & {
		name: string;
		/** 0: for ever. */
		count: number;
		opacity?: number;
		scale?: number;
		shift?: Shift;
	};
}

const COLORS = 1;
const OPACITY = 2;
const TRANSLATE = 4;
const SHADOW = 8;
const SCALE = 16;
const TURN = 32;
const PLAYED: Record<string, number> = {
	all: COLORS | OPACITY | TRANSLATE | SHADOW | SCALE | TURN,
	"background-color": COLORS,
	"border-color": COLORS,
	"box-shadow": SHADOW,
	opacity: OPACITY,
	rotate: TURN,
	scale: SCALE,
	translate: TRANSLATE,
};

/**
 * The keyframes of a section that closes. It is laid out closed at once, and
 * the platform slides what that moves; `accordion-down`, what opening does.
 */
export const SHUTS = "accordion-up";

/** The animations the platform knows: tw-animate's, and Tailwind's. */
const KEYFRAMES = new Set([
	"enter",
	"exit",
	"spin",
	"pulse",
	"ping",
	"bounce",
	"accordion-down",
	SHUTS,
]);

const EASES: Record<string, Ease> = {
	linear: [0, 0, 1, 1],
	ease: [0.25, 0.1, 0.25, 1],
	"ease-in": [0.42, 0, 1, 1],
	"ease-out": [0, 0, 0.58, 1],
	"ease-in-out": [0.42, 0, 0.58, 1],
};

const CORNERS: Record<string, number> = {
	"border-top-left-radius": 0,
	"border-start-start-radius": 0,
	"border-top-right-radius": 1,
	"border-start-end-radius": 1,
	"border-bottom-right-radius": 2,
	"border-end-end-radius": 2,
	"border-bottom-left-radius": 3,
	"border-end-start-radius": 3,
};

const READ = /^(?:rotate|scale|(?:transition|animation)(?:-\w+)*)$/;

/** Whether `prop` is one of those `finishOf` reads. */
export const finishes = (prop: string): boolean =>
	READ.test(prop) || prop in CORNERS || prop === "border-radius";

const TIME = /^(-?\d*\.?\d+)(ms|s)$/;

function time(text: string | undefined): number | undefined {
	const [, n, unit] = TIME.exec(text ?? "") ?? [];
	return n === undefined ? undefined : Number(n) * (unit === "s" ? 1000 : 1);
}

function ease(text: string | undefined): Ease | undefined {
	const named = EASES[text ?? ""];
	if (named) return named;
	const points = /^cubic-bezier\((.*)\)$/.exec(text ?? "")?.[1]?.split(",");
	const [a, b, c, d] = (points ?? []).map(Number);
	return a === undefined ||
		b === undefined ||
		c === undefined ||
		d === undefined
		? undefined
		: [a, b, c, d];
}

/** A list's first item: `ease 0.1s, …`, a curve's commas kept. */
const firstOf = (text = ""): string =>
	/^(?:[^,(]|\([^)]*\))*/.exec(text)?.[0].trim() ?? "";

function number(text: string | undefined): number | undefined {
	const n = Number.parseFloat(text ?? "");
	if (!Number.isFinite(n)) return undefined;
	return text?.endsWith("%") ? n / 100 : n;
}

/**
 * What the last word of each property `finishes` takes amounts to. `variable`
 * reads a custom property, `length` a length in dp, or else a percentage;
 * `edges` are the borders' widths.
 */
export function finishOf(
	declared: ReadonlyMap<string, string>,
	variable: (name: string) => string | null,
	length: (text: string) => number | string | undefined,
	shift: Shift,
	edges: number[],
): Finish | undefined {
	const out: Finish = {};

	const corners: [number, number, number, number] = [0, 0, 0, 0];
	let own = false;
	const dp = (text: string) => {
		const n = length(text);
		return typeof n === "number" ? n : 0;
	};
	for (const [prop, value] of declared) {
		const corner = CORNERS[prop];
		if (corner !== undefined) {
			corners[corner] = dp(value.split(" ")[0] ?? "");
		} else if (prop === "border-radius") {
			const [a = "0", b = a, c = a, d = b] =
				value.split("/")[0]?.trim().split(/\s+/) ?? [];
			[a, b, c, d].forEach((text, i) => {
				corners[i] = dp(text);
			});
		} else continue;
		own = corners.some((radius) => radius !== corners[0]);
	}
	if (own) out.corners = corners;
	if (edges.some((width) => width !== edges[0])) out.edges = edges;

	const turn = /^(-?[\d.]+)deg$/.exec(declared.get("rotate") ?? "")?.[1];
	if (turn !== undefined && Number(turn) !== 0) out.turn = Number(turn);
	const scale = number(declared.get("scale")?.split(" ")[0]);
	if (scale !== undefined && scale !== 1) out.scale = scale;

	const ms = time(firstOf(declared.get("transition-duration"))) ?? 0;
	const what = (declared.get("transition-property") ?? "")
		.split(",")
		.reduce((sum, name) => sum | (PLAYED[name.trim()] ?? 0), 0);
	if (what !== 0 && ms > 0) {
		out.transition = {
			what,
			ms,
			delay: time(firstOf(declared.get("transition-delay"))) ?? 0,
			ease:
				ease(firstOf(declared.get("transition-timing-function"))) ??
				(EASES.ease as Ease),
		};
		if (what & TRANSLATE) out.shift = shift;
	}

	const words: string[] =
		firstOf(declared.get("animation")).match(/[\w-]+\([^)]*\)|\S+/g) ?? [];
	const name = words.find((word) => KEYFRAMES.has(word));
	const times = words.filter((word) => TIME.test(word));
	const lasts = time(declared.get("animation-duration") ?? times[0]) ?? 0;
	if (name !== undefined && lasts > 0) {
		const animation: Finish["animation"] = {
			name,
			ms: lasts,
			delay: time(declared.get("animation-delay") ?? times[1]) ?? 0,
			ease:
				words.map(ease).find((curve) => curve !== undefined) ??
				(EASES.ease as Ease),
			count: words.includes("infinite")
				? 0
				: Number(words.find((word) => /^\d+$/.test(word)) ?? 1),
		};
		if (name === "enter" || name === "exit") {
			const read = (part: string) => variable(`--tw-${name}-${part}`);
			const side = (part: string): [number, number] => {
				const text = read(part) ?? "0";
				const n = length(text);
				return typeof n === "number"
					? [n, 0]
					: [0, Number.parseFloat(text) || 0];
			};
			animation.opacity = number(read("opacity") ?? "1") ?? 1;
			animation.scale = number(read("scale") ?? "1") ?? 1;
			animation.shift = [...side("translate-x"), ...side("translate-y")];
		}
		out.animation = animation;
	}
	return Object.keys(out).length > 0 ? out : undefined;
}

/** The platform starts an exit a frame or two after it is told of it, in ms. */
export const EXIT_MARGIN = 50;

/** How long the exit animations in `node` last, in ms; 0 when it has none. */
export function exitOf(node: NativeNode): number {
	const { animation } = (node.props.finish ?? {}) as Finish;
	const own =
		animation?.name === "exit" || animation?.name === SHUTS
			? animation.delay + animation.ms * animation.count
			: 0;
	return Math.max(own, ...node.flatChildren().map(exitOf));
}

/** The scale and the turn (in degrees) a node shows with, when it has any. */
export function turnedBy(
	node: NativeNode,
): { scale: number; turn: number } | null {
	const { finish } = node.props;
	if (typeof finish !== "object" || finish === null) return null;
	const [scale, turn] = [
		"scale" in finish ? Number(finish.scale) : 1,
		"turn" in finish ? Number(finish.turn) : 0,
	];
	return scale === 1 && turn === 0 ? null : { scale, turn };
}

/** Keep what only a desktop is told of a node up to date with its style. */
export function bindFinish(
	node: NativeNode,
	name: "finish" | "gradient" | "stack",
	read: () => object | undefined,
): void {
	if (currentHost().semantics !== true) return;
	let sent = "";
	let first = true;
	effect(() => {
		const next = read();
		const text = next === undefined ? "" : JSON.stringify(next);
		if (text !== sent) {
			sent = text;
			// The first is part of the node's creation.
			if (!first) node.setProps({ [name]: next ?? null });
			else if (next) node.props[name] = { ...next };
		}
		first = false;
	});
}
