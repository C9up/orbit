/**
 * What floats above the app: a layer over everything, where an element is on
 * screen, and a press outside. Enough to build a menu, a popover, a tooltip
 * or a dialog:
 *
 *     const at = signal(null);
 *     const stop = watchBox("more", (box) => at(box && { x: box.x, y: box.y + box.height }));
 *     const close = overlay(() => html`<div id="menu" role="menu">…</div>`, { at });
 *     const off = onPressOutside(["menu", "more"], () => { off(); stop(); close(); });
 */
import type { TemplateResult } from "@c9up/aurora/renderer";
import {
	afterCommit,
	attentionTo,
	namedNode,
	namedNodes,
	onEveryCommit,
	treeHost,
} from "./commit.js";
import { E_ORBIT_NOT_MOUNTED } from "./errors.js";
import { EXIT_MARGIN, exitOf, turnedBy } from "./finish.js";
import type { NativeNode } from "./node.js";
import { currentPage, viewportSize } from "./page.js";

/** A box in the window, in dp. */
export interface Box {
	x: number;
	y: number;
	/** As laid out: it shows `scale` times as wide, and as high. */
	width: number;
	height: number;
	/** What `scale` on it, and around it, comes to; left out when it is 1. */
	scale?: number;
}

/** Where a layer goes, in the window. */
export interface Place {
	x: number;
	y: number;
	/** As wide as this, instead of as its content. */
	width?: number;
	/** At most this high: what it holds shrinks, and scrolls if it can. */
	maxHeight?: number;
	/**
	 * It closed, and stays laid out: its exit animations play here, and then it
	 * does not show, as without a place.
	 */
	leaving?: boolean;
	/** Custom properties for what it holds: `{ "--room": "320px" }`. */
	vars?: { readonly [name: `--${string}`]: string };
}

export interface OverlayOptions {
	/**
	 * Where the layer's corner is (reactive). `null` while it is not known:
	 * the layer is laid out, so `boxOf` measures it, and does not show. Without
	 * `at` the layer covers the window, and takes every press: a dialog's.
	 */
	at?: () => Place | null;
	/**
	 * What it shows. A layer with the name of one that is closed, and whose exit
	 * still plays, takes its place at once.
	 */
	name?: string;
}

export type OpenLayer = (
	content: () => TemplateResult,
	options: OverlayOptions,
) => () => void;

let revealRow: ((holder: NativeNode, key: unknown) => void) | null = null;

/** @internal What shows a row of the lazy lists right in an element. */
export function setRowRevealer(
	next: (holder: NativeNode, key: unknown) => void,
): void {
	revealRow = next;
}

/**
 * Show `content` above the app and the layers already open, outside of any
 * scroll or clipping, until the function returned is called: in the window the
 * user last did something in, when there are several. It does not
 * close with the component that opened it: call that from its `onUnmount`.
 *
 * What plays an exit animation once closed (`data-closed:animate-out`, its
 * `data-state` set before the call) is seen to the end; nothing presses,
 * focuses or finds it by `id` any more. Call the function again to cut it.
 */
export function overlay(
	content: () => TemplateResult,
	options: OverlayOptions = {},
): () => void {
	const page = currentPage();
	if (!page) throw new E_ORBIT_NOT_MOUNTED();
	return page.open(content, options);
}

type Frame = [x: number, y: number, width: number, height: number];

/** Where nodes were laid out, scrolls left out, asked of the host at once. */
function framesOf(
	nodes: ReadonlyArray<NativeNode | null>,
): Array<Frame | null> {
	const tags = nodes.map((node) => node?.tag ?? -1);
	const frames: unknown = JSON.parse(treeHost().layout(JSON.stringify(tags)));
	return tags.map((_, at) => {
		const frame: unknown = Array.isArray(frames) ? frames[at] : null;
		if (!Array.isArray(frame) || frame.length < 4) return null;
		const [x, y, width, height] = frame.map(Number);
		return [x ?? 0, y ?? 0, width ?? 0, height ?? 0];
	});
}

