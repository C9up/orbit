import { type Signal, signal, untrack } from "@c9up/aurora/core";
import { colorToArgb } from "./color.js";
import type { OrbitHost } from "./host.js";
import { currentHost } from "./host.js";
import type { KeyHandlers } from "./keys.js";
import { effect } from "./page.js";
import type { Place } from "./styles.js";

/**
 * The tree orbit keeps in JS: one node per native element, with the props
 * the host lays out and draws. Signals write props straight into it; a commit
 * sends only what changed (see `commit.ts`).
 */

export type Style = { [key: string]: string | number };
export type Props = { [key: string]: unknown };
export type Handler = (type: string, payload: unknown) => void;
type Value<T> = T | (() => T);

const COLOR_KEYS = new Set([
	"backgroundColor",
	"color",
	"borderColor",
	"shadowColor",
	"placeholderColor",
]);

// Tags the host keys its views by. Even numbers from 2^30, out of the way of
// anything else that might share a surface.
let nextTag = 1 << 30;

function allocateTag(): number {
	nextTag += 2;
	return nextTag;
}

/** Style as the host reads it: flattened, colours as ARGB integers. */
export function flatten(style: Style): Props {
	const out: Props = {};
	for (const [key, value] of Object.entries(style)) {
		out[key] =
			COLOR_KEYS.has(key) && typeof value === "string"
				? colorToArgb(value)
				: value;
	}
	// Android draws every text in one family, and is not told.
	if (style.fontFamily === "monospace" && currentHost().semantics === true)
		out.mono = true;
	return out;
}

/** Counts the changes of which nodes there are, not of what they say. */
let structure = 0;

const NOWHERE: Place = { index: 0, count: 1, typeIndex: 0, typeCount: 1 };

/** Where an element stands among its siblings, for the styles that ask. */
export class Placed {
	readonly #at = signal(NOWHERE, {
		equals: (a, b) =>
			a.index === b.index &&
			a.count === b.count &&
			a.typeIndex === b.typeIndex &&
			a.typeCount === b.typeCount,
	});
	node: NativeNode | null = null;
	constructor(readonly tag: string) {}

	read(): Place {
		asked.add(this);
		return this.#at();
	}
	set(at: Place): void {
		this.#at(at);
	}
}

const asked = new Set<Placed>();
let settled = -1;

/** An element is gone: its place is no longer told. */
export function forgetPlace(placed: Placed): void {
	asked.delete(placed);
}

/** What an element holds, for the styles that ask (`:has()`). */
export class Held<T> {
	readonly #inside = new Set<T>();
	#version: Signal<number> | null = null;

