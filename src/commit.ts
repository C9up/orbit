import { effect, signal, untrack } from "@c9up/aurora/core";
import {
	E_ORBIT_COMMIT_FAILED,
	E_ORBIT_NATIVE,
	E_ORBIT_SVG_VALUE,
	E_ORBIT_TREE_TOO_DEEP,
} from "./errors.js";
import { currentHost, type OrbitHost } from "./host.js";
import { dispatchKey } from "./keys.js";
import {
	FileDrag,
	MenuPress,
	type NativeNode,
	type Props,
	type State,
	setDirtyListener,
} from "./node.js";
import { enterWindowOf, pageOf, viewportSize } from "./page.js";
import { type ErrorListener, report } from "./report.js";

/**
 * Committing the JS tree to the Rust host: one JSON batch per commit over JSI
 * (create, props patch, children, root). Layout, diffing and mounting happen in
 * Rust and on the platform side. Commits are batched to a microtask, so many
 * signal writes in one turn cost one commit.
 */

export interface OrbitReport {
	deleted: number[];
	parseUs: number;
	layoutUs: number;
	diffUs: number;
	measures: number;
	nodes: number;
	/** The layout ran: false when the batch only changed how nodes are drawn. */
	laidOut?: boolean;
	opsBytes: number;
	/** What the host left out of this commit, coded (`E_ORBIT_SVG_VALUE: …`, `E_ORBIT_NATIVE: …`). */
	warnings?: string[];
}

function isReport(value: unknown): value is OrbitReport {
	return (
		typeof value === "object" &&
		value !== null &&
		Array.isArray(Reflect.get(value, "deleted"))
	);
}

/** The codes the host prefixes its messages with, as the errors orbit throws. */
const HOST_CODES = {
	E_ORBIT_TREE_TOO_DEEP,
	E_ORBIT_SVG_VALUE,
	E_ORBIT_NATIVE,
} as const;

/** A coded host message (`E_ORBIT_X: what happened`) as orbit's error for it. */
function hostError(message: string, cause?: unknown): Error | null {
	const at = message.indexOf(": ");
	const code = at < 0 ? "" : message.slice(0, at);
	for (const [name, ErrorClass] of Object.entries(HOST_CODES)) {
		if (name === code)
			return new ErrorClass([message.slice(at + 2)], { cause });
	}
	return null;
}

/**
 * Why the host refused a commit: its `{ "error": … }` report, thrown by the
 * native module as the message of a JS error (or returned, by a host that
 * does not throw).
 */
function refusal(answer: unknown, cause?: unknown): Error {
	let detail = answer;
	if (typeof answer === "string") {
		try {
			detail = JSON.parse(answer);
		} catch {
			detail = answer;
		}
	}
	const message =
		typeof detail === "object" && detail !== null
			? Reflect.get(detail, "error")
			: undefined;
	if (typeof message === "string") {
		const coded = hostError(message, cause);
		if (coded) return coded;
	}
	return new E_ORBIT_COMMIT_FAILED([detail], { cause });
}

/**
 * `text` with every unpaired surrogate replaced by U+FFFD, as
 * `String.prototype.toWellFormed` does (Hermes has none). Half an emoji is
 * ordinary content — `"Ana😀".slice(0, 4)` — and a browser shows it as U+FFFD.
 */
export function toWellFormed(text: string): string {
	let out = "";
	let from = 0;
	for (let i = 0; i < text.length; i++) {
		const unit = text.charCodeAt(i);
		if (unit < 0xd800 || unit > 0xdfff) continue;
		if (unit <= 0xdbff && i + 1 < text.length) {
			const next = text.charCodeAt(i + 1);
			if (next >= 0xdc00 && next <= 0xdfff) {
				i += 1;
				continue;
			}
		}
		out += `${text.slice(from, i)}\ufffd`;
		from = i + 1;
	}
	return from === 0 ? text : out + text.slice(from);
}