/** Where nodes show: scrolled, scaled and turned with what is around them. */
function boxesOfAll(
	nodes: ReadonlyArray<NativeNode | null>,
): Array<Box | null> {
	const turned = new Set<NativeNode>();
	for (const node of nodes)
		for (let at = node; at; at = at.parent) if (turnedBy(at)) turned.add(at);
	const around = [...turned];
	const frames = framesOf([...nodes, ...around]);
	const middles = new Map<NativeNode, [x: number, y: number]>();
	around.forEach((node, i) => {
		const frame = frames[nodes.length + i];
		if (!frame) return;
		const [x, y, width, height] = frame;
		middles.set(node, [x + width / 2, y + height / 2]);
	});
	return nodes.map((node, i) => {
		const frame = frames[i];
		if (!node || !frame) return null;
		const [left, top, width, height] = frame;
		// Its middle: the one point a scale and a turn of its own leave alone.
		let [x, y] = [left + width / 2, top + height / 2];
		let scale = 1;
		for (let at: NativeNode | null = node; at; at = at.parent) {
			if (at !== node) y -= at.scrollTop;
			const by = turnedBy(at);
			const middle = middles.get(at);
			if (!by || !middle) continue;
			scale *= by.scale;
			const angle = (by.turn * Math.PI) / 180;
			const [cos, sin] = [Math.cos(angle), Math.sin(angle)];
			const [dx, dy] = [(x - middle[0]) * by.scale, (y - middle[1]) * by.scale];
			x = middle[0] + dx * cos - dy * sin;
			y = middle[1] + dx * sin + dy * cos;
		}
		return {
			x: x - (width * scale) / 2,
			y: y - (height * scale) / 2,
			width,
			height,
			...(scale === 1 ? {} : { scale }),
		};
	});
}

/** @internal `boxOf`, of a node. */
export function boxesOf(node: NativeNode | null): Box | null {
	return node && (boxesOfAll([node])[0] ?? null);
}

/** `boxOf`, of many elements at once: cheaper than one by one. */
export function boxOfEach(ids: readonly string[]): Array<Box | null> {
	return boxesOfAll(namedNodes(ids));
}

/**
 * Where the element with this `id` is in the window as of the last commit,
 * what scrolls, scales and turns around it counted, a `motion` that moves it
 * not; null when there is none.
 */
export function boxOf(id: string): Box | null {
	return boxesOf(namedNode(id));
}

/**
 * Scroll the nearest view that scrolls around the element with this `id`, as
 * little as shows it whole: what a list does for the row its arrows are on,
 * when the keyboard stays in a field. Nothing when it shows already.
 *
 * With `key`, the element holds an `each(…, { lazy })`, and it is the row with
 * that key which shows, built if it was not.
 */
export function reveal(id: string, key?: unknown): void {
	const node = namedNode(id);
	if (key !== undefined) {
		if (node) revealRow?.(node, key);
		return;
	}
	let scroller = node?.parent ?? null;
	while (scroller && scroller.viewName !== "RCTScrollView")
		scroller = scroller.parent;
	const [box, seen] = [boxesOf(node), boxesOf(scroller)];
	if (!scroller || !box || !seen) return;
	// Scrolling counts in the view's own dp, however large it shows.
	const above = (box.y - seen.y) / (seen.scale ?? 1);
	const below = above + box.height - seen.height;
	const by = above < 0 ? above : Math.max(0, Math.min(below, above));
	if (by === 0) return;
	scroller.scrollTo(treeHost(), scroller.scrollTop + by);
}

/**
 * Scroll what scrolls in the element with this `id`, itself or the first thing
 * inside, to its end as of the next commit: a log that grows.
 */
export function revealEnd(id: string): void {
	afterCommit(() => {
		const scroller = scrollerIn(id);
		if (scroller) treeHost().scroll(scroller.tag, 0, true);
	});
}

/** How far a scroll view is scrolled, in dp. */
export interface Scroll {
	top: number;
	/** What shows of its content, and all of it. */
	height: number;
	content: number;
}

/** The scroll view in the element with this `id`: itself, or the first inside. */
function scrollerIn(id: string): NativeNode | null {
	const within = (node: NativeNode): NativeNode | null => {
		if (node.viewName === "RCTScrollView") return node;
		for (const child of node.flatChildren()) {
			const found = within(child);
			if (found) return found;
		}
		return null;
	};
	const node = namedNode(id);
	return node && within(node);
}