	read(): Iterable<T> {
		this.#version ??= signal(0);
		this.#version();
		return this.#inside;
	}
	add(one: T): void {
		this.#inside.add(one);
		if (this.#version) changed.add(this);
	}
	remove(one: T): void {
		if (this.#inside.delete(one) && this.#version) changed.add(this);
	}
	/** Tell those that asked. */
	settle(): void {
		const version = this.#version;
		version?.(untrack(() => version()) + 1);
	}
}

const changed = new Set<Held<unknown>>();

/** Tell the elements that asked where they stand, or what they hold, if it changed. */
export function settlePlaces(): void {
	// What a place changes may add nodes in turn; a loop of it ends here.
	for (let round = 0; round < 4; round += 1) {
		if (settled === structure && changed.size === 0) return;
		const held = [...changed];
		changed.clear();
		for (const one of held) one.settle();
		if (settled === structure) continue;
		settled = structure;
		const parents = new Map<NativeNode, NativeNode[]>();
		for (const placed of asked) {
			const { node } = placed;
			const parent = node?.parent;
			if (!node || !parent) continue;
			let all = parents.get(parent);
			if (!all) {
				all = parent
					.flatChildren()
					.filter((child) => child.placed || child.standsFor > 0);
				parents.set(parent, all);
			}
			const alike = all.filter((child) => child.placed?.tag === placed.tag);
			// The rows a lazy list has not built count, as ones like their
			// neighbours: the last one built is not the list's last.
			const index = all.indexOf(node);
			let [before, after] = [0, 0];
			all.forEach((child, i) => {
				if (i < index) before += child.standsFor;
				else after += child.standsFor;
			});
			const built = all.filter((child) => child.placed);
			placed.set({
				index: before + built.indexOf(node),
				count: before + built.length + after,
				typeIndex: before + alike.indexOf(node),
				typeCount: before + alike.length + after,
			});
		}
	}
}

/** Called whenever a node below `from` changed: the commit walks this path. */
let onDirty: () => void = () => {};

export function setDirtyListener(listener: () => void): void {
	onDirty = listener;
}

function markChildrenDirty(from: NativeNode | null): void {
	for (let p = from; p && !p.childrenDirty; p = p.parent)
		p.childrenDirty = true;
	onDirty();
}

/** A run of children that a reactive slot replaces wholesale. */
export class Region {
	parent: NativeNode | null = null;
	items: Child[] = [];

	set(items: Child[]): void {
		this.items = items;
		structure += 1;
		for (const item of items) adopt(item, this.parent);
		markChildrenDirty(this.parent);
	}
}

export type Child = NativeNode | Region;

function adopt(child: Child, parent: NativeNode | null): void {
	child.parent = parent;
	if (child instanceof Region)
		for (const item of child.items) adopt(item, parent);
}

function flattenInto(
	children: readonly Child[],
	out: NativeNode[],
): NativeNode[] {
	for (const child of children) {
		if (child instanceof Region) flattenInto(child.items, out);
		else out.push(child);
	}
	return out;
}

/** The states of an element that styles may test, as CSS names them. */
export const STATES = [
	"hover",
	"active",
	"focus",
	"focus-visible",
	"focus-within",
] as const;
export type State = (typeof STATES)[number];

/** An element's states, each a signal once something reads it. */
export class States {
	readonly #on = new Set<State>();
	readonly #signals = new Map<State, Signal<boolean>>();
	/** Some style or cursor reads one. */
	get asked(): boolean {
		return this.#signals.size > 0;
	}
	/** The mouse's shape over the element (reactive), when it asks for one. */
	cursor: (() => string | undefined) | null = null;

	read(state: State): boolean {
		let on = this.#signals.get(state);
		if (!on) {
			on = signal(this.#on.has(state));
			this.#signals.set(state, on);
		}
		return on();
	}

	set(state: State, on: boolean): void {
		if (on) this.#on.add(state);
		else this.#on.delete(state);
		this.#signals.get(state)?.(on);
	}
}

/** What `@mouseenter` and `@mouseleave` are given. */
export interface MouseCrossing {
	type: string;
	/** False when the element moved (a scroll, a commit), not the mouse. */
	moved: boolean;
}

/** `@mouseenter` and `@mouseleave`, on a host that has a mouse. */
export interface MouseHandlers {
	mouseenter?: (event: MouseCrossing) => void;
	mouseleave?: (event: MouseCrossing) => void;
}

/** What `@dragenter`, `@dragleave` and `@drop` are given: files from elsewhere. */
export class FileDrag {
	defaultPrevented = false;
	/** @internal */
	stopped = false;
	readonly dataTransfer: {
		readonly types: readonly string[];
		/** Known once they are dropped, as in a browser. */
		readonly files: readonly File[];
		dropEffect: string;
	};

	constructor(
		readonly type: "dragenter" | "dragleave" | "drop",
		/** Where in the window, in dp. */
		readonly clientX: number,
		readonly clientY: number,
		files: readonly File[] = [],
	) {
		this.dataTransfer = { types: ["Files"], files, dropEffect: "copy" };
	}

	/** For code shared with a browser: orbit does nothing itself with a drop. */
	preventDefault(): void {
		this.defaultPrevented = true;
	}

	stopPropagation(): void {
		this.stopped = true;
	}
}

/**
 * Files dragged over an element, on a host that tells. Each element is entered
 * and left once, whatever it holds; a drop goes up from the deepest.
 */
export type DragHandlers = {
	[type in FileDrag["type"]]?: (event: FileDrag) => void;
};

/**
 * What `@wheel` is given: a scroll sideways, one with Ctrl (a trackpad's pinch
 * too) or one nothing under the pointer took, in dp.
 */
export interface WheelMove {
	readonly type: "wheel";
	readonly deltaX: number;
	readonly deltaY: number;
	/** Where the pointer is, in the window. */
	readonly pageX: number;
	readonly pageY: number;
	readonly ctrlKey: boolean;
	readonly shiftKey: boolean;
	readonly metaKey: boolean;
	preventDefault(): void;
}

/** What `@contextmenu` is given: the right button, or the keyboard's menu key. */
export class MenuPress {
	readonly type = "contextmenu";
	defaultPrevented = false;
	/** @internal */
	stopped = false;

	/** Where in the window, in dp. */
	constructor(
		readonly clientX: number,
		readonly clientY: number,
	) {}

	/** For code shared with a browser: orbit shows no menu of its own there. */
	preventDefault(): void {
		this.defaultPrevented = true;
	}

	stopPropagation(): void {
		this.stopped = true;
	}
}

/** `@focus` and `@blur`, of an element that is no field. */
export interface FocusHandlers {
	focus?: (event: { type: string }) => void;
	blur?: (event: { type: string }) => void;
	/** The same of what the element holds, itself counted, as they bubble. */
	focusin?: (event: { type: string }) => void;
	focusout?: (event: { type: string }) => void;
}

export class NativeNode {
	readonly tag = allocateTag();
	parent: NativeNode | null = null;
	/** Props changed since the last commit, or null. */
	pendingProps: Props | null = null;
	/** Something below this node changed since the last commit. */
	childrenDirty = false;
	onEvent: Handler | null = null;
	/** `@keydown`, `@keyup`. */
	keys: KeyHandlers | null = null;
	focusing: FocusHandlers | null = null;
	mouse: MouseHandlers | null = null;
	contextmenu: ((event: MenuPress) => void) | null = null;
	drag: DragHandlers | null = null;
	wheel: ((event: WheelMove) => void) | null = null;
	/** Its `id` attribute (reactive), if it has one. */
	id: (() => string | null) | null = null;
	/** A checkbox or a radio button: what a press on it does. */
	toggle: (() => void) | null = null;
	/** A closed layer, which shows until its exit animations are over. */
	leaving = false;
	/** A `<select>`: a label may name it. */
	select = false;
	/** A scroll view's offset (dp), as last heard from the host. */
	scrollTop = 0;

	/** Its last scroll was the user's, not the app's. */
	scrolledByUser = false;

	/**
	 * Scroll this scroll view to `y` dp; the host tells of it later. `smooth`
	 * glides there, on a host that can.
	 */
	scrollTo(host: OrbitHost, y: number, smooth = false): void {
		if (host.scrollTo) host.scrollTo(this.tag, y, smooth);
		else host.scroll(this.tag, y - this.scrollTop, false);
		// Under way, it is where the host last said.
		if (!smooth || !host.scrollTo) this.scrollTop = y;
	}
	/** On a host that says them. */
	states: States | null = null;
	/** An element's: a run of text has none. */
	placed: Placed | null = null;
	/** A lazy list's spacer: how many rows it stands for. */
	standsFor = 0;
	/** An image's bytes, sent to the host's memory with the next commit. */
	pendingBytes: Uint8Array | null = null;
	/** A scroll view's offset readers (dp), told on each native scroll. */
	readonly scrollListeners: Array<(y: number) => void> = [];

	constructor(
		readonly viewName: string,
		public props: Props,
		readonly children: Child[],
	) {
		for (const child of children) adopt(child, this);
		structure += 1;
	}

	flatChildren(): NativeNode[] {
		return flattenInto(this.children, []);
	}

	setProps(patch: Props): void {
		// `null` takes a prop away: said of a node not yet sent, or sent anew, a
		// `paddingLeft` of null would be one of 0.
		for (const [key, value] of Object.entries(patch))
			if (value === null) delete this.props[key];
			else this.props[key] = value;
		this.pendingProps = this.pendingProps
			? Object.assign(this.pendingProps, patch)
			: { ...patch };
		markChildrenDirty(this.parent);
	}
}

/** Raw text content, static or signal-backed: the effect patches only `text`. */
export function rawText(content: Value<string>): NativeNode {
	const raw = new NativeNode("RCTRawText", { text: "" }, []);
	if (typeof content === "function") {
		effect(() => raw.setProps({ text: content() }));
		// The first run is the initial content, not a change to send.
		raw.pendingProps = null;
	} else {
		raw.props.text = content;
	}
	return raw;
}