const wellFormed = (_key: string, value: unknown): unknown =>
	typeof value === "string" ? toWellFormed(value) : value;

/**
 * The batch as JSON the host reads. `JSON.stringify` writes an unpaired
 * surrogate as a `\ud…` escape (lower-case, per ECMA-262 and Hermes), which
 * the host's strict JSON reader refuses: one cut emoji would fail the whole
 * commit. Only a batch holding such an escape pays for the second pass.
 */
export function serialise(ops: readonly unknown[]): string {
	const json = JSON.stringify(ops);
	return json.includes("\\ud") ? JSON.stringify(ops, wellFormed) : json;
}

/** The mounted nodes that have an `id`. */
const named = new Set<NativeNode>();
const created = new WeakSet<NativeNode>();
const byTag = new Map<number, NativeNode>();
const lastChildren = new WeakMap<NativeNode, number[]>();
const beforeCommitHooks: Array<() => void> = [];
const afterCommitHooks: Array<() => void> = [];
const commitListeners = new Set<() => void>();
let mountedHost: OrbitHost | null = null;

/** Run `listener` after every commit; returns what stops it. */
export function onEveryCommit(listener: () => void): () => void {
	commitListeners.add(listener);
	return () => commitListeners.delete(listener);
}

type Attentive = (target: NativeNode | null) => void;
const attentive = {
	scroll: new Set<Attentive>(),
	down: new Set<Attentive>(),
};

/** Run `listener` after a scroll, or a mouse button going down on `target`. */
export function attentionTo(
	what: keyof typeof attentive,
	listener: Attentive,
): () => void {
	attentive[what].add(listener);
	return () => attentive[what].delete(listener);
}

function attend(what: keyof typeof attentive, target: NativeNode | null): void {
	for (const listener of [...attentive[what]]) listener(target);
}

function isLeaving(node: NativeNode): boolean {
	for (let at: NativeNode | null = node; at; at = at.parent)
		if (at.leaving) return true;
	return false;
}

/** The mounted node with this `id`, the first of them; none in a closed layer. */
export function namedNode(id: string): NativeNode | null {
	for (const node of named)
		if (
			byTag.get(node.tag) === node &&
			untrack(() => node.id?.()) === id &&
			!isLeaving(node)
		)
			return node;
	return null;
}

/** `namedNode`, of many ids at once. */
export function namedNodes(ids: readonly string[]): Array<NativeNode | null> {
	const found = new Map<string, NativeNode | null>(ids.map((id) => [id, null]));
	for (const node of named) {
		const id = untrack(() => node.id?.()) ?? "";
		if (
			found.get(id) === null &&
			byTag.get(node.tag) === node &&
			!isLeaving(node)
		)
			found.set(id, node);
	}
	return ids.map((id) => found.get(id) ?? null);
}

/** The host the mounted tree commits to (layout reads, scrolling). */
export function treeHost(): OrbitHost {
	return mountedHost ?? currentHost();
}

/** Run `hook` as the next commit starts: every effect of this turn has run. */
export function beforeCommit(hook: () => void): void {
	beforeCommitHooks.push(hook);
}

/** Run `hook` once the next commit has reached the host (aurora's onMount timing). */
export function afterCommit(hook: () => void): void {
	afterCommitHooks.push(hook);
}

function sameTags(
	a: readonly number[] | undefined,
	b: readonly number[],
): boolean {
	if (!a || a.length !== b.length) return false;
	for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
	return true;
}

type Bytes = Array<[number, Uint8Array]>;

// Only nodes the commit reaches hand their bytes over: the host drops them
// with the node, so bytes of a node it never saw would stay behind.
function takeBytes(node: NativeNode, bytes: Bytes): void {
	if (node.pendingBytes) {
		bytes.push([node.tag, node.pendingBytes]);
		node.pendingBytes = null;
	}
}