function scrollState(scroller: NativeNode): Scroll | null {
	const [port, inner] = framesOf([scroller, ...scroller.flatChildren()]);
	if (!port) return null;
	return {
		top: scroller.scrollTop,
		height: port[3],
		content: inner ? inner[1] + inner[3] - port[1] : 0,
	};
}

/**
 * How far what scrolls in the element with this `id`, itself or the first
 * thing inside, is scrolled, as of the last commit; null when nothing does.
 */
export function scrollOf(id: string): Scroll | null {
	const scroller = scrollerIn(id);
	return scroller && scrollState(scroller);
}

/**
 * Scroll it to `y`, no further than its end; `smooth` glides there where the
 * host can.
 */
export function scrollTo(
	id: string,
	y: number,
	options: { smooth?: boolean } = {},
): void {
	const scroller = scrollerIn(id);
	const now = scroller && scrollState(scroller);
	if (!scroller || !now) return;
	const to = Math.max(0, Math.min(y, now.content - now.height));
	scroller.scrollTo(treeHost(), to, options.smooth);
}

/**
 * Call `listener` each time it is scrolled, by the user (`byUser`) or by the
 * app, until the function returned is called.
 */
export function watchScroll(
	id: string,
	listener: (scroll: Scroll, byUser: boolean) => void,
): () => void {
	return attentionTo("scroll", (target) => {
		if (!target || target !== scrollerIn(id)) return;
		const now = scrollState(target);
		if (now) listener(now, target.scrolledByUser);
	});
}

/** The text an element shows, and what it holds; "" when there is none. */
export function textOf(id: string): string {
	const read = (node: NativeNode): string =>
		typeof node.props.text === "string"
			? node.props.text
			: node.flatChildren().map(read).join("");
	const node = namedNode(id);
	return node ? read(node) : "";
}

/**
 * Call `run` once the exit animations in the element with this `id` are over,
 * those its next commit starts; at that commit when there are none, or no such
 * element. The function returned forgets it.
 */
export function afterExit(id: string, run: () => void): () => void {
	let timer: ReturnType<typeof setTimeout> | undefined;
	let cancelled = false;
	afterCommit(() => {
		if (cancelled) return;
		const node = namedNode(id);
		const ms = node ? exitOf(node) : 0;
		if (ms > 0) timer = setTimeout(run, ms + EXIT_MARGIN);
		else run();
	});
	return () => {
		cancelled = true;
		clearTimeout(timer);
	};
}

/**
 * The window's size, in dp (reactive): with several, that of the one the user
 * last did something in.
 */
export function windowSize(): { width: number; height: number } {
	return (currentPage()?.size ?? viewportSize)();
}

/**
 * Tell `listener` where the element with this `id` is: now, and each time it
 * is elsewhere (a commit, a scroll, a window resized), or gone (null). Until
 * the function returned is called.
 */
export function watchBox(
	id: string,
	listener: (box: Box | null) => void,
): () => void {
	let told: string | null = null;
	let stopped = false;
	const look = () => {
		if (stopped) return;
		const box = boxOf(id);
		const now = JSON.stringify(box);
		if (now === told) return;
		told = now;
		listener(box);
	};
	const stops = [onEveryCommit(look), attentionTo("scroll", look)];
	look();
	return () => {
		stopped = true;
		for (const stop of stops) stop();
	};
}

/**
 * Call `listener` when a mouse button goes down anywhere but in the elements
 * with these `ids`: a menu's panel, and the button that opened it. What is
 * under the mouse is pressed all the same. Until the function returned is
 * called. Only a host with a mouse says so (`OrbitHost.states`): on a phone,
 * put a layer that covers the window behind the menu, with a `@click`.
 */
export function onPressOutside(
	ids: readonly string[],
	listener: () => void,
): () => void {
	return attentionTo("down", (target) => {
		for (let at = target; at; at = at.parent)
			if (ids.includes(at.id?.() ?? "")) return;
		listener();
	});
}