/**
 * What a commit settled in the JS tree before the host answered, so that a
 * batch the host refuses is sent again rather than taken for applied.
 */
interface Sent {
	/** Nodes this batch created. */
	created: NativeNode[];
	/** Patches this batch carried, by node. */
	patched: Array<[NativeNode, Props]>;
	/** Existing nodes whose children this batch walked. */
	walked: NativeNode[];
	/** Whether a subtree was left out for nesting deeper than the host lays out. */
	cut: boolean;
}

/** The levels the host lays out (orbit-host's MAX_DEPTH), the root's included. */
const MAX_DEPTH = 100;

/**
 * The children to send for `node` at `depth` (the root is 1). Below the
 * host's last level they are left out, and the commit goes through: sent,
 * the host would refuse this batch and every one after it, which carries it
 * again. A text's spans count as levels too: the host reads them
 * recursively, and stops at the same depth. A change below the cut walks it
 * again, and reports it again.
 */
function childrenAt(node: NativeNode, depth: number, sent: Sent): NativeNode[] {
	const kids = node.flatChildren();
	if (kids.length === 0 || depth < MAX_DEPTH) return kids;
	sent.cut = true;
	return [];
}

function visit(
	node: NativeNode,
	ops: unknown[],
	bytes: Bytes,
	sent: Sent,
	depth: number,
): void {
	takeBytes(node, bytes);
	if (!created.has(node)) {
		ops.push(["c", node.tag, node.viewName, node.props]);
		created.add(node);
		byTag.set(node.tag, node);
		if (node.id) named.add(node);
		sent.created.push(node);
		node.pendingProps = null;
		const kids = childrenAt(node, depth, sent);
		for (const kid of kids) visit(kid, ops, bytes, sent, depth + 1);
		const tags = kids.map((kid) => kid.tag);
		if (tags.length > 0) ops.push(["k", node.tag, tags]);
		lastChildren.set(node, tags);
		node.childrenDirty = false;
		return;
	}
	if (node.pendingProps) {
		ops.push(["u", node.tag, node.pendingProps]);
		sent.patched.push([node, node.pendingProps]);
		node.pendingProps = null;
	}
	if (node.childrenDirty) {
		sent.walked.push(node);
		const kids = childrenAt(node, depth, sent);
		for (const kid of kids) visit(kid, ops, bytes, sent, depth + 1);
		const tags = kids.map((kid) => kid.tag);
		if (!sameTags(lastChildren.get(node), tags)) {
			ops.push(["k", node.tag, tags]);
			lastChildren.set(node, tags);
		}
		node.childrenDirty = false;
	}
}

/**
 * The host refused the batch: nothing it carried counts as applied. Created
 * nodes are created again, patches sent again, and every children list the
 * batch walked is sent again whole — the host may have applied part of the
 * batch before it refused, so a list it holds is not known any more.
 */
function unsend(sent: Sent): void {
	for (const node of sent.created) {
		created.delete(node);
		byTag.delete(node.tag);
		named.delete(node);
		lastChildren.delete(node);
		node.childrenDirty = true;
	}
	for (const [node, patch] of sent.patched) {
		node.pendingProps = node.pendingProps
			? Object.assign(patch, node.pendingProps)
			: patch;
	}
	for (const node of sent.walked) {
		lastChildren.delete(node);
		node.childrenDirty = true;
	}
}

/** How many commit reports a root keeps: one per commit would grow for ever. */
const REPORTS_KEPT = 64;

export class Root {
	readonly #host: OrbitHost;
	readonly #tree: NativeNode;
	#scheduled = false;
	#rootSent = false;
	#remount = false;
	/** The last commits' reports, newest last (development and benchmarks). */
	readonly reports: OrbitReport[] = [];

	constructor(host: OrbitHost, tree: NativeNode) {
		this.#host = host;
		this.#tree = tree;
	}

	schedule(): void {
		if (this.#scheduled) return;
		this.#scheduled = true;
		void Promise.resolve().then(() => {
			// A synchronous flush() may already have committed this batch.
			if (this.#scheduled) this.commitOrReport();
		});
	}

	/** Commit what changed now, instead of at the end of the turn. */
	flush(): OrbitReport {
		return this.commit();
	}

	/** Commit now what waits for the end of the turn, if anything does. */
	settle(): void {
		if (this.#scheduled) this.commitOrReport();
	}

	/**
	 * A commit nobody waits on (scheduled, or after the window resized): a
	 * refusal goes to `mount`'s `onError` instead of out of a microtask or a
	 * native event. What the batch carried is sent again with the next commit.
	 */
	commitOrReport(): void {
		try {
			this.commit();
		} catch (error) {
			report(
				error instanceof Error
					? error
					: new E_ORBIT_COMMIT_FAILED([String(error)]),
			);
		}
	}

	/**
	 * The platform's views are gone while the tree lives on (Android recreated
	 * the activity: a font size, a language, a display size changed): the host
	 * creates, styles and places every view again, in the new activity.
	 */
	remount(): void {
		this.#remount = true;
		this.commitOrReport();
	}

	commit(): OrbitReport {
		for (const hook of beforeCommitHooks.splice(0)) hook();
		this.#scheduled = false;
		const ops: unknown[] = this.#remount ? [["m", this.#tree.tag]] : [];
		const bytes: Bytes = [];
		const sent: Sent = { created: [], patched: [], walked: [], cut: false };
		visit(this.#tree, ops, bytes, sent, 1);
		const rootSent = this.#rootSent;
		if (!rootSent) ops.push(["r", this.#tree.tag]);
		// Before the ops that show them: the host reads them when it mounts.
		// Bytes stay with the host once handed over, refused batch or not.
		for (const [tag, data] of bytes) this.#host.imageBytes(tag, data);
		let answer: unknown;
		try {
			answer = JSON.parse(this.#host.commit(serialise(ops)));
		} catch (error) {
			unsend(sent);
			throw refusal(error instanceof Error ? error.message : error, error);
		}
		if (!isReport(answer)) {
			unsend(sent);
			throw refusal(answer);
		}
		this.#rootSent = true;
		this.#remount = false;
		for (const tag of answer.deleted) {
			const node = byTag.get(tag);
			if (!node) continue;
			byTag.delete(tag);
			named.delete(node);
			created.delete(node);
			lastChildren.delete(node);
		}
		for (const warning of answer.warnings ?? []) {
			report(hostError(warning) ?? new E_ORBIT_SVG_VALUE([warning]));
		}
		this.reports.push(answer);
		if (this.reports.length > REPORTS_KEPT) this.reports.shift();
		if (sent.cut) {
			report(
				new E_ORBIT_TREE_TOO_DEEP([
					`the views nest more than ${MAX_DEPTH} levels deep: what lies deeper is left out`,
				]),
			);
		}
		for (const hook of afterCommitHooks.splice(0)) hook();
		for (const listener of [...commitListeners]) listener();
		return answer;
	}
}

export interface MountOptions {
	/** The root's size in dp (React Native: `Dimensions.get("window")`). */
	viewport: { width: number; height: number };
	/** Defaults to the host given to `useHost`. */
	host?: OrbitHost;
	/**
	 * Told of what orbit recovered from instead of throwing: a scheduled
	 * commit the host refused (`E_ORBIT_COMMIT_FAILED`, `E_ORBIT_TREE_TOO_DEEP`;
	 * the batch is sent again with the next commit), an image address from data
	 * orbit will not load (`E_ORBIT_INSECURE_IMAGE_URL`, `E_ORBIT_IMAGE_SOURCE`;
	 * that image shows nothing), a value of a drawing the host left out
	 * (`E_ORBIT_SVG_VALUE`). Default: `console.warn` in a development build
	 * (`__DEV__`), nothing in production.
	 */
	onError?: ErrorListener;
}

/** Where the mouse and the keyboard are, told to the elements there. */
class Attention {
	#dragged = new Set<NativeNode>();
	readonly #host: OrbitHost;
	readonly #paths = new Map<State, readonly NativeNode[]>();
	#focused: NativeNode | null = null;
	readonly #under = signal<NativeNode | null>(null);

	constructor(host: OrbitHost) {
		this.#host = host;
		if (!host.cursor) return;
		let sent = "";
		// Again when what is under the mouse changes its style.
		effect(() => {
			let cursor = "";
			for (let at = this.#under(); at && cursor === ""; at = at.parent)
				cursor = at.states?.cursor?.() ?? "";
			if (cursor === sent) return;
			sent = cursor;
			this.#host.cursor?.(cursor === "auto" ? "" : cursor);
		});
	}

	/** `state` is now that of `deepest` and of what it is in: what changed. */
	#move(
		state: State,
		deepest: NativeNode | null,
	): { left: NativeNode[]; entered: NativeNode[] } {
		const now = new Set<NativeNode>();
		for (let node = deepest; node; node = node.parent) now.add(node);
		const before = this.#paths.get(state) ?? [];
		const left = before.filter((node) => !now.has(node));
		const entered = [...now].filter((node) => !before.includes(node));
		for (const node of left) node.states?.set(state, false);
		for (const node of now) node.states?.set(state, true);
		this.#paths.set(state, [...now]);
		return { left, entered };
	}

	hover(node: NativeNode | null, moved: boolean): void {
		const { left, entered } = this.#move("hover", node);
		this.#under(node);
		// In a browser's order: out from the deepest, then in from the outside.
		for (const at of left)
			tell(at.mouse?.mouseleave, { type: "mouseleave", moved });
		for (const at of entered.reverse())
			tell(at.mouse?.mouseenter, { type: "mouseenter", moved });
	}

	/** Files are dragged over `node`, or no more over any. */
	drag(node: NativeNode | null, x: number, y: number): void {
		const over = new Set<NativeNode>();
		for (let at = node; at; at = at.parent) over.add(at);
		const [before, now] = [this.#dragged, over];
		this.#dragged = now;
		for (const at of before)
			if (!now.has(at))
				tell(at.drag?.dragleave, new FileDrag("dragleave", x, y));
		for (const at of [...now].reverse())
			if (!before.has(at))
				tell(at.drag?.dragenter, new FileDrag("dragenter", x, y));
	}

	press(node: NativeNode | null): void {
		this.#move("active", node);
	}

	focus(node: NativeNode | null, visible: boolean): void {
		const before = this.#focused;
		if (before !== node) {
			this.#focused = node;
			before?.states?.set("focus", false);
			before?.states?.set("focus-visible", false);
			node?.states?.set("focus", true);
			this.#move("focus-within", node);
		}
		node?.states?.set("focus-visible", visible);
		if (before === node) return;
		tell(before?.focusing?.blur, { type: "blur" });
		for (let at = before; at; at = at.parent)
			tell(at.focusing?.focusout, { type: "focusout" });
		tell(node?.focusing?.focus, { type: "focus" });
		for (let at = node; at; at = at.parent)
			tell(at.focusing?.focusin, { type: "focusin" });
	}
}

let filesOf: ((described: unknown) => File[]) | null = null;

/** @internal How the platform's own code makes files of those dropped. */
export function useDroppedFiles(make: (described: unknown) => File[]): void {
	filesOf = make;
}

/** @internal The files a host describes: dropped, or pasted. */
export function droppedFiles(data: string): File[] {
	try {
		return filesOf?.(JSON.parse(data)) ?? [];
	} catch (error) {
		report(error instanceof Error ? error : new Error(String(error)));
		return [];
	}
}

function tell<E>(handler: ((event: E) => void) | undefined, event: E): void {
	try {
		handler?.(event);
	} catch (error) {
		report(error instanceof Error ? error : new Error(String(error)));
	}
}

/** Mount a native tree; returns its root (`flush()` commits synchronously). */
export function mountTree(tree: NativeNode, options: MountOptions): Root {
	const host = options.host ?? currentHost();
	const root = new Root(host, tree);
	mountedHost = host;
	setDirtyListener(() => root.schedule());
	host.setViewport(options.viewport.width, options.viewport.height);
	const attention = new Attention(host);
	host.setEventHandler((tag, type, x, y, data) => {
		if (type === "topScroll") {
			const view = byTag.get(tag);
			if (!view) return;
			view.scrollTop = y;
			view.scrolledByUser = data === "user" || host.states !== true;
			for (const listener of view.scrollListeners) listener(y);
			attend("scroll", view);
			return;
		}
		if (type !== "topViewport") enterWindowOf(byTag.get(tag) ?? null);
		if (type === "topWindow") return;
		if (type === "topDown") {
			attend("down", byTag.get(tag) ?? null);
			return;
		}
		if (type === "topHover") {
			attention.hover(byTag.get(tag) ?? null, data === "moved");
			return;
		}
		if (type === "topContextMenu") {
			const event = new MenuPress(x, y);
			for (
				let at = byTag.get(tag) ?? null;
				at && !event.stopped;
				at = at.parent
			)
				tell(at.contextmenu ?? undefined, event);
			return;
		}
		if (type === "topDrag") {
			attention.drag(byTag.get(tag) ?? null, x, y);
			return;
		}
		if (type === "topDrop") {
			attention.drag(null, x, y);
			const event = new FileDrag("drop", x, y, droppedFiles(data));
			for (
				let at = byTag.get(tag) ?? null;
				at && !event.stopped;
				at = at.parent
			)
				tell(at.drag?.drop, event);
			return;
		}
		if (type === "topWheel") {
			let at = byTag.get(tag) ?? null;
			while (at && !at.wheel) at = at.parent;
			const more: { [key: string]: unknown } = data ? JSON.parse(data) : {};
			tell(at?.wheel ?? undefined, {
				type: "wheel",
				deltaX: x,
				deltaY: y,
				pageX: Number(more.pageX ?? 0),
				pageY: Number(more.pageY ?? 0),
				ctrlKey: more.ctrlKey === true,
				shiftKey: more.shiftKey === true,
				metaKey: more.metaKey === true,
				preventDefault() {},
			});
			return;
		}
		if (type === "topActive") {
			attention.press(byTag.get(tag) ?? null);
			return;
		}
		if (type === "topFocused") {
			attention.focus(byTag.get(tag) ?? null, data === "visible");
			return;
		}
		if (type === "topKeyDown" || type === "topKeyUp") {
			const { id, prevented } = dispatchKey(
				byTag.get(tag) ?? tree,
				type === "topKeyDown" ? "keydown" : "keyup",
				data,
			);
			if (id === 0) return;
			// The keys typed since then wait too, for what this one changed.
			root.settle();
			host.answerKey?.(id, prevented);
			return;
		}
		if (type === "topViewport") {
			// The window resized (the keyboard came or went): lay out again.
			const other = pageOf(byTag.get(tag) ?? null);
			if (!other) host.setViewport(x, y);
			(other?.size ?? viewportSize)({ width: x, height: y });
			root.commitOrReport();
			return;
		}
		// A gesture's numbers, where the finger is among them, come in `data`
		// (JSON, see template.ts `gestureData`); x and y are no place in a view.
		const payload = { pageX: x, pageY: y, text: data };
		for (let node = byTag.get(tag) ?? null; node; node = node.parent) {
			if (node.onEvent) {
				node.onEvent(type, payload);
				return;
			}
		}
	});
	root.commit();
	return root;
}
