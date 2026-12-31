/**
 * aurora templates as native views. `html` only returns `{strings, values}`;
 * this is the native counterpart of aurora's DOM compiler.
 *
 * Mapping (web semantics kept where native differs):
 * - block elements → RCTView; p / h1–h6 / label → RCTText; inline elements → RCTVirtualText.
 * - Text sitting in a view (illegal on native) is wrapped in an anonymous RCTText.
 * - Text styles cascade like CSS inheritance; views carry only box styles.
 * - In a flex container every child is its own item; `flex` is a row, as on the web.
 */

import {
	batch,
	isTemplateResult,
	memo,
	type Signal,
	signal,
	untrack,
} from "@c9up/aurora/core";
import {
	assertBindable,
	bindTemplateContext,
	type EachList,
	firstWindow,
	LazyLayout,
	type LazyList,
	type LazyView,
	readComponentLifecycle,
	readEach,
	readEachItems,
	sameWindow,
	setOwner,
	type TemplateResult,
	TemplateScanner,
} from "@c9up/aurora/renderer";
import { colorToArgb } from "./color.js";
import {
	afterCommit,
	beforeCommit,
	droppedFiles,
	type MountOptions,
	mountTree,
	namedNode,
	onEveryCommit,
	type Root,
	treeHost,
} from "./commit.js";
import {
	E_ORBIT_BLOCK_IN_TEXT,
	E_ORBIT_DUPLICATE_KEY,
	E_ORBIT_IMAGE_SOURCE,
	E_ORBIT_INSECURE_IMAGE_URL,
	E_ORBIT_INVALID_COLOR,
	E_ORBIT_INVALID_HAPTIC,
	E_ORBIT_INVALID_SCROLL_BINDING,
	E_ORBIT_NOT_MOUNTED,
	E_ORBIT_UNSUPPORTED_ELEMENT,
} from "./errors.js";
import { bindFinish, EXIT_MARGIN, exitOf } from "./finish.js";
import { currentHost } from "./host.js";
import type { KeyHandlers, KeyPress } from "./keys.js";
import {
	bindMotion,
	bindScrollY,
	type MotionStyle,
	MotionValue,
	readMotion,
} from "./motion.js";
import {
	type Child,
	type DragHandlers,
	type FileDrag,
	type FocusHandlers,
	flatten,
	type MenuPress,
	type MouseCrossing,
	type MouseHandlers,
	NativeNode,
	type Props,
	Region,
	rawText,
	States,
	type Style,
	setRegionListener,
	setTextChangeListener,
	type WheelMove,
} from "./node.js";
import {
	type Box,
	boxesOf,
	type OverlayOptions,
	setRowRevealer,
} from "./overlay.js";
import {
	addPage,
	currentPage,
	effect,
	inPage,
	type Page,
	removePage,
	type Size,
	setMainPage,
	sizeAround,
	viewportSize,
} from "./page.js";
import { report, setErrorListener } from "./report.js";
import { bindSemantics, type Semantics } from "./semantics.js";
import { Stack } from "./stack.js";
import {
	motionOf,
	readStyle,
	type StyleObject,
	withBox,
} from "./styleObject.js";
import {
	type Computed,
	colorScheme,
	computeStyle,
	followsChildren,
	followsEmpty,
	type StyledElement,
} from "./styles.js";

type Part = string | number; // number = index into the template's values
type TAttr = { name: string; parts: Part[] };
type TElement = {
	kind: "el";
	tag: string;
	attrs: TAttr[];
	children: TNode[];
	whitespace: boolean;
};
type TNode = TElement | { kind: "text"; parts: Part[] };

const OPEN = "";
const CLOSE = "";
const SLOT = /(\d+)/;
const VOID = new Set(["br", "hr", "img", "input", "meta", "link"]);
const TEXT_BLOCK = new Set(["p", "h1", "h2", "h3", "h4", "h5", "h6", "label"]);
const INLINE = new Set([
	"span",
	"strong",
	"b",
	"em",
	"i",
	"small",
	"code",
	"a",
	"u",
	"s",
	"del",
	"ins",
	"mark",
	"kbd",
	"samp",
	"var",
	"cite",
	"dfn",
	"q",
	"abbr",
	"time",
	"data",
	"output",
	"bdi",
	"sub",
	"sup",
]);
const UNSUPPORTED = new Set(["canvas", "iframe"]);

/**
 * Inline, as CSS lays it out: a run inside the surrounding text. An `<a>`
 * holding blocks (a card that is a link) is a block, as HTML lets it be.
 */
function isInline(n: TElement): boolean {
	if (!INLINE.has(n.tag)) return false;
	if (n.tag !== "a") return true;
	return n.children.every((child) => child.kind !== "el" || isInline(child));
}

/** Inline in HTML, and a view of its own on native. */
const INLINE_BOX = new Set([
	"input",
	"textarea",
	"select",
	"button",
	"img",
	"svg",
]);

/** Whether `nodes` hold one of those, in the templates their slots hold too. */
function holdsBox(
	nodes: readonly TNode[],
	values: readonly unknown[],
): boolean {
	const inValue = (v: unknown): boolean =>
		Array.isArray(v)
			? v.some(inValue)
			: isTemplateResult(v) && holdsBox(parse(v.strings), v.values);
	return nodes.some((n) =>
		n.kind === "el"
			? INLINE_BOX.has(n.tag) ||
				(INLINE.has(n.tag) && holdsBox(n.children, values))
			: n.parts.some((p) => typeof p === "number" && inValue(values[p])),
	);
}

/**
 * Whether `nodes` are only styled elements with nothing in them
 * (`<span class="absolute inset-0 bg-red-500"></span>`): shapes, not words.
 */
const areShapes = (nodes: readonly TNode[]): boolean =>
	nodes.some((n) => n.kind === "el") &&
	nodes.every((n) =>
		n.kind === "el"
			? INLINE.has(n.tag) &&
				n.children.length === 0 &&
				n.attrs.some(({ name }) => /^(class|\.?style)$/.test(name))
			: n.parts.every((part) => typeof part === "string" && !/\S/.test(part)),
	);

/** Its classes when it is built, among others. */
function classesOf(n: TElement, values: readonly unknown[]): string {
	const parts = n.attrs.find(({ name }) => name === "class")?.parts ?? [];
	return parts
		.map((part) => {
			const v = typeof part === "string" ? part : values[part];
			return str(isGetter(v) ? untrack(v) : v);
		})
		.join("");
}

/** Whether its class takes it out of the line it is in. */
const isOutOfFlow = (classes: string): boolean =>
	/(^|\s)(absolute|fixed|sr-only)(\s|$)/.test(classes);

/** Whether its class gives it a line of its own: `<span class="block">`. */
const ownsLine = (classes: string): boolean =>
	/(^|\s)(block|flex|grid)(\s|$)/.test(classes);

/**
 * Whether an element made for text (`<span>`, `<p>`, `<label>`) holds what a
 * native text cannot, a field or a drawing: it is a box then.
 */
const isTextBox = (n: TElement, values: readonly unknown[]): boolean =>
	(isInline(n) || TEXT_BLOCK.has(n.tag)) &&
	(holdsBox(n.children, values) || areShapes(n.children));

/**
 * A link: an `<a href>`. Sitting in a view, it is a touch target of its own
 * rather than a run of the text around it — only a desktop's runs can be
 * pressed one by one — so links in a block (`<nav>`, `<li>`) each take their
 * line, as a row of them does in a `flex` parent.
 */
function isLink(n: TElement): boolean {
	return n.tag === "a" && n.attrs.some((attr) => attr.name === "href");
}

/** A link that is no part of the sentence around it, or cannot be. */
const standsApart = (n: TElement, among: readonly TNode[]): boolean =>
	isLink(n) &&
	!(
		currentHost().semantics === true &&
		among.some(
			(one) =>
				one.kind === "text" &&
				one.parts.some((part) => typeof part === "string" && /\S/.test(part)),
		)
	);

/** Where a pressed `<a href>` goes: server-driven pages set it (`@c9up/orbit/pages`). */
let followLink: ((href: string) => void) | undefined;

/** @internal Who follows a pressed link; `undefined` leaves links inert. */
export function setLinkHandler(
	handler: ((href: string) => void) | undefined,
): void {
	followLink = handler;
}

/** @internal Who follows links when nobody was set. */
export function setUsualLinkHandler(handler: (href: string) => void): void {
	followLink ??= handler;
}

// Tailwind's preflight resets headings; only these keep a user-agent look.
const TAG_TEXT: { [tag: string]: Style } = {
	strong: { fontWeight: "700" },
	b: { fontWeight: "700" },
	em: { fontStyle: "italic" },
	i: { fontStyle: "italic" },
	small: { fontSize: 13 },
	code: { fontFamily: "monospace" },
	kbd: { fontFamily: "monospace" },
	samp: { fontFamily: "monospace" },
	var: { fontStyle: "italic" },
	cite: { fontStyle: "italic" },
	dfn: { fontStyle: "italic" },
	u: { textDecoration: "underline" },
	ins: { textDecoration: "underline" },
	s: { textDecoration: "line-through" },
	del: { textDecoration: "line-through" },
	th: { fontWeight: "700", textAlign: "center" },
	caption: { textAlign: "center" },
};

/** What the host lays out as a table: its rows share their columns. */
const TABLE: { [tag: string]: string } = {
	table: "table",
	tr: "row",
	td: "cell",
	th: "cell",
};

const VALIGN: { [value: string]: string } = {
	top: "flex-start",
	bottom: "flex-end",
};

/** On its parent's line, in the host's words, where the line's text would be. */
function onLine(c: Computed, ctx: Ctx): Style {
	if (!c.inline || ctx.flexParent) return NO_STYLE;
	const at = ctx.text().textAlign;
	return {
		inline: at === "center" || at === "right" || at === "end" ? at : "left",
	};
}

/** A table's part, in the host's words; nothing for any other element. */
function tablePart(tag: string, attrs: Attrs, c: Computed): Style {
	const part = TABLE[tag];
	if (part === undefined) return NO_STYLE;
	if (part === "row") return { table: part };
	// As wide as its columns, unless it says.
	if (part === "table") return { table: part, width: "fit-content" };
	const said: Style = {
		table: part,
		colspan: Number(attributeOf(attrs, "colspan")) || 1,
		nowrap: c.nowrap ? 1 : 0,
	};
	if (!c.flex) said.justifyContent = VALIGN[c.valign ?? ""] ?? "center";
	return said;
}

const ENTITIES: { [name: string]: string } = {
	amp: "&",
	lt: "<",
	gt: ">",
	quot: '"',
	"#39": "'",
	nbsp: " ",
};

const decode = (s: string) =>
	s.replace(
		/&(amp|lt|gt|quot|#39|nbsp);/g,
		(_, name: string) => ENTITIES[name] ?? "",
	);

function splitParts(raw: string): Part[] {
	const out: Part[] = [];
	raw.split(SLOT).forEach((piece, i) => {
		if (i % 2 === 1) out.push(Number(piece));
		else if (piece) out.push(decode(piece));
	});
	return out;
}

// ─── Parsing ─────────────────────────────────────────────────────

const astCache = new WeakMap<TemplateStringsArray, TNode[]>();

function parse(strings: TemplateStringsArray): TNode[] {
	const hit = astCache.get(strings);
	if (hit) return hit;

	// Same refusals as the web path: aurora's own scanner vets every slot position.
	const scanner = new TemplateScanner();
	for (let i = 0; i < strings.length - 1; i++) {
		scanner.consume(strings[i] ?? "");
		assertBindable(scanner);
	}

	let s = strings[0] ?? "";
	for (let i = 1; i < strings.length; i++)
		s += `${OPEN}${i - 1}${CLOSE}${strings[i] ?? ""}`;

	const root: TNode[] = [];
	const stack: { tag: string; children: TNode[] }[] = [
		{ tag: "", children: root },
	];
	const top = () => stack[stack.length - 1] ?? { tag: "", children: root };
	let i = 0;
	while (i < s.length) {
		if (s.startsWith("<!--", i)) {
			const end = s.indexOf("-->", i + 4);
			i = end < 0 ? s.length : end + 3;
		} else if (s.startsWith("</", i)) {
			const end = s.indexOf(">", i);
			const name = s
				.slice(i + 2, end)
				.trim()
				.toLowerCase();
			while (stack.length > 1 && stack.pop()?.tag !== name) {
				/* pop up to the matching open tag */
			}
			i = end + 1;
		} else if (s.charAt(i) === "<" && /[a-zA-Z]/.test(s.charAt(i + 1))) {
			let j = i + 1;
			while (/[a-zA-Z0-9-]/.test(s.charAt(j))) j++;
			const tag = s.slice(i + 1, j).toLowerCase();
			const attrs: TAttr[] = [];
			let selfClosing = false;
			while (j < s.length) {
				while (/\s/.test(s.charAt(j))) j++;
				if (s.charAt(j) === ">") {
					j++;
					break;
				}
				if (s.startsWith("/>", j)) {
					selfClosing = true;
					j += 2;
					break;
				}
				let k = j;
				while (
					k < s.length &&
					!/[\s=>]/.test(s.charAt(k)) &&
					!s.startsWith("/>", k)
				)
					k++;
				const name = s.slice(j, k);
				j = k;
				let value = "";
				if (s.charAt(j) === "=") {
					j++;
					const quote = s.charAt(j);
					if (quote === '"' || quote === "'") {
						const end = s.indexOf(quote, j + 1);
						value = s.slice(j + 1, end);
						j = end + 1;
					} else {
						let end = j;
						while (end < s.length && !/[\s>]/.test(s.charAt(end))) end++;
						value = s.slice(j, end);
						j = end;
					}
				}
				attrs.push({ name, parts: splitParts(value) });
			}
			const el: TElement = {
				kind: "el",
				tag,
				attrs,
				children: [],
				whitespace: false,
			};
			top().children.push(el);
			if (!selfClosing && !VOID.has(tag))
				stack.push({ tag, children: el.children });
			i = j;
		} else {
			let end = s.indexOf("<", i + 1);
			if (end < 0) end = s.length;
			// CSS-like whitespace: runs collapse; edges are trimmed later, at
			// block boundaries. A space between two inline elements stays
			// (`<b>a</b> <i>b</i>` reads "a b").
			const collapsed = s.slice(i, end).replace(/\s+/g, " ");
			top().children.push({ kind: "text", parts: splitParts(collapsed) });
			i = end;
		}
	}
	trimAtBlocks(root);
	astCache.set(strings, root);
	return root;
}

const isBlock = (n: TNode | undefined) =>
	n === undefined || (n.kind === "el" && !isInline(n));

// A space next to a block boundary renders nothing in CSS; next to inline
// content it stays. A text left empty is dropped.
function trimAtBlocks(children: TNode[], owner?: TElement): void {
	children.forEach((n, i) => {
		if (n.kind === "el") {
			trimAtBlocks(n.children, n);
			return;
		}
		if (
			owner &&
			n.parts.some(
				(part) =>
					typeof part === "string" && part.length > 0 && !/\S/.test(part),
			)
		)
			owner.whitespace = true;
		const first = n.parts[0];
		if (isBlock(children[i - 1]) && typeof first === "string")
			n.parts[0] = first.trimStart();
		const lastIndex = n.parts.length - 1;
		const last = n.parts[lastIndex];
		if (isBlock(children[i + 1]) && typeof last === "string")
			n.parts[lastIndex] = last.trimEnd();
		n.parts = n.parts.filter((p) => p !== "");
	});
	let kept = 0;
	for (const n of children)
		if (n.kind === "el" || n.parts.length > 0) children[kept++] = n;
	children.length = kept;
	// The last `<br>` of a block ends its last line, and starts none.
	const last = children.at(-1);
	if (
		owner &&
		!isInline(owner) &&
		children.length > 1 &&
		last?.kind === "el" &&
		last.tag === "br"
	)
		children.pop();
}

// ─── Values ──────────────────────────────────────────────────────

const isGetter = (v: unknown): v is () => unknown => typeof v === "function";
const isPrimitive = (v: unknown) =>
	v === null || (typeof v !== "object" && typeof v !== "function");

function str(v: unknown): string {
	if (v === null || v === undefined || v === false) return "";
	return typeof v === "string" ||
		typeof v === "number" ||
		typeof v === "boolean" ||
		typeof v === "bigint"
		? String(v)
		: "";
}

// Disposers of the reactive scope being built: a Region tears them down when
// its slot re-runs, so replaced subtrees release their signal subscriptions.
let collecting: Array<() => void> | null = null;

function ownLifecycle(result: TemplateResult): void {
	const lifecycle = readComponentLifecycle(result);
	if (!lifecycle) return;
	const scope = collecting;
	scope?.push(...lifecycle.cleanups);
	afterCommit(() => {
		for (const hook of lifecycle.mountHooks) {
			const teardown = hook();
			if (typeof teardown === "function") scope?.push(teardown);
		}
	});
}

/** What a region built from one value: its nodes, and what ends them. */
interface Piece {
	children: Child[];
	disposers: Array<() => void>;
	/** Built from a template whose values can change in place, or null. */
	live: Live | null;
}

function endPiece(piece: Piece): void {
	for (const dispose of piece.disposers.splice(0)) dispose();
}

/** A template or a list of them, none a component's: rebuilt in place when it can. */
function templatesOf(value: unknown): readonly TemplateResult[] | null {
	const list: readonly unknown[] = Array.isArray(value) ? value : [value];
	if (!list.every(isTemplateResult)) return null;
	return list.some((item) => readComponentLifecycle(item)) ? null : list;
}

/**
 * A reactive slot's nodes. When it gives templates again, one with the same
 * strings at the same position keeps its native views and only takes its new
 * values (as React and lit-html do): a list of 100 rows re-rendered with new
 * texts changes 200 texts instead of building 500 nodes. Anything else is
 * built anew.
 */
function region(
	slot: () => unknown,
	build: (value: unknown) => Child[],
): Region {
	const out = new Region();
	let pieces: Piece[] = [];
	const buildPiece = (value: unknown, template: boolean): Piece => {
		const [children, disposers] = scoped(() => {
			const live =
				template && isTemplateResult(value) ? liveTemplate(value) : null;
			return { built: build(value), live };
		});
		return { children: children.built, disposers, live: children.live };
	};
	effect(() => {
		const value = slot();
		untrack(() => {
			const templates = templatesOf(value);
			if (!templates) {
				for (const piece of pieces) endPiece(piece);
				pieces = [buildPiece(value, false)];
				out.set(pieces[0]?.children ?? []);
				return;
			}
			let changed = templates.length !== pieces.length;
			const next = templates.map((template, i) => {
				const kept = pieces[i];
				if (kept?.live && refill(kept.live, template)) return kept;
				if (kept) endPiece(kept);
				changed = true;
				return buildPiece(template, true);
			});
			for (const piece of pieces.slice(templates.length)) endPiece(piece);
			pieces = next;
			if (changed) out.set(next.flatMap((piece) => piece.children));
		});
	});
	return out;
}

// ─── Templates rebuilt in place ──────────────────────────────────

/**
 * How a value is used in its template. A plain value in text and a gesture
 * handler can change in place; any other value must stay the same for the
 * template to be kept (a class may turn a box into a scroll view, which is
 * read once when it is built).
 */
type Use = "text" | "gesture" | "fixed";

const usesCache = new WeakMap<TemplateStringsArray, Use[]>();

/** Elements whose values are read once, by code of their own. */
const READ_ONCE = new Set(["input", "textarea", "select", "img", "svg"]);

function slotUses(strings: TemplateStringsArray): Use[] {
	const cached = usesCache.get(strings);
	if (cached) return cached;
	const uses: Use[] = new Array<Use>(strings.length - 1).fill("fixed");
	const walk = (nodes: TNode[]) => {
		for (const n of nodes) {
			if (n.kind === "text") {
				for (const p of n.parts) if (typeof p === "number") uses[p] = "text";
				continue;
			}
			if (READ_ONCE.has(n.tag)) continue;
			for (const attr of n.attrs) {
				const [only] = attr.parts;
				if (
					isGestureName(attr.name) &&
					attr.parts.length === 1 &&
					typeof only === "number"
				)
					uses[only] = "gesture";
			}
			walk(n.children);
		}
	};
	walk(parse(strings));
	usesCache.set(strings, uses);
	return uses;
}

/** A template built with values that can change in place. */
interface Live {
	strings: TemplateStringsArray;
	uses: Use[];
	/** Per value: the cell it is read through, or null for a fixed value. */
	cells: Array<Signal<unknown> | null>;
	/** The values as written, for the fixed ones. */
	raw: readonly unknown[];
}

/** The values a template is built with, when it is built to change in place. */
const liveValues = new WeakMap<TemplateResult, unknown[]>();

/** Text values read through a cell: they join the text around them. */
const liveText = new WeakSet<object>();
const isLiveText = (v: unknown): v is () => unknown =>
	typeof v === "function" && liveText.has(v);

/** Non-blank text: a blank one may decide whether a text run exists. */
const isText = (v: unknown) => isPrimitive(v) && /\S/.test(str(v));

const isHandler = (v: unknown) =>
	typeof v === "function" && readEach(v) === undefined;

function liveTemplate(result: TemplateResult): Live {
	const uses = slotUses(result.strings);
	const cells: Array<Signal<unknown> | null> = [];
	const values = result.values.map((value, i) => {
		const use = uses[i];
		if (use === "text" && isText(value)) {
			const cell = signal(value);
			cells.push(cell);
			const read = () => cell();
			liveText.add(read);
			return read;
		}
		if ((use === "text" || use === "gesture") && isHandler(value)) {
			const cell = signal(bindTemplateContext(result, value));
			cells.push(cell);
			return (...args: unknown[]): unknown => {
				const handler: unknown = cell();
				return typeof handler === "function"
					? Reflect.apply(handler, undefined, args)
					: undefined;
			};
		}
		cells.push(null);
		return bindTemplateContext(result, value);
	});
	liveValues.set(result, values);
	return { strings: result.strings, uses, cells, raw: result.values };
}

/** Give a built template the values of `next`: false if it must be built anew. */
function refill(live: Live, next: TemplateResult): boolean {
	if (next.strings !== live.strings) return false;
	const values = next.values;
	for (let i = 0; i < values.length; i++) {
		const cell = live.cells[i];
		const v = values[i];
		if (!cell) {
			if (!Object.is(v, live.raw[i])) return false;
		} else if (typeof untrack(cell) === "function") {
			if (!isHandler(v)) return false;
		} else if (!isText(v)) return false;
	}
	for (let i = 0; i < values.length; i++) {
		const cell = live.cells[i];
		if (!cell) continue;
		const v = values[i];
		// A function written to a signal is an updater: this one returns the handler.
		cell(typeof v === "function" ? () => bindTemplateContext(next, v) : v);
	}
	live.raw = values;
	return true;
}

/** Build what the reactive scope around a slot owns, from within the slot. */
function within<T>(scope: Array<() => void> | null, build: () => T): T {
	const prevOwner = setOwner(scope ?? undefined);
	const prevCollecting = collecting;
	collecting = scope;
	try {
		return build();
	} finally {
		collecting = prevCollecting;
		setOwner(prevOwner);
	}
}

/** Run `build` as a scope of its own: what it creates is ended by the returned disposers. */
function scoped<T>(build: () => T): [T, Array<() => void>] {
	const scope: Array<() => void> = [];
	const prevOwner = setOwner(scope);
	const prevCollecting = collecting;
	collecting = scope;
	try {
		return [build(), scope];
	} finally {
		collecting = prevCollecting;
		setOwner(prevOwner);
	}
}

/**
 * A reactive slot, read once per change, in its region only — never called
 * beforehand to see what it gives, which ran a component twice and kept the
 * first one's effects. Its first value decides where it sits: a string, a
 * number or `true` joins the text around it as one raw run, updated in place;
 * anything else is built by `other`. Nothing at first (`null`, `undefined`,
 * `false`: `${() => open() ? Panel() : null}`) is not text — what comes later
 * is most often an element, which a text run cannot hold. Where no text stands
 * around it, `alone` makes a run of its text, and any change of kind is fine.
 */
function reactiveSlot(
	slot: () => unknown,
	other: (value: unknown) => Child[],
	alone: ((raw: NativeNode) => NativeNode) | null = null,
): { child: Region; text: boolean } {
	const kind = { known: false, text: false };
	const outside = collecting;
	let raw: NativeNode | null = null;
	let own: NativeNode | null = null;
	const child = region(slot, (value) => {
		const said = isPrimitive(value) && value !== null && value !== false;
		if (alone) {
			// Nothing is said beside it: text now, an icon later, or nothing.
			if (!said || value === undefined || value === "") return other(value);
			const text = str(value);
			if (raw) raw.setProps({ text });
			else {
				const first = rawText(text);
				raw = first;
				// It outlives this value.
				own = within(outside, () => alone(first));
			}
			return own ? [own] : [];
		}
		if (!kind.known) {
			kind.known = true;
			kind.text = said && value !== undefined;
		}
		if (!kind.text) return other(value);
		if (raw) raw.setProps({ text: str(value) });
		else raw = rawText(str(value));
		return [raw];
	});
	return { child, text: kind.text };
}

interface KeyedRow {
	item: Signal<unknown>;
	index: Signal<number>;
	region: Region;
	disposers: Array<() => void>;
}

/**
 * aurora's `each`: one row per key, as on the DOM. A row whose key stays keeps
 * its native views and its effects (it sees its new element and position
 * through its accessors, and moves if the order changed); a new key builds one
 * row; a key that left ends its row, and the host deletes its views.
 */
function keyedRegion(
	list: EachList,
	build: (value: unknown) => Child[],
	placed?: (rows: Array<[unknown, Region]>) => void,
): Region {
	if (list.lazy) return lazyRegion(list, list.lazy, build);
	const out = new Region();
	let rows = new Map<unknown, KeyedRow>();
	effect(() => {
		const items = readEachItems(list.items);
		untrack(() => {
			const next = new Map<unknown, KeyedRow>();
			items.forEach((element, position) => {
				const key = list.key(element, position);
				if (next.has(key)) {
					throw new E_ORBIT_DUPLICATE_KEY([String(key)]);
				}
				const kept = rows.get(key);
				if (kept) {
					kept.item(element);
					kept.index(position);
					next.set(key, kept);
					return;
				}
				const item = signal(element);
				const index = signal(position);
				const region = new Region();
				const [, disposers] = scoped(() =>
					region.set(build(list.run(() => list.render(item, index)))),
				);
				next.set(key, { item, index, region, disposers });
			});
			for (const [key, row] of rows) {
				if (!next.has(key)) for (const end of row.disposers.splice(0)) end();
			}
			rows = next;
			out.set([...next.values()].map((row) => row.region));
			placed?.([...next.entries()].map(([key, row]) => [key, row.region]));
		});
	});
	collecting?.push(() => {
		for (const row of rows.values())
			for (const end of row.disposers.splice(0)) end();
		rows = new Map();
	});
	return out;
}

/** The native nodes a region holds now, in order. */
function nodesOf(region: Region): NativeNode[] {
	const out: NativeNode[] = [];
	for (const item of region.items) {
		if (item instanceof Region) out.push(...nodesOf(item));
		else out.push(item);
	}
	return out;
}

type Frame = [number, number, number, number];

function isFrame(value: unknown): value is Frame {
	return (
		Array.isArray(value) &&
		value.length === 4 &&
		value.every((n) => typeof n === "number")
	);
}

/** The host's frames for `nodes` (dp, root coordinates), null where it has none. */
function framesOf(nodes: readonly NativeNode[]): Array<Frame | null> {
	const answer: unknown = JSON.parse(
		treeHost().layout(JSON.stringify(nodes.map((node) => node.tag))),
	);
	const list = Array.isArray(answer) ? answer : [];
	return nodes.map((_, i) => {
		const frame: unknown = list[i];
		return isFrame(frame) ? frame : null;
	});
}

/** A spacer's props: hidden when empty, so a gap-separated container gives it no gap. */
const spacerProps = (height: number) =>
	height > 0 ? { height, display: "flex" } : { height: 0, display: "none" };

/** What scrolls each lazy list to a row, by the spacer above its rows. */
const lazyRows = new Map<NativeNode, (key: unknown) => void>();

setRowRevealer((holder, key) => {
	const inside =
		holder.viewName === "RCTScrollView" ? holder.flatChildren()[0] : holder;
	for (const child of inside?.flatChildren() ?? []) lazyRows.get(child)?.(key);
});

/**
 * aurora's lazy `each` on native: only the rows intersecting the nearest
 * scroll view's viewport, plus `overscan` dp on each side, exist — as a keyed
 * list over that window, between two spacer views standing for the others at
 * their measured heights (or the estimate). The window comes from aurora's
 * own math (`LazyLayout`), as on the DOM.
 *
 * After each commit it reads its rows' frames from the host (top to next
 * top, gaps included), picks the window again on each native scroll, and when
 * a measure corrected an estimate above the viewport, scrolls the native view
 * by the difference so what was on screen stays put. `from: "end"` starts at
 * the bottom and follows new rows while the reader is there.
 */
function lazyRegion(
	list: EachList,
	lazy: LazyList,
	build: (value: unknown) => Child[],
): Region {
	const out = new Region();
	const before = new NativeNode("RCTView", spacerProps(0), []);
	const after = new NativeNode("RCTView", spacerProps(0), []);
	const layout = new LazyLayout(lazy);
	const view = signal<LazyView | null>(null);
	const measured = signal(0);
	let placed: Array<[unknown, Region]> = [];

	/** The last list read, its keys, and the same as a set. */
	let known: { items: readonly unknown[]; keys: unknown[]; set: Set<unknown> } =
		{
			items: [],
			keys: [],
			set: new Set(),
		};
	const keys = memo(() => {
		const items = readEachItems(list.items);
		// Rows added at the end, as a log's are: only theirs are asked for. The
		// same array again may hold other rows, or a key read a signal.
		const old = known.items;
		let same = 0;
		if (items !== old && items.length >= old.length)
			while (same < old.length && Object.is(items[same], old[same])) same++;
		const grows = same > 0 && same === old.length;
		const added = (grows ? items.slice(same) : items).map((item, index) =>
			list.key(item, grows ? same + index : index),
		);
		const all = grows ? known.keys.concat(added) : added;
		const set = grows ? known.set : new Set<unknown>();
		for (const key of added) set.add(key);
		if (set.size !== all.length) {
			known = { items: [], keys: [], set: new Set() };
			const duplicate = all.find((key, i) => all.indexOf(key) !== i);
			throw new E_ORBIT_DUPLICATE_KEY([String(duplicate)]);
		}
		known = { items, keys: all, set };
		return all;
	});
	const win = memo(
		() => {
			const all = keys();
			measured();
			const current = view();
			layout.keep(all);
			if (current === null) {
				const [first, last] = firstWindow(all.length, lazy);
				return layout.spacers(all, first, last);
			}
			return layout.window(all, current);
		},
		{ equals: sameWindow },
	);
	const start = memo(() => win().start);
	effect(() => {
		const w = win();
		const rest = untrack(keys).length - w.end;
		if (before.standsFor !== w.start || after.standsFor !== rest) {
			before.standsFor = w.start;
			after.standsFor = rest;
			reorder(before.parent);
		}
		before.setProps(spacerProps(w.before));
		after.setProps(spacerProps(w.after));
	});
	const windowList: EachList = {
		items: () => {
			const w = win();
			return readEachItems(list.items).slice(w.start, w.end);
		},
		key: (item, index) => list.key(item, index + untrack(start)),
		render: (item, index) =>
			list.render(
				item,
				memo(() => index() + start()),
			),
		run: list.run,
	};
	const rows = keyedRegion(windowList, build, (next) => {
		placed = next;
	});
	out.set([before, rows, after]);

	/** The row to show, until it is built and the panel has its height. */
	let wanted: { key: unknown } | null = null;

	afterCommit(() => {
		let scroll: NativeNode | null = before.parent;
		while (scroll !== null && scroll.viewName !== "RCTScrollView")
			scroll = scroll.parent;
		const content = scroll?.flatChildren()[0];
		if (!scroll || !content) return;
		const scroller = scroll;
		let offset = 0;
		/** Where to look while the panel, as tall as its rows, cannot scroll. */
		let aim = 0;
		let pinned = lazy.from === "end";
		/** The row to keep in place across the next commit, and where it was. */
		let anchor: { key: unknown; top: number } | null = null;

		/** Where each shown row starts (dp, root coordinates), and where the last ends. */
		const rowTops = () => {
			const heads = placed.map(([, region]) => nodesOf(region)[0] ?? null);
			const lastRow = placed.at(-1);
			const tail = lastRow ? (nodesOf(lastRow[1]).at(-1) ?? null) : null;
			const asked = [scroller, content, before, after, tail, ...heads].filter(
				(node): node is NativeNode => node !== null,
			);
			const frames = new Map<NativeNode, Frame>();
			framesOf(asked).forEach((frame, i) => {
				const node = asked[i];
				if (frame && node) frames.set(node, frame);
			});
			const tops: Array<[unknown, number]> = [];
			placed.forEach(([key], i) => {
				const head = heads[i];
				const frame = head ? frames.get(head) : undefined;
				if (frame) tops.push([key, frame[1]]);
			});
			const afterFrame = frames.get(after);
			const tailFrame = tail ? frames.get(tail) : undefined;
			// By the frames, not the props: those may have changed since.
			const bottom =
				afterFrame && afterFrame[3] > 0
					? afterFrame[1]
					: tailFrame
						? tailFrame[1] + tailFrame[3]
						: Number.NaN;
			const beforeFrame = frames.get(before);
			const listTop =
				beforeFrame && beforeFrame[3] > 0
					? beforeFrame[1]
					: (tops[0]?.[1] ?? afterFrame?.[1] ?? 0);
			return {
				tops,
				bottom,
				listTop,
				port: frames.get(scroller),
				inner: frames.get(content),
			};
		};

		const refresh = () => {
			const { tops, bottom, listTop, port, inner } = rowTops();
			if (!port || !inner) return;
			let changed = false;
			tops.forEach(([key, top], i) => {
				const next = tops[i + 1]?.[1] ?? bottom;
				if (Number.isFinite(next) && layout.measure(key, next - top))
					changed = true;
			});
			// The viewport's top, in root coordinates of the unscrolled layout.
			// A panel not given its height yet is as tall as all the rows.
			const height = Math.min(port[3], sizeAround(scroller).height);
			const top = inner[1] + (port[3] > height ? aim : offset);
			const first = tops.find(
				([, rowTop], i) =>
					(tops[i + 1]?.[1] ?? bottom) > top && rowTop <= top + height,
			);
			// From the content's own top: a box above the list may grow too.
			anchor =
				pinned || !first ? null : { key: first[0], top: first[1] - inner[1] };
			batch(() => {
				if (changed) measured((n) => n + 1);
				view(
					pinned
						? { kind: "end", height }
						: { kind: "span", from: top - listTop, to: top - listTop + height },
				);
			});
		};

		/**
		 * Scroll as little as shows the row whole; it is built if it was not.
		 * False when there was nothing to do.
		 */
		const show = (key: unknown): boolean => {
			const all = untrack(keys);
			const at = all.findIndex((each) => Object.is(each, key));
			const { tops, bottom, listTop, port, inner } = rowTops();
			if (at < 0) wanted = null;
			if (at < 0 || !port || !inner) return false;
			const placedAt = tops.findIndex(([each]) => Object.is(each, key));
			const built = tops[placedAt];
			const next = tops[placedAt + 1]?.[1] ?? bottom;
			const tall =
				built && Number.isFinite(next) ? next - built[1] : layout.heightOf(key);
			const top =
				(built?.[1] ?? listTop + layout.spacers(all, at, at + 1).before) -
				inner[1];
			const seen = Math.min(port[3], sizeAround(scroller).height);
			const bounded = port[3] === seen;
			const from = bounded ? offset : aim;
			const lowest = top + tall - seen;
			const target = Math.max(0, Math.min(Math.max(from, lowest), top));
			if (bounded && built) wanted = null;
			if (Math.abs(target - from) < 0.5) return false;
			if (bounded) {
				scroller.scrollTo(treeHost(), target);
				offset = target;
			} else aim = target;
			pinned = false;
			refresh();
			return true;
		};
		lazyRows.set(before, (key) => {
			wanted = { key };
			show(key);
		});
		collecting?.push(() => lazyRows.delete(before));

		// After a commit: hold what was on screen, follow the end, measure anew.
		const stop = onEveryCommit(() => {
			const held = anchor;
			anchor = null;
			const asked = wanted;
			if (pinned) {
				treeHost().scroll(scroller.tag, 0, true);
			} else if (asked) {
				// Where it is, now that more is laid out and less guessed.
				if (show(asked.key)) return;
			} else if (held) {
				const { tops, inner } = rowTops();
				const now = tops.find(([key]) => Object.is(key, held.key));
				const moved = now && inner ? now[1] - inner[1] - held.top : 0;
				if (Math.abs(moved) > 0.5)
					treeHost().scroll(scroller.tag, moved, false);
			}
			refresh();
		});
		collecting?.push(stop);
		// A scroll reports every frame, and the JS thread may be busier than
		// that: each event only records the offset, and the window is picked
		// once for all of them. Refreshing per event queued them faster than
		// they were handled, and the window fell further behind the finger.
		let scheduled = false;
		const nextFrame: (run: () => void) => void =
			typeof requestAnimationFrame === "function"
				? (run) => {
						requestAnimationFrame(run);
					}
				: (run) => {
						setTimeout(run, 0);
					};
		const onScroll = (y: number) => {
			// A commit may come before the frame below: it must not bring the
			// user back to the end they are leaving.
			if (y < offset - 0.5 && scroller.scrolledByUser) pinned = false;
			offset = y;
			if (scheduled) return;
			scheduled = true;
			nextFrame(() => {
				scheduled = false;
				if (lazy.from === "end") {
					const { port, inner } = rowTops();
					if (port && inner) pinned = offset + port[3] >= inner[3] - 2;
				}
				refresh();
			});
		};
		scroller.scrollListeners.push(onScroll);
		collecting?.push(() => {
			const at = scroller.scrollListeners.indexOf(onScroll);
			if (at >= 0) scroller.scrollListeners.splice(at, 1);
		});
		refresh();
		if (pinned) treeHost().scroll(scroller.tag, 0, true);
	});
	return out;
}

// ─── Instantiation ───────────────────────────────────────────────

/**
 * What a gesture handler receives: its `type` and the gesture's numbers. Each
 * says where the finger is, in dp: `locationX`, `locationY` in the view that
 * listens (its translations and scrolls included), `pageX`, `pageY` in the
 * root. A pan's `start` gives where the finger came down, each `move` where it
 * is now, beside `dx`, `dy`, `vx`, `vy`.
 */
export type GestureEvent = { type: string } & { [key: string]: unknown };
type GestureHandler = (event: GestureEvent) => void;

type GestureName = "@click" | "@longpress" | "@pan" | "@swipe";

/** The gestures a template can listen to, and the flag orbit-host recognizes each by. */
const GESTURES: Record<
	GestureName,
	{ flag: number; native: string; type: string }
> = {
	"@click": { flag: 1, native: "topPress", type: "click" },
	"@longpress": { flag: 2, native: "topLongPress", type: "longpress" },
	"@pan": { flag: 4, native: "topPan", type: "pan" },
	"@swipe": { flag: 8, native: "topSwipe", type: "swipe" },
};

/**
 * What a `haptic` attribute may name, on an element with `@click` (or a link):
 * the feedback its press gives. The host is told the place in this list, from
 * 1; the codes are OrbitHaptic.kt's, the names `@c9up/orbit-haptics`'.
 */
const HAPTICS = [
	"light",
	"medium",
	"heavy",
	"selection",
	"success",
	"warning",
	"error",
];

/** The code of a `haptic` attribute's value; 0, no feedback, when absent or empty. */
function hapticCode(name: string | null): number {
	if (name === null || name === "") return 0;
	const code = HAPTICS.indexOf(name) + 1;
	if (code === 0) throw new E_ORBIT_INVALID_HAPTIC([name, HAPTICS.join(", ")]);
	return code;
}

const isGestureName = (name: string): name is GestureName =>
	Object.hasOwn(GESTURES, name);

type Attrs = {
	className: string | (() => string);
	gestures: Map<GestureName, GestureHandler>;
	motion: MotionStyle | null;
	/** `style=${{ … }}`, an object. */
	style: StyleObject | null;
	scrollY: MotionValue | null;
	keys: KeyHandlers | null;
	focusing: FocusHandlers | null;
	mouse: MouseHandlers | null;
	/** Its own `style`, as text. */
	inline: (() => string) | null;
	contextmenu: ((event: MenuPress) => void) | null;
	drag: DragHandlers | null;
	wheel: ((event: WheelMove) => void) | null;
	/** On a host that says them: what `hover:`, `focus:`… test. */
	states: States | null;
	/** The others (`data-*`, `aria-*`, `disabled`…), as written: what styles may test. */
	attributes: Map<string, unknown>;
};

function readAttrs(el: TElement, values: readonly unknown[]): Attrs {
	const attrs: Attrs = {
		className: "",
		gestures: new Map(),
		motion: null,
		style: null,
		scrollY: null,
		keys: null,
		focusing: null,
		mouse: null,
		inline: null,
		contextmenu: null,
		drag: null,
		wheel: null,
		states: currentHost().states === true ? new States() : null,
		attributes: new Map(),
	};
	let href: TAttr | undefined;
	for (const attr of el.attrs) {
		if (attr.name === "href") href = attr;
		if (attr.name === "class") {
			const reactive = attr.parts.some(
				(p) => typeof p === "number" && isGetter(values[p]),
			);
			const compute = () =>
				attr.parts
					.map((p) => {
						if (typeof p === "string") return p;
						const v = values[p];
						return str(isGetter(v) ? v() : v);
					})
					.join("");
			attrs.className = reactive ? compute : compute();
		} else if (
			attr.name === "style" &&
			attr.parts.length === 1 &&
			typeof attr.parts[0] === "number" &&
			readStyle(values[attr.parts[0]]) !== null
		) {
			// `style=${{ … }}`: each value bound to its property (styleObject.ts).
			attrs.style = readStyle(values[attr.parts[0]]);
		} else if (attr.name === "style" || attr.name === ".style") {
			attrs.inline = () =>
				attr.parts
					.map((p) => {
						if (typeof p === "string") return p;
						const v = values[p];
						return str(isGetter(v) ? v() : v);
					})
					.join("");
		} else if (isGestureName(attr.name)) {
			const slot = attr.parts[0];
			const handler = typeof slot === "number" ? values[slot] : undefined;
			if (typeof handler === "function")
				attrs.gestures.set(attr.name, (event) => void handler(event));
		} else if (attr.name === "@keydown" || attr.name === "@keyup") {
			const slot = attr.parts[0];
			const handler = typeof slot === "number" ? values[slot] : undefined;
			if (typeof handler === "function") {
				const type = attr.name === "@keydown" ? "keydown" : "keyup";
				attrs.keys = {
					...attrs.keys,
					[type]: (event: KeyPress) => void handler(event),
				};
			}
		} else if (/^@(focus|blur|focusin|focusout)$/.test(attr.name)) {
			const slot = attr.parts[0];
			const handler = typeof slot === "number" ? values[slot] : undefined;
			if (typeof handler === "function")
				attrs.focusing = {
					...attrs.focusing,
					[attr.name.slice(1)]: (event: unknown) => void handler(event),
				};
		} else if (/^@(mouse|pointer)(enter|leave)$/.test(attr.name)) {
			const slot = attr.parts[0];
			const handler = typeof slot === "number" ? values[slot] : undefined;
			if (typeof handler === "function") {
				// A mouse is the one pointer that comes over things here.
				const name = attr.name.endsWith("enter") ? "mouseenter" : "mouseleave";
				const before = attrs.mouse?.[name];
				attrs.mouse = {
					...attrs.mouse,
					[name]: (event: MouseCrossing) => {
						before?.(event);
						handler({
							...event,
							type: attr.name.slice(1),
							pointerType: "mouse",
						});
					},
				};
			}
		} else if (attr.name === "@contextmenu") {
			const slot = attr.parts[0];
			const handler = typeof slot === "number" ? values[slot] : undefined;
			if (typeof handler === "function")
				attrs.contextmenu = (event) => void handler(event);
		} else if (/^@(dragenter|dragleave|drop)$/.test(attr.name)) {
			const slot = attr.parts[0];
			const handler = typeof slot === "number" ? values[slot] : undefined;
			if (typeof handler === "function")
				attrs.drag = {
					...attrs.drag,
					[attr.name.slice(1)]: (event: FileDrag) => void handler(event),
				};
		} else if (attr.name === "@wheel") {
			const slot = attr.parts[0];
			const handler = typeof slot === "number" ? values[slot] : undefined;
			if (typeof handler === "function")
				attrs.wheel = (event) => void handler(event);
		} else if (attr.name === "motion" || attr.name === "scroll-y") {
			const slot = attr.parts[0];
			const value = typeof slot === "number" ? values[slot] : undefined;
			if (attr.name === "motion") attrs.motion = readMotion(value);
			else if (value instanceof MotionValue) attrs.scrollY = value;
			else throw new E_ORBIT_INVALID_SCROLL_BINDING();
		} else if (attr.name.startsWith("?")) {
			// aurora's boolean attribute: present while its value is truthy.
			attrs.attributes.set(attr.name.slice(1), attrValue(attr, values));
		} else if (!attr.name.startsWith("@") && !attr.name.startsWith(".")) {
			// data-*, aria-*, disabled, role…: what the style table's variants test.
			attrs.attributes.set(attr.name, attrValue(attr, values));
		}
	}
	// A link follows its href when pressed, unless the template handles the press.
	const follow = followLink;
	if (
		el.tag === "a" &&
		href !== undefined &&
		follow !== undefined &&
		!attrs.gestures.has("@click")
	) {
		const target = href;
		attrs.gestures.set("@click", () => {
			const value = attrValue(target, values);
			const url = str(isGetter(value) ? value() : value);
			if (url === "") return;
			// A link from data that does not parse, or that its handler refuses,
			// is reported: thrown here, it would leave through the native event.
			try {
				follow(url);
			} catch (error) {
				report(error instanceof Error ? error : new Error(String(error)));
			}
		});
	}
	return attrs;
}

/** The most rows a text field asks for: the host measures one line per row. */
const MAX_ROWS = 1000;

// ─── Styles ──────────────────────────────────────────────────────

/** Where an element is built: what it inherits, and who is around it. */
interface Ctx {
	/** The text style it inherits (reactive: a parent's state may change it). */
	text: () => Style;
	parent: StyledElement | null;
	/** The parent's own box. */
	around: () => Style;
	/** The parent lays its children out as flex items: they shrink, as in CSS. */
	flexParent: boolean;
	/** In a `<label>` without `for`: the `id` a field there takes, for want of one. */
	labelled?: string;
	/** The element built just before in the same parent (`peer-*`). */
	siblings: { last: StyledElement | null };
	/** The size of its window, when that is not the app's own. */
	viewport?: () => Size;
}

/** An attribute's value for a style condition: null when absent. */
function attributeOf(attrs: Attrs, name: string): string | null {
	const raw = attrs.attributes.get(name);
	const v = isGetter(raw) ? raw() : raw;
	if (v === null || v === undefined || v === false) return null;
	return v === true ? "" : str(v);
}

const classLists = new Map<string, readonly string[]>();

/** A class attribute's classes; the same (read-only) list for the same text. */
function splitClasses(classes: string): readonly string[] {
	let list = classLists.get(classes);
	if (!list) {
		list = classes.split(/\s+/).filter(Boolean);
		if (classLists.size >= 1024) classLists.clear();
		classLists.set(classes, list);
	}
	return list;
}

/** No style of its own: one shared, read-only object. */
const NO_STYLE: Style = Object.freeze({});

interface Styled {
	el: StyledElement;
	computed: () => Computed;
}

/** An element as the style table sees it, and its computed style (reactive). */
function styled(
	tag: string,
	attrs: Attrs,
	ctx: Ctx,
	root = false,
	whitespace = false,
): Styled {
	const { className, states } = attrs;
	let classes: () => readonly string[];
	if (typeof className === "string") {
		const list = splitClasses(className);
		classes = () => list;
	} else {
		classes = memo(() => splitClasses(className()));
	}
	const holder: { computed: (() => Computed) | null } = { computed: null };
	const el: StyledElement = {
		tag,
		root,
		whitespace,
		classes,
		attribute: (name) => attributeOf(attrs, name),
		inline: attrs.inline ?? undefined,
		state: states ? (name) => states.read(name) : undefined,
		parent: ctx.parent,
		previous: ctx.siblings.last,
		empty: () => isEmpty(el),
		viewport: ctx.viewport,
		get vars() {
			return holder.computed?.().vars;
		},
	};
	ctx.siblings.last = el;
	if (followsChildren()) followChildren(el, ctx.parent);
	const computed = memo(() => computeStyle(el, ctx.text()));
	holder.computed = computed;
	if (states) states.cursor = () => computed().cursor;
	const own = attrs.style?.box ?? [];
	if (own.length === 0) return { el, computed };
	// Over the classes, whose style is not computed again when a value changes.
	return {
		el,
		computed: memo(() => {
			const c = computed();
			return { ...c, box: withBox(c.box, own) };
		}),
	};
}

/**
 * An element's children, for `has-*` and position rules: a list in build
 * order, the same in document order once asked, and a version bumped when
 * either changes.
 */
interface Kids {
	list: StyledElement[];
	/** `list` in document order; null until asked, or since it changed. */
	ordered: StyledElement[] | null;
	/** Bumped when the list changes (`has-*` reads it). */
	version: Signal<number> | null;
	/** Bumped when the list or its order changes (position rules read it). */
	order: Signal<number> | null;
	/** Its element's native node, once built: before, its children are still being built. */
	node: NativeNode | null;
	/** White space runs omitted from the native tree, kept for `:empty`. */
	emptyText: NativeNode[];
	/**
	 * Read before the node was built, when the list was not whole yet: as a
	 * list (`has-*`), or counted from its end (`last:`, `nth-last-*`). A count
	 * from its start (`first:`, `odd:`) holds already, children being built in order.
	 */
	early: { list: boolean; fromEnd: boolean; empty: boolean };
}

const kidsOf = new WeakMap<StyledElement, Kids>();
/** The children of the element a native node draws (its scroll content's too, by its parent). */
const kidsOfNode = new WeakMap<NativeNode, Kids>();
const elementOfNode = new WeakMap<NativeNode, StyledElement>();
const emptyTextOwner = new WeakMap<NativeNode, Kids>();

/**
 * Give `el` its reactive children, and add it to its parent's: `has-*` and
 * position rules read them. The version signal exists once a style has read
 * the list, so a tree no such rule looks at pays an array push per element.
 */
function followChildren(el: StyledElement, parent: StyledElement | null): void {
	const kids: Kids = {
		list: [],
		ordered: null,
		version: null,
		order: null,
		node: null,
		emptyText: [],
		early: { list: false, fromEnd: false, empty: false },
	};
	kidsOf.set(el, kids);
	el.children = () => {
		kids.version ??= signal(0);
		kids.version();
		if (!kids.node) kids.early.list = true;
		return kids.list;
	};
	const above = parent ? kidsOf.get(parent) : undefined;
	el.siblings = above ? (fromEnd) => orderedKids(above, fromEnd) : () => [el];
	if (!above) return;
	above.list.push(el);
	// While the parent's children are being built, it is told once, when its node is.
	if (above.node) changed(above);
	// Taken away with the region that built it (a list row, a branch).
	collecting?.push(() => {
		const at = above.list.indexOf(el);
		if (at < 0) return;
		above.list.splice(at, 1);
		changed(above);
	});
}

/** Retain omitted white space as style metadata, without making a native box. */
function trackEmptyText(
	parent: StyledElement | null,
	children: readonly Child[],
): void {
	if (!followsEmpty() || !parent) return;
	const kids = kidsOf.get(parent);
	if (!kids) return;
	for (const child of children) {
		if (!(child instanceof NativeNode) || child.viewName !== "RCTRawText")
			continue;
		kids.emptyText.push(child);
		emptyTextOwner.set(child, kids);
		collecting?.push(() => {
			const at = kids.emptyText.indexOf(child);
			if (at < 0) return;
			kids.emptyText.splice(at, 1);
			emptyTextOwner.delete(child);
			changed(kids);
		});
	}
}

/** Whether the element has no child elements and no non-empty text. */
function isEmpty(el: StyledElement): boolean {
	if (el.whitespace) return false;
	const kids = kidsOf.get(el);
	if (!kids) return true;
	kids.version ??= signal(0);
	kids.version();
	if (!kids.node) {
		kids.early.empty = true;
		return true;
	}
	if (kids.emptyText.some((text) => str(text.props.text).length > 0))
		return false;
	const containsContent = (children: readonly Child[]): boolean => {
		for (const child of children) {
			if (child instanceof Region) {
				if (containsContent(child.items)) return true;
				continue;
			}
			if (elementOfNode.has(child)) return true;
			if (
				child.viewName === "RCTRawText" &&
				typeof child.props.text === "string" &&
				child.props.text.length > 0
			)
				return true;
			if (containsContent(child.children)) return true;
		}
		return false;
	};
	return !containsContent(kids.node.children);
}

function changed(kids: Kids): void {
	kids.ordered = null;
	kids.version?.((v) => v + 1);
	kids.order?.((v) => v + 1);
}

/** `kids` in document order: as their native nodes stand under their parent's. */
function orderedKids(kids: Kids, fromEnd: boolean): readonly StyledElement[] {
	kids.order ??= signal(0);
	kids.order();
	if (kids.ordered) return kids.ordered;
	if (!kids.node) {
		if (fromEnd) kids.early.fromEnd = true;
		return kids.list;
	}
	const members = new Set(kids.list);
	const out: StyledElement[] = [];
	const walk = (children: readonly Child[]) => {
		for (const child of children) {
			if (child instanceof Region) {
				walk(child.items);
				continue;
			}
			// The rows a lazy list has not built count, as ones like their
			// neighbours: the last row built is not the list's last.
			if (child.standsFor > 0) {
				const like = kids.list[0];
				if (like)
					for (let i = 0; i < child.standsFor; i++)
						out.push(Object.create(like) as StyledElement);
				continue;
			}
			const el = elementOfNode.get(child);
			if (el && members.has(el)) out.push(el);
			// A node of no child element (a scroll view's content) holds them.
			else if (!el) walk(child.children);
		}
	};
	walk(kids.node.children);
	// Any not found under the node keep their build order, after the others.
	if (out.length < kids.list.length) {
		const found = new Set(out);
		for (const el of kids.list) if (!found.has(el)) out.push(el);
	}
	kids.ordered = out;
	return out;
}

/** `el` is drawn by `node`, built with its children: they may now see their places. */
function attach<T extends NativeNode>(s: Styled, node: T): T {
	if (!followsChildren()) return node;
	elementOfNode.set(node, s.el);
	const kids = kidsOf.get(s.el);
	if (kids) {
		kids.node = node;
		kidsOfNode.set(node, kids);
		kids.ordered = null;
		// Only what was read while the list was not whole is told again.
		if (kids.early.list || kids.early.empty) kids.version?.((v) => v + 1);
		if (kids.early.fromEnd) kids.order?.((v) => v + 1);
	}
	return node;
}

// A list or branch set again may have moved, added or taken children: the
// element whose node holds it (the nearest one up) sees its order anew.
setRegionListener((parent) => reorder(parent));

function reorder(parent: NativeNode | null): void {
	if (!followsChildren()) return;
	for (let n = parent; n; n = n.parent) {
		const kids = kidsOfNode.get(n);
		if (kids) {
			changed(kids);
			return;
		}
	}
}

setTextChangeListener((parent) => {
	if (!followsChildren()) return;
	const owner = emptyTextOwner.get(parent);
	if (owner) {
		owner.version?.((v) => v + 1);
		return;
	}
	for (let n = parent.parent; n; n = n.parent) {
		const kids = kidsOfNode.get(n);
		if (kids) {
			kids.version?.((v) => v + 1);
			return;
		}
	}
});

// Computed styles are shared between elements alike (styles.ts); what is
// built from them is shared too, read-only, so a list's rows do not each
// allocate the same objects again.
const shrinking = new WeakMap<Style, Style>();
const mergedText = new WeakMap<Style, WeakMap<Style, Style>>();

/**
 * The box of an element with an `aspect-ratio`. The host works out the ratio's
 * other side from a width that is a share before it knows of what, and a row
 * then shrinks one without the other. Said as what it comes to, it does not:
 * the item's basis in a row, and its parent's width in a block.
 */
function squared(box: Style, ctx: Ctx): Style {
	const { width, height, ...rest } = box;
	const out: Style = {
		...(ctx.flexParent ? { flexShrink: 1 } : {}),
		...rest,
	};
	const share = (size: unknown) =>
		typeof size === "string" && size.endsWith("%");
	const around = ctx.around();
	const row =
		ctx.flexParent &&
		around.display !== "grid" &&
		!String(around.flexDirection ?? "row").startsWith("col");
	// A share of a height that nothing sets is none.
	const unset = share(height) && around.height === undefined;
	if (height !== undefined && !unset) out.height = height;
	if (width === undefined) return out;
	if (!share(width) || out.height !== undefined) out.width = width;
	else if (
		row &&
		(box.flexBasis ?? "auto") === "auto" &&
		box.flex === undefined
	)
		out.flexBasis = width;
	else if (row || width !== "100%") out.width = width;
	return out;
}

/** A view's box: its computed box, and CSS's flex-shrink in a flex container. */
function boxOf(c: Computed, ctx: Ctx): Style {
	if (c.box.aspectRatio !== undefined && c.box.position !== "absolute")
		return squared(c.box, ctx);
	if (!ctx.flexParent || c.box.flexShrink !== undefined) return c.box;
	let box = shrinking.get(c.box);
	if (!box) {
		box = { flexShrink: 1, ...c.box };
		shrinking.set(c.box, box);
	}
	return box;
}

/** `outer` overridden by `inner`: the same object for the same two. */
function merged(outer: Style, inner: Style): Style {
	if (inner === NO_STYLE) return outer;
	let byInner = mergedText.get(outer);
	if (!byInner) {
		byInner = new WeakMap();
		mergedText.set(outer, byInner);
	}
	let style = byInner.get(inner);
	if (!style) {
		style = { ...outer, ...inner };
		byInner.set(inner, style);
	}
	return style;
}

/** Text props: a unitless line height (`1.5x`) becomes px against the font size. */
function textProps(style: Style): Style {
	const lh = style.lineHeight;
	if (typeof lh !== "string" || !lh.endsWith("x")) return style;
	let props = inPixels.get(style);
	if (!props) {
		const size = typeof style.fontSize === "number" ? style.fontSize : 16;
		props = { ...style, lineHeight: Number(lh.slice(0, -1)) * size };
		inPixels.set(style, props);
	}
	return props;
}

const inPixels = new WeakMap<Style, Style>();

/** The children's context: what this element hands down. */
function childCtx(s: Styled, ctx: Ctx, own: Style = NO_STYLE): Ctx {
	return {
		text: memo(() => merged(merged(ctx.text(), own), s.computed().text)),
		parent: s.el,
		around: () => s.computed().box,
		flexParent: untrack(s.computed).flex,
		siblings: { last: null },
		labelled: ctx.labelled,
		viewport: ctx.viewport,
	};
}

let labels = 0;

/** Keep `node`'s style props equal to `compute()`, patching what changed; returns the first. */
function bindStyle(node: NativeNode, compute: () => Style): Style {
	// The first style is flattened by the caller, into the node's props; it
	// is flattened here only if the style ever changes.
	let previous: Props | null = null;
	let initial: Style = NO_STYLE;
	let first = true;
	effect(() => {
		const next = compute();
		if (first) {
			initial = next;
			first = false;
			return;
		}
		const flat = flatten(next);
		const before = previous ?? flatten(initial);
		const patch: Props = {};
		for (const [key, value] of Object.entries(flat))
			if (before[key] !== value) patch[key] = value;
		for (const key of Object.keys(before))
			if (!(key in flat)) patch[key] = null;
		if (Object.keys(patch).length > 0) node.setProps(patch);
		previous = flat;
	});
	return initial;
}

const SHRINKS: Style = { flexShrink: 1 };

/** A text node holding a run, styled by what it inherits. */
function textRun(ctx: Ctx, run: Child[]): NativeNode {
	const node = new NativeNode("RCTText", {}, run);
	// Words in a flex row wrap when it lacks room, as any other item shrinks.
	const item = ctx.flexParent ? SHRINKS : NO_STYLE;
	node.props = flatten(
		bindStyle(node, () => textProps(merged(ctx.text(), item))),
	);
	return node;
}

// ─── Gestures ────────────────────────────────────────────────────

function gestureData(payload: unknown): { [key: string]: unknown } {
	const text: unknown =
		typeof payload === "object" && payload !== null
			? Reflect.get(payload, "text")
			: undefined;
	if (typeof text !== "string" || text === "") return {};
	try {
		const data: unknown = JSON.parse(text);
		return typeof data === "object" && data !== null && !Array.isArray(data)
			? Object.fromEntries(Object.entries(data))
			: {};
	} catch {
		return {};
	}
}

/**
 * `@click`, `@longpress`, `@pan` and `@swipe`, recognized natively: the node
 * tells orbit-host which it listens to (`gestures`, a set of flags), the host
 * recognizes them on the UI thread — the press feedback starts there, even
 * with this thread busy — and delivers the outcome here. A click fires on
 * release if the finger stayed put and nothing took the touch over (a scroll
 * view, a long press); a pan reports `phase`, `dx`, `dy`, `vx`, `vy` (dp,
 * dp/s); a swipe is a pan that ended fast, with its `direction`. Every one
 * says where the finger is (see `GestureEvent`).
 */
/**
 * What a gesture's handler receives. The native side gives a gesture to one
 * element, and does nothing of its own with it: a handler shared with a
 * browser may ask for both.
 */
class Gesture implements GestureEvent {
	readonly [data: string]: unknown;
	readonly type: string;

	constructor(type: string, data: { [key: string]: unknown }) {
		Object.assign(this, data);
		this.type = type;
	}

	preventDefault(): void {}
	stopPropagation(): void {}
}

function withEvents(node: NativeNode, attrs: Attrs): NativeNode {
	const { gestures } = attrs;
	if (gestures.size === 0) return node;
	let flags = 0;
	const byNative = new Map<string, [string, GestureHandler]>();
	for (const [name, handler] of gestures) {
		const gesture = GESTURES[name];
		flags |= gesture.flag;
		byNative.set(gesture.native, [gesture.type, handler]);
	}
	node.props.gestures = flags;
	node.onEvent = (type, payload) => {
		const entry = byNative.get(type);
		if (!entry) return;
		const [eventType, handler] = entry;
		handler(new Gesture(eventType, gestureData(payload)));
	};
	if (attrs.attributes.has("haptic")) bindHaptic(node, attrs);
	return node;
}

/** Keep the feedback a press gives equal to the element's `haptic` attribute. */
function bindHaptic(node: NativeNode, attrs: Attrs): void {
	let bound = false;
	effect(() => {
		const haptic = hapticCode(attributeOf(attrs, "haptic"));
		if (bound) node.setProps({ haptic });
		else node.props.haptic = haptic;
		bound = true;
	});
}

/** What a desktop asks of an element's node: its semantics, its states. */
function withSemantics(
	node: NativeNode,
	el: TElement,
	attrs: Attrs,
	s: Styled,
): NativeNode {
	node.states = attrs.states;
	bindFinish(node, "finish", () => s.computed().finish);
	bindFinish(node, "stack", () => s.computed().stack);
	if (attrs.attributes.has("id")) node.id = () => attributeOf(attrs, "id");
	// A field says its own.
	// A field tells its own focus and blur, with its text (`inputElement`).
	node.focusing =
		node.viewName === "OrbitTextInput" && attrs.focusing
			? { ...attrs.focusing, focus: undefined, blur: undefined }
			: attrs.focusing;
	node.keys = attrs.keys;
	node.mouse = attrs.mouse;
	node.contextmenu = attrs.contextmenu;
	node.drag = attrs.drag;
	node.wheel = attrs.wheel;
	bindSemantics(
		node,
		el.tag,
		attrs.gestures.has("@click"),
		attrs.keys !== null,
		attrs.attributes.keys(),
		(name) => attributeOf(attrs, name),
		() => s.computed(),
		attrs.contextmenu !== null,
	);
	return node;
}

function withMotion(node: NativeNode, attrs: Attrs, s: Styled): NativeNode {
	const { motion, style } = attrs;
	const own = style?.motion ?? [];
	if (motion === null && own.length === 0) return node;
	const bound = {
		...motionOf(
			own,
			(key) => motionAtRest(key, s),
			(end) => collecting?.push(end),
		),
		...motion,
	};
	afterCommit(() => bindMotion(node.tag, bound));
	return node;
}

/** What a motion property is worth when nothing sets it: the classes' opacity, else itself unmoved. */
function motionAtRest(key: string, s: Styled): number {
	if (key === "opacity") return Number(s.computed().box.opacity ?? 1);
	return key === "scale" || key === "visible" ? 1 : 0;
}

// A scrolling element: RCTScrollView (the viewport) around a content view
// that carries the element's padding, gap and flow.
function scrollElement(
	el: TElement,
	values: readonly unknown[],
	ctx: Ctx,
	attrs: Attrs,
	s: Styled,
): NativeNode {
	const split = (c: Computed) => {
		const outer: Style = {};
		const content: Style = {};
		// A scrolling grid lays its content container out as the grid.
		for (const [key, value] of Object.entries(boxOf(c, ctx)))
			(CONTENT_KEYS.has(key) || (key === "display" && value === "grid")
				? content
				: outer)[key] = value;
		if (c.flex && !content.display && content.flexDirection === undefined)
			content.flexDirection = "row";
		return { outer, content };
	};
	const container = new NativeNode(
		"RCTView",
		{},
		viewChildren(
			el.children,
			values,
			childCtx(s, ctx),
			untrack(s.computed).flex,
		),
	);
	container.props = flatten(
		bindStyle(container, () => split(s.computed()).content),
	);
	const node = new NativeNode("RCTScrollView", {}, [container]);
	node.props = flatten(bindStyle(node, () => split(s.computed()).outer));
	const { scrollY } = attrs;
	if (scrollY) afterCommit(() => bindScrollY(node.tag, scrollY));
	return withMotion(withSemantics(node, el, attrs, s), attrs, s);
}

// On the web a scrolling element's padding, gap and flow lay out its content;
// on native those belong to the scroll view's content container.
const CONTENT_KEYS = new Set([
	"padding",
	"paddingHorizontal",
	"paddingVertical",
	"paddingTop",
	"paddingBottom",
	"paddingLeft",
	"paddingRight",
	"gap",
	"rowGap",
	"columnGap",
	"flexDirection",
	"flexWrap",
	"alignItems",
	"alignContent",
	"justifyItems",
	"justifyContent",
	"gridTemplateColumns",
	"gridTemplateRows",
	"gridAutoColumns",
	"gridAutoRows",
	"gridAutoFlow",
]);

// ─── Text fields ─────────────────────────────────────────────────

/** An attribute's value: its single slot's value, or its parts joined. */
function attrValue(attr: TAttr, values: readonly unknown[]): unknown {
	const [only] = attr.parts;
	if (attr.parts.length === 1 && typeof only === "number") return values[only];
	return attr.parts
		.map((p) => (typeof p === "string" ? p : str(values[p])))
		.join("");
}

/** An attribute's value now: a function is called, and an effect follows it. */
function liveValue(attr: TAttr, values: readonly unknown[]): unknown {
	const now = (i: number) => {
		const v = values[i];
		return isGetter(v) ? v() : v;
	};
	const [only] = attr.parts;
	if (attr.parts.length === 1 && typeof only === "number") return now(only);
	return attr.parts
		.map((p) => (typeof p === "string" ? p : str(now(p))))
		.join("");
}

const KEYBOARDS: { [type: string]: string } = {
	email: "email",
	number: "numeric",
	tel: "phone",
	url: "url",
	search: "search",
	numeric: "numeric",
	decimal: "decimal",
};

// What CSS gives a placeholder by default (slate-400 in nebula's theme).
const PLACEHOLDER = "#94a3b8";

/** The event a field handler receives: the shape DOM handlers read. */
function fieldEvent(type: string, value: string, key?: string) {
	const target = { value };
	const nothing = () => {};
	return {
		type,
		key,
		target,
		currentTarget: target,
		preventDefault: nothing,
		stopPropagation: nothing,
	};
}

/** What `@paste` is given: files alone, a text goes in the field by itself. */
function pasteEvent(files: readonly File[]) {
	return {
		type: "paste",
		clipboardData: {
			types: ["Files"],
			files,
			items: files.map((file) => ({
				kind: "file",
				type: file.type,
				getAsFile: () => file,
			})),
			getData: () => "",
		},
		preventDefault: () => {},
		stopPropagation: () => {},
	};
}

function call(handler: unknown, event: unknown): void {
	if (typeof handler === "function") handler(event);
}

/**
 * `<input>` / `<textarea>`: a native text field. The field owns its text while
 * the user types — nothing round-trips through JS before a character shows —
 * and reports each change; a bound value is sent back only when it differs
 * from what the field last reported, so the caret never jumps.
 */
function inputElement(
	el: TElement,
	values: readonly unknown[],
	ctx: Ctx,
	attrs: Attrs,
	s: Styled,
): NativeNode {
	const raw = new Map<string, unknown>();
	for (const attr of el.attrs) raw.set(attr.name, attrValue(attr, values));
	const multiline = el.tag === "textarea";
	const live = (name: string) => {
		const attr = el.attrs.find((a) => a.name === name);
		return attr && liveValue(attr, values);
	};
	// What the attributes say, read together: a component gives them as
	// functions (nebula's Input does, for its type too).
	const said = () => {
		const type = (str(live("type")) || "text").toLowerCase();
		const rows = Number(str(live("rows")));
		const maxLength = Number(str(live("maxlength")));
		const inputmode = str(live("inputmode")).toLowerCase();
		const disabled = live("disabled") ?? false;
		const readOnly = live("readonly") ?? false;
		const spellcheck = live("spellcheck");
		return {
			placeholder: str(live("placeholder")),
			// Bounded: the host measures the field on one sample line per row.
			rows:
				Number.isFinite(rows) && rows > 0
					? Math.min(Math.floor(rows) || 1, MAX_ROWS)
					: multiline
						? 2
						: 1,
			secure: type === "password",
			keyboard: KEYBOARDS[inputmode] ?? KEYBOARDS[type] ?? "text",
			maxLength: Number.isFinite(maxLength) && maxLength > 0 ? maxLength : 0,
			editable: disabled === false && !live("?disabled"),
			readOnly: readOnly !== false || Boolean(live("?readonly")),
			autocomplete: str(live("autocomplete")),
			// Left out, the platform does as a browser.
			...(spellcheck == null
				? {}
				: { spellcheck: str(spellcheck) !== "false" }),
		};
	};
	const node = new NativeNode("OrbitTextInput", {}, []);
	const style = bindStyle(node, () => {
		const c = s.computed();
		return textProps({
			placeholderColor: c.placeholder ?? PLACEHOLDER,
			...ctx.text(),
			...c.text,
			...boxOf(c, ctx),
		});
	});
	const bound = raw.get(".value") ?? raw.get("value");
	let lastNative = isGetter(bound) ? str(untrack(bound)) : str(bound);
	let version = 0;
	node.props = {
		...flatten(style),
		...untrack(said),
		multiline,
		...(typeof raw.get("@paste") === "function" ? { takesFiles: true } : {}),
		text: lastNative,
		textVersion: version,
	};
	let mounted = false;
	effect(() => {
		const next = said();
		if (mounted) node.setProps(next);
		mounted = true;
	});
	if (isGetter(bound)) {
		let first = true;
		effect(() => {
			const next = str(bound());
			if (first) {
				first = false;
				return;
			}
			if (next === lastNative) return;
			lastNative = next;
			version += 1;
			// A field sized by its content is measured on what it now holds:
			// cleared after a send, it shrinks back.
			node.setProps(
				node.props.fieldSizing === "content"
					? { text: next, textVersion: version, measureText: next }
					: { text: next, textVersion: version },
			);
		});
	}
	let atFocus = lastNative;
	node.onEvent = (eventType, payload) => {
		const text: unknown =
			typeof payload === "object" && payload !== null
				? Reflect.get(payload, "text")
				: undefined;
		const value = typeof text === "string" ? text : lastNative;
		if (eventType === "topChange") {
			lastNative = value;
			// A field sized by its content grows with its lines: the host
			// measures this text (layout only — the field already shows it).
			if (node.props.fieldSizing === "content")
				node.setProps({ measureText: value });
			call(raw.get("@input"), fieldEvent("input", value));
		} else if (eventType === "topFocus") {
			atFocus = value;
			call(raw.get("@focus"), fieldEvent("focus", value));
		} else if (eventType === "topBlur") {
			if (value !== atFocus)
				call(raw.get("@change"), fieldEvent("change", value));
			call(raw.get("@blur"), fieldEvent("blur", value));
		} else if (eventType === "topPress") {
			call(raw.get("@click"), fieldEvent("click", lastNative));
		} else if (eventType === "topPaste") {
			const files = typeof text === "string" ? droppedFiles(text) : [];
			if (files.length > 0) call(raw.get("@paste"), pasteEvent(files));
		} else if (eventType === "topSubmit") {
			call(raw.get("@keydown"), fieldEvent("keydown", value, "Enter"));
		}
	};
	return withMotion(withSemantics(node, el, attrs, s), attrs, s);
}

// ─── Checkboxes and radio buttons ────────────────────────────────

/** The radio buttons of each `name`, whose choice is one. */
const radios = new Map<string, Set<() => void>>();

// What a browser draws, for one that no class sizes.
const CHOSEN = "#2563eb";
const TICK: SvgNode = {
	t: "svg",
	a: { viewBox: "0 0 16 16", fill: "none", stroke: "currentColor" },
	c: [
		{ t: "path", a: { d: "M4 8.5l2.5 2.5L12 5.5", "stroke-width": 2 }, c: [] },
	],
};
const DOT: SvgNode = {
	t: "svg",
	a: { viewBox: "0 0 16 16", fill: "currentColor" },
	c: [{ t: "circle", a: { cx: 8, cy: 8, r: 3 }, c: [] }],
};

/**
 * `<input type="checkbox">`, `type="radio"`: a box that is pressed. It turns
 * at once and says so (`@input`, `@change`, with `target.checked`), as in a
 * browser; a bound `.checked` turns it when its value changes. `checked:` and
 * `peer-checked:` follow. Without a size of its own it looks like a browser's.
 */
function toggleElement(
	type: "checkbox" | "radio",
	el: TElement,
	values: readonly unknown[],
	ctx: Ctx,
	attrs: Attrs,
): NativeNode {
	const raw = new Map<string, unknown>();
	for (const attr of el.attrs) raw.set(attr.name, attrValue(attr, values));
	const bound = (name: string): (() => boolean) => {
		const key = [`.${name}`, `?${name}`, name].find((k) => raw.has(k));
		const value = key === undefined ? false : raw.get(key);
		// `checked` alone, or `checked=""`, is checked.
		const truth = (v: unknown) => (key === name && v === "") || Boolean(v);
		return () => truth(isGetter(value) ? value() : value);
	};
	const wanted = { checked: bound("checked"), mixed: bound("indeterminate") };
	const checked = signal(untrack(wanted.checked));
	const mixed = signal(untrack(wanted.mixed));
	// Only a change of what the template says: what the user chose stays else.
	let first = true;
	const follow = memo(() => wanted.checked());
	const followMixed = memo(() => wanted.mixed());
	effect(() => {
		const [on, half] = [follow(), followMixed()];
		if (!first)
			untrack(() => {
				checked(on);
				mixed(half);
				if (on) uncheckOthers();
			});
		first = false;
	});
	attrs.attributes.set("checked", () => checked());
	attrs.attributes.set("indeterminate", () => mixed());
	if (!attrs.attributes.has("aria-checked"))
		attrs.attributes.set("aria-checked", () =>
			mixed() ? "mixed" : String(checked()),
		);

	const off = () => void checked(false);
	const name = type === "radio" ? (attributeOf(attrs, "name") ?? "") : "";
	const group = radios.get(name) ?? new Set();
	if (name !== "") {
		radios.set(name, group.add(off));
		collecting?.push(() => {
			group.delete(off);
			if (group.size === 0 && radios.get(name) === group) radios.delete(name);
		});
	}
	const uncheckOthers = () => {
		for (const other of group) if (other !== off) other();
	};

	const s = styled(el.tag, attrs, ctx);
	const plain = memo(() => s.computed().box.width === undefined);
	const tick = () => {
		const mark = new NativeNode("OrbitVector", {}, []);
		const style = bindStyle(mark, () => ({
			width: 14,
			height: 14,
			opacity: checked() ? 1 : 0,
		}));
		mark.props = {
			...flatten(style),
			vector: {
				color: colorToArgb("#ffffff"),
				root: type === "radio" ? DOT : TICK,
			},
		};
		return mark;
	};
	const node = new NativeNode("RCTView", {}, [
		region(plain, (bare) => (bare ? [tick()] : [])),
	]);
	node.props = flatten(
		bindStyle(node, () => {
			const box = boxOf(s.computed(), ctx);
			if (!plain()) return box;
			const on = checked() || mixed();
			// Over the box: Tailwind's base layer strips every field bare.
			return {
				...box,
				width: 16,
				height: 16,
				borderWidth: 1,
				borderColor: on ? CHOSEN : "#767676",
				borderRadius: type === "radio" ? 8 : 3,
				backgroundColor: on ? CHOSEN : "#ffffff",
			};
		}),
	);

	node.toggle = () => {
		if (attributeOf(attrs, "disabled") !== null) return;
		if (type === "radio" && checked()) return;
		checked(type === "radio" || !checked());
		mixed(false);
		uncheckOthers();
		const target = {
			checked: checked(),
			indeterminate: false,
			value: attributeOf(attrs, "value") ?? "on",
			name: attributeOf(attrs, "name") ?? "",
		};
		for (const event of ["input", "change"])
			call(raw.get(`@${event}`), {
				type: event,
				target,
				currentTarget: target,
			});
	};
	const pressed = attrs.gestures.get("@click");
	attrs.gestures.set("@click", (event) => {
		untrack(() => node.toggle?.());
		pressed?.(event);
	});
	withSemantics(node, { ...el, tag: type }, attrs, s);
	return withMotion(withEvents(node, attrs), attrs, s);
}

/** How far each key takes a range, in steps of a tenth or of its own. */
const RANGE_KEYS: Record<
	string,
	"least" | "most" | [steps: number, big: 0 | 1]
> = {
	ArrowLeft: [-1, 0],
	ArrowDown: [-1, 0],
	ArrowRight: [1, 0],
	ArrowUp: [1, 0],
	PageDown: [-1, 1],
	PageUp: [1, 1],
	Home: "least",
	End: "most",
};

/**
 * `<input type="range">`: pressed, dragged, or moved by the arrows, Page Up,
 * Page Down, Home and End. It moves at once and says so, `@input` as it goes
 * and `@change` once let go, with `target.value`; a bound value moves it when
 * it changes. `aria-orientation="vertical"` stands it up, its least at the
 * bottom. With `appearance-none` only its thumb is drawn, as tall as it is.
 */
function rangeElement(
	el: TElement,
	values: readonly unknown[],
	ctx: Ctx,
	attrs: Attrs,
): NativeNode {
	const raw = new Map<string, unknown>();
	for (const attr of el.attrs) raw.set(attr.name, attrValue(attr, values));
	const given = (name: string, otherwise: number): number => {
		const value = raw.get(raw.has(`.${name}`) ? `.${name}` : name);
		const read = isGetter(value) ? value() : value;
		const text = read === null || read === undefined ? "" : str(read);
		return text.trim() === "" || !Number.isFinite(Number(text))
			? otherwise
			: Number(text);
	};
	const least = () => given("min", 0);
	const most = () => Math.max(least(), given("max", 100));
	const step = () => {
		const said = given("step", 1);
		return said > 0 ? said : 1;
	};
	/** On a step, and in the range, without a float's dust. */
	const kept = (value: number): number => {
		const [low, high, by] = [least(), most(), step()];
		const steps = Math.min(
			Math.round((value - low) / by),
			Math.floor((high - low) / by + 1e-9),
		);
		return Number((low + Math.max(0, steps) * by).toPrecision(12));
	};
	const wanted = memo(() => given("value", (least() + most()) / 2));
	const moved = signal(untrack(wanted));
	let first = true;
	effect(() => {
		const next = wanted();
		if (!first) moved(next);
		first = false;
	});
	const current = memo(() => kept(moved()));
	const part = memo(() => {
		const span = most() - least();
		return span > 0 ? (current() - least()) / span : 0;
	});
	const upright = () => attributeOf(attrs, "aria-orientation") === "vertical";
	for (const [name, read] of [
		["aria-valuenow", current],
		["aria-valuemin", least],
		["aria-valuemax", most],
	] as const)
		attrs.attributes.set(name, () => String(read()));

	const s = styled(el.tag, attrs, ctx);
	const bare = memo(() => s.computed().bare === true);
	const size = memo(() => {
		const { box } = s.computed();
		const across = upright() ? box.width : box.height;
		return bare() && typeof across === "number" ? across : 16;
	});
	const child = (style: () => Style): NativeNode => {
		const node = new NativeNode("RCTView", {}, []);
		node.props = flatten(bindStyle(node, style));
		return node;
	};
	/** A bar along the range, from its least. */
	const bar = (color: string, share: () => number) =>
		child(() => ({
			position: "absolute",
			borderRadius: 2,
			backgroundColor: color,
			...(bare() ? { display: "none" } : {}),
			...(upright()
				? {
						left: size() / 2 - 2,
						width: 4,
						bottom: 0,
						height: percent(share()),
					}
				: { top: size() / 2 - 2, height: 4, left: 0, width: percent(share()) }),
		}));
	const thumb = child(() => {
		const at = upright() ? 1 - part() : part();
		return {
			position: "absolute",
			width: size(),
			height: size(),
			borderRadius: size() / 2,
			// Its middle would leave the range at both ends: it stays inside.
			...(upright()
				? { left: 0, top: percent(at), shiftYPercent: -100 * at }
				: { top: 0, left: percent(at), shiftXPercent: -100 * at }),
			...(bare()
				? { backgroundColor: "#ffffff", borderWidth: 1, borderColor: "#a1a1aa" }
				: { backgroundColor: CHOSEN }),
		};
	});
	const node = new NativeNode("RCTView", {}, [
		bar("#d4d4d8", () => 1),
		bar(CHOSEN, part),
		thumb,
	]);
	node.props = flatten(
		bindStyle(node, () => {
			const box = boxOf(s.computed(), ctx);
			if (bare()) return box;
			// Over the box: Tailwind's base layer strips every field bare.
			const along = upright() ? "height" : "width";
			return {
				...box,
				[along]: box[along] ?? 129,
				[upright() ? "width" : "height"]: size(),
			};
		}),
	);

	const off = () => attributeOf(attrs, "disabled") !== null;
	const tell = (type: "input" | "change") => {
		const target = {
			get value() {
				return String(current());
			},
			// What a handler that refuses the move writes back.
			set value(to: string) {
				moved(kept(Number(to)));
			},
			get valueAsNumber() {
				return current();
			},
			name: attributeOf(attrs, "name") ?? "",
		};
		call(raw.get(`@${type}`), { type, target, currentTarget: target });
	};
	/** Whether it moved. */
	const go = (to: number): boolean => {
		const before = current();
		moved(kept(to));
		if (current() === before) return false;
		tell("input");
		return true;
	};
	const toPoint = (event: GestureEvent): boolean => {
		const box = boxesOf(node);
		if (!box) return false;
		const long = (upright() ? box.height : box.width) - size();
		if (long <= 0) return false;
		const along = upright()
			? box.y + box.height - Number(event.pageY)
			: Number(event.pageX) - box.x;
		const share = Math.min(1, Math.max(0, (along - size() / 2) / long));
		return go(least() + share * (most() - least()));
	};
	const pressed = attrs.gestures.get("@click");
	attrs.gestures.set("@click", (event) => {
		untrack(() => {
			if (!off() && toPoint(event)) tell("change");
		});
		pressed?.(event);
	});
	let dragged = false;
	const panned = attrs.gestures.get("@pan");
	attrs.gestures.set("@pan", (event) => {
		untrack(() => {
			if (off()) return;
			if (event.phase === "start") dragged = false;
			if (event.phase !== "cancel" && toPoint(event)) dragged = true;
			if (event.phase === "end" || event.phase === "cancel") {
				if (dragged) tell("change");
				dragged = false;
			}
		});
		panned?.(event);
	});
	const typed = attrs.keys?.keydown;
	attrs.keys = {
		...attrs.keys,
		keydown: (event) => {
			typed?.(event);
			if (event.defaultPrevented || off()) return;
			// A press by the keyboard is one in the middle.
			if (event.key === "Enter" || event.key === " ") event.preventDefault();
			const by = RANGE_KEYS[event.key];
			if (by === undefined || event.ctrlKey || event.altKey || event.metaKey)
				return;
			event.preventDefault();
			untrack(() => {
				const big = Math.max(step(), (most() - least()) / 10);
				const to =
					by === "least"
						? least()
						: by === "most"
							? most()
							: current() + by[0] * (by[1] ? big : step());
				if (go(to)) tell("change");
			});
		},
	};
	withSemantics(node, { ...el, tag: "range" }, attrs, s);
	return withMotion(withEvents(node, attrs), attrs, s);
}

const percent = (share: number): string => `${Math.round(share * 1e4) / 100}%`;

/** The field a `<label>` holds, if it names none by its `for`. */
function heldField(at: NativeNode): NativeNode | null {
	for (const child of at.flatChildren()) {
		const own =
			child.toggle || child.select || child.viewName === "OrbitTextInput";
		const found = own ? child : heldField(child);
		if (found) return found;
	}
	return null;
}

/** A label names the field it holds, as one with a `for` does. */
function nameHeld(node: NativeNode, attrs: Attrs): void {
	if (!attrs.attributes.has("for") && heldField(node))
		attrs.attributes.set("for", () => heldField(node)?.id?.() ?? null);
}

/** A press on a `<label>` is one on the checkbox it names. */
function labelPress(node: NativeNode, attrs: Attrs): void {
	if (attrs.gestures.size > 0 || !attrs.attributes.has("for")) return;
	node.props.gestures = GESTURES["@click"].flag;
	node.onEvent = (type) => {
		if (type !== "topPress") return;
		const named = attributeOf(attrs, "for");
		if (named) untrack(() => namedNode(named)?.toggle?.());
	};
}

// ─── Lists of choices ────────────────────────────────────────────

/** An `<option>`, or an `<optgroup>`'s title. */
interface Choice {
	label: string;
	value: string;
	title: boolean;
	disabled: boolean;
	/** `hidden`: it can be the one shown, and is not in the list. */
	hidden: boolean;
	selected: boolean;
}

/** What a `<select>` holds (reactive). */
function choicesOf(
	nodes: readonly TNode[],
	values: readonly unknown[],
	off = false,
): Choice[] {
	const out: Choice[] = [];
	const textIn = (list: readonly TNode[]): string => {
		const read = (v: unknown): string =>
			isGetter(v)
				? read(v())
				: Array.isArray(v)
					? v.map(read).join("")
					: str(v);
		const texts = list.flatMap((n) =>
			n.kind === "el"
				? [textIn(n.children)]
				: n.parts.map((p) => (typeof p === "string" ? p : read(values[p]))),
		);
		return texts.join("").replace(/\s+/g, " ").trim();
	};
	const visit = (v: unknown): void => {
		if (isGetter(v)) visit(v());
		else if (Array.isArray(v)) v.forEach(visit);
		else if (isTemplateResult(v))
			out.push(...choicesOf(parse(v.strings), slotValues(v), off));
	};
	for (const n of nodes) {
		if (n.kind === "text") {
			for (const part of n.parts)
				if (typeof part === "number") visit(values[part]);
			continue;
		}
		const read = (name: string): string | null => {
			const attr = n.attrs.find((a) => a.name.replace(/^[?.]/, "") === name);
			if (!attr) return null;
			const raw = attrValue(attr, values);
			const value = isGetter(raw) ? raw() : raw;
			if (value === null || value === undefined || value === false) return null;
			return value === true ? "" : str(value);
		};
		const disabled = off || read("disabled") !== null;
		const said = {
			disabled,
			hidden: read("hidden") !== null,
			selected: read("selected") !== null,
		};
		if (n.tag === "optgroup") {
			const label = read("label") ?? "";
			out.push({ ...said, label, value: "", title: true, selected: false });
			out.push(...choicesOf(n.children, values, disabled));
		} else if (n.tag === "option") {
			const text = textIn(n.children);
			out.push({
				...said,
				label: read("label") || text,
				value: read("value") ?? text,
				title: false,
			});
		}
	}
	return out;
}

const CHEVRON: SvgNode = {
	t: "svg",
	a: { viewBox: "0 0 16 16", fill: "none", stroke: "currentColor" },
	c: [{ t: "path", a: { d: "M4 6l4 4 4-4", "stroke-width": 1.5 }, c: [] }],
};

/** Letters typed closer than this, in ms, look for one word. */
const TYPED_TOGETHER = 1000;
let selects = 0;

/** Presses on `node` do this. */
function onPress(node: NativeNode, press: () => void): void {
	node.props.gestures = GESTURES["@click"].flag;
	node.onEvent = (type) => {
		if (type === "topPress") untrack(press);
	};
}

function selectElement(
	el: TElement,
	values: readonly unknown[],
	ctx: Ctx,
	attrs: Attrs,
): NativeNode {
	const raw = new Map<string, unknown>();
	for (const attr of el.attrs) raw.set(attr.name, attrValue(attr, values));
	if (attributeOf(attrs, "multiple") !== null)
		throw new E_ORBIT_UNSUPPORTED_ELEMENT([
			"select multiple",
			"has no native mapping yet",
		]);
	const choices = memo(() => choicesOf(el.children, values));
	const marked = memo(() => {
		const at = choices().filter((one) => one.selected && !one.title);
		return at.at(-1)?.value ?? null;
	});
	const wanted = memo((): string | null => {
		const value = raw.get(raw.has(".value") ? ".value" : "value");
		const read = isGetter(value) ? value() : value;
		return read === null || read === undefined ? null : str(read);
	});
	/** What was chosen last, by the user or by `.value`: null for neither. */
	const chosen = signal<string | null>(untrack(wanted));
	let first = true;
	effect(() => {
		const next = wanted();
		if (!first) chosen(next);
	});
	effect(() => {
		marked();
		if (!first) chosen(untrack(wanted));
	});
	first = false;
	const current = memo((): number => {
		const list = choices();
		const value = chosen() ?? marked();
		return list.findIndex(
			(one) =>
				!one.title && (value === null ? !one.disabled : one.value === value),
		);
	});
	const shown = memo(() => choices()[current()]?.label ?? "");

	selects += 1;
	const name = `orbit-select-${selects}`;
	const open = signal(false);
	/** The one the keyboard or the mouse is on, in the open list. */
	const active = signal(-1);
	const given = (key: string, value: () => string | null) => {
		if (!attrs.attributes.has(key)) attrs.attributes.set(key, value);
	};
	given("role", () => "combobox");
	given("aria-expanded", () => String(open()));
	given("aria-activedescendant", () =>
		open() && active() >= 0 ? `${name}-${active()}` : null,
	);

	const s = styled(el.tag, attrs, ctx);
	const inside = childCtx(s, ctx);
	const bare = memo(() => s.computed().bare === true);
	const sized = memo(() => s.computed().box.width !== undefined);
	const write = (content: string | (() => string)): NativeNode => {
		const node = new NativeNode("RCTText", {}, [rawText(content)]);
		node.props = flatten(bindStyle(node, () => textProps(inside.text())));
		return node;
	};
	// As wide as its widest choice, whichever shows.
	const widest = new NativeNode("RCTView", { height: 0, overflow: "hidden" }, [
		region(
			() => (sized() ? [] : choices().map((one) => one.label)),
			(labels) =>
				Array.isArray(labels) ? labels.map((l) => write(str(l))) : [],
		),
	]);
	if (currentHost().semantics === true)
		widest.props.semantics = { hidden: true };
	const label = new NativeNode("RCTView", {}, [widest, write(shown)]);
	label.props = flatten(
		bindStyle(label, () => {
			// One line, whatever does not fit in it cut.
			const { lineHeight } = textProps(inside.text());
			const line = typeof lineHeight === "number" ? lineHeight : undefined;
			return {
				flexGrow: 1,
				flexShrink: 1,
				overflow: "hidden",
				...(line === undefined ? {} : { maxHeight: line }),
			};
		}),
	);
	const arrow = new NativeNode("OrbitVector", {}, []);
	const drawn = () => {
		const { color } = inside.text();
		return {
			color: colorToArgb(typeof color === "string" ? color : "#000000"),
			root: CHEVRON,
		};
	};
	arrow.props = {
		...flatten(
			bindStyle(arrow, () => ({
				width: 16,
				height: 16,
				marginLeft: 4,
				...(bare() ? { display: "none" } : {}),
			})),
		),
		vector: untrack(drawn),
	};
	let painted = false;
	effect(() => {
		const vector = drawn();
		if (painted) arrow.setProps({ vector });
		painted = true;
	});
	const node = new NativeNode("RCTView", {}, [label, arrow]);
	node.props = flatten(
		bindStyle(node, () => {
			const box = boxOf(s.computed(), ctx);
			return {
				flexDirection: "row",
				alignItems: "center",
				...(ctx.flexParent || box.width !== undefined || box.position
					? {}
					: { alignSelf: "flex-start" }),
				...box,
			};
		}),
	);

	const off = () => attributeOf(attrs, "disabled") !== null;
	const choose = (at: number) => {
		const one = untrack(choices)[at];
		if (!one || one.title || one.disabled || at === untrack(current)) return;
		chosen(one.value);
		const target = {
			get value() {
				return choices()[current()]?.value ?? "";
			},
			set value(to: string) {
				chosen(to);
			},
			get selectedIndex() {
				const before = choices().slice(0, current() + 1);
				return before.filter((c) => !c.title).length - 1;
			},
			name: attributeOf(attrs, "name") ?? "",
		};
		for (const type of ["input", "change"])
			call(raw.get(`@${type}`), { type, target, currentTarget: target });
	};
	const usable = (at: number): boolean => {
		const one = choices()[at];
		return one !== undefined && !one.title && !one.disabled && !one.hidden;
	};
	/** The first that can be chosen from `at` on, by `by`; -1 when none. */
	const next = (at: number, by: 1 | -1): number => {
		for (let i = at; i >= 0 && i < choices().length; i += by)
			if (usable(i)) return i;
		return -1;
	};

	let list: OpenList | null = null;
	const close = () => {
		list?.close();
		list = null;
		open(false);
	};
	collecting?.push(close);
	const show = () => {
		const box = boxesOf(node);
		if (off() || !box || list) return;
		active(current());
		open(true);
		list = openList({
			name,
			box,
			choices,
			current,
			active,
			choose: (at) => {
				close();
				choose(at);
			},
			close,
		});
	};
	const go = (at: number) => {
		if (at < 0) return;
		active(at);
		list?.reveal(at);
	};

	let word = "";
	let typedAt = 0;
	/** The next choice that starts with what was typed. */
	const find = (letter: string): number => {
		const now = Date.now();
		word = now - typedAt > TYPED_TOGETHER ? letter : word + letter;
		typedAt = now;
		// The same letter again and again: each that starts with it, in turn.
		const same = [...word].every((c) => c === word[0]);
		const start = (same ? (word[0] ?? "") : word).toLowerCase();
		const from = (open() ? active() : current()) + (same ? 1 : 0);
		const count = choices().length;
		for (let i = 0; i < count; i++) {
			const at = (Math.max(0, from) + i) % count;
			if (usable(at) && choices()[at]?.label.toLowerCase().startsWith(start))
				return at;
		}
		return -1;
	};

	const pressed = attrs.gestures.get("@click");
	attrs.gestures.set("@click", (event) => {
		pressed?.(event);
		untrack(() => (list ? close() : show()));
	});
	const typed = attrs.keys?.keydown;
	const keyed = (event: KeyPress) => {
		const { key } = event;
		if (event.ctrlKey || event.metaKey) return;
		const letter = [...key].length === 1 && (key !== " " || word !== "");
		if (letter && !event.altKey) {
			const recent = Date.now() - typedAt <= TYPED_TOGETHER;
			if (key !== " " || recent) {
				event.preventDefault();
				const at = find(key);
				if (at < 0) return;
				if (list) go(at);
				else choose(at);
				return;
			}
		}
		const at = active();
		const last = choices().length - 1;
		if (!list) {
			if (key !== "ArrowDown" && key !== "ArrowUp") return;
			event.preventDefault();
			show();
			return;
		}
		// The list has the keyboard: nothing around it hears of the key.
		event.stopPropagation();
		if (key !== "Tab") event.preventDefault();
		const page = 8;
		if (key === "ArrowDown") go(next(at + 1, 1));
		else if (key === "ArrowUp") go(next(at - 1, -1));
		else if (key === "Home") go(next(0, 1));
		else if (key === "End") go(next(last, -1));
		else if (key === "PageDown") go(next(Math.min(last, at + page), -1));
		else if (key === "PageUp") go(next(Math.max(0, at - page), 1));
		else if (key === "Escape" || key === "Tab") close();
		else if (key === "Enter" || key === " ") {
			close();
			choose(at);
		}
	};
	attrs.keys = {
		...attrs.keys,
		keydown: (event) => {
			typed?.(event);
			if (!event.defaultPrevented && !off()) untrack(() => keyed(event));
		},
	};
	node.select = true;
	withSemantics(node, el, attrs, s);
	return withMotion(withEvents(node, attrs), attrs, s);
}

interface OpenList {
	close: () => void;
	/** Scroll it so that this choice shows. */
	reveal: (at: number) => void;
}

interface ListOptions {
	name: string;
	/** The `<select>`'s. */
	box: Box;
	choices: () => Choice[];
	current: () => number;
	active: Signal<number>;
	choose: (at: number) => void;
	close: () => void;
}

/** Around the list's rows, its border counted. */
const LIST_EDGE = 5;
/** Between the list and the `<select>`, or the window's edge. */
const LIST_GAP = 4;

/** A `<select>`'s choices, in a layer that takes every press. */
function openList(to: ListOptions): OpenList {
	const { name, box, choices, active } = to;
	const semantics = currentHost().semantics === true;
	// A finger wants more room than a mouse.
	const rowHeight = currentHost().states === true ? 28 : 44;
	const dark = colorScheme() === "dark";
	const ink = dark ? "#e5e7eb" : "#111827";
	const muted = dark ? "#9ca3af" : "#6b7280";
	const over = dark ? "#374151" : "#e5e7eb";

	const rowOf = (one: Choice, at: number): NativeNode => {
		const text = new NativeNode(
			"RCTText",
			flatten({
				fontSize: one.title ? 12 : 14,
				lineHeight: 20,
				color: one.title || one.disabled ? muted : ink,
				...(one.title ? { fontWeight: "600" } : {}),
			}),
			[rawText(one.label)],
		);
		const row = new NativeNode("RCTView", {}, [text]);
		row.props = flatten(
			bindStyle(row, () => ({
				height: rowHeight,
				justifyContent: "center",
				paddingHorizontal: 10,
				borderRadius: 4,
				overflow: "hidden",
				backgroundColor: active() === at ? over : "transparent",
			})),
		);
		if (one.title) return row;
		if (semantics)
			row.props.semantics = {
				role: "option",
				id: `${name}-${at}`,
				tabindex: -1,
				selected: at === to.current(),
				...(one.disabled ? { disabled: true } : { press: true }),
			} satisfies Semantics;
		if (one.disabled) return row;
		row.mouse = {
			mouseenter: ({ moved }) => {
				if (moved) active(at);
			},
		};
		onPress(row, () => to.choose(at));
		return row;
	};

	const listed = () =>
		choices().flatMap((one, at) => (one.hidden ? [] : [{ one, at }]));
	const rows = new NativeNode("RCTView", {}, [
		region(listed, () => listed().map(({ one, at }) => rowOf(one, at))),
	]);
	const scroller = new NativeNode("RCTScrollView", { flexShrink: 1 }, [rows]);
	/** Where it is, those under way counted: the host tells later. */
	let offset = 0;
	scroller.scrollListeners.push((y) => {
		offset = y;
	});

	const page = currentPage();
	const size = page?.size ?? viewportSize;
	const { width, height } = size();
	const below = height - box.y - box.height;
	const wants = () => listed().length * rowHeight + 2 * LIST_EDGE;
	const under = below >= Math.min(wants(), box.y) + 2 * LIST_GAP;
	const room = Math.max(rowHeight, (under ? below : box.y) - 2 * LIST_GAP);
	const tall = () => Math.min(wants(), room);
	// From the side it has more room on.
	const fromRight = box.x + box.width / 2 > width / 2;

	const panel = new NativeNode("RCTView", {}, [scroller]);
	panel.props = flatten(
		bindStyle(panel, () => ({
			position: "absolute",
			...(under
				? { top: box.y + box.height + LIST_GAP }
				: { bottom: height - box.y + LIST_GAP }),
			...(fromRight
				? { right: Math.max(LIST_GAP, width - box.x - box.width) }
				: { left: Math.max(LIST_GAP, box.x) }),
			minWidth: box.width,
			maxWidth: width - 2 * LIST_GAP,
			height: tall(),
			padding: LIST_EDGE - 1,
			borderWidth: 1,
			borderRadius: 8,
			borderColor: dark ? "#374151" : "#d1d5db",
			backgroundColor: dark ? "#1f2937" : "#ffffff",
			shadowX: 0,
			shadowY: 4,
			shadowBlur: 12,
			shadowColor: "rgba(0,0,0,0.16)",
		})),
	);
	if (semantics) panel.props.semantics = { role: "listbox" };
	const behind = new NativeNode(
		"RCTView",
		{ position: "absolute", left: 0, right: 0, top: 0, bottom: 0 },
		[],
	);
	if (semantics) behind.props.semantics = { hidden: true, tabindex: -1 };
	onPress(behind, to.close);

	const reveal = (at: number) => {
		const row = listed().findIndex((each) => each.at === at);
		if (row < 0) return;
		const seen = tall() - 2 * LIST_EDGE;
		const top = row * rowHeight;
		const lowest = Math.max(0, wants() - 2 * LIST_EDGE - seen);
		const wish = Math.min(Math.max(offset, top + rowHeight - seen), top);
		const target = Math.min(Math.max(0, wish), lowest);
		if (target === offset) return;
		treeHost().scroll(scroller.tag, target - offset, false);
		offset = target;
	};
	const close = openLayer(() => [behind, panel], {});
	afterCommit(() => reveal(untrack(() => active())));
	// Elsewhere once the window is resized.
	let first = true;
	effect(() => {
		size();
		if (!first) untrack(to.close);
		first = false;
	});
	return { close, reveal };
}

// ─── Images ──────────────────────────────────────────────────────

// Bytes handed to an image are numbered so that new bytes reload the view
// even under the same node.
let bytesVersion = 0;

const SCHEME = /^([a-z][a-z0-9+.-]*):/i;

/** An address as an error quotes it: a `data:` URL can be megabytes long. */
function quoted(src: string): string {
	return src.length > 80 ? `${src.slice(0, 80)}…` : src;
}

/**
 * Where `src` points, in the form the host loads: `https://…`, `file:<path>`,
 * `content://…` (what Android's pickers return), `asset:<name>` for a file
 * bundled with the app, or `bytes:<n>` for bytes the app hands over (they are
 * sent to the host's memory at the next commit, never written to disk).
 */
function imageSource(node: NativeNode, value: unknown): string {
	if (value instanceof Uint8Array || value instanceof ArrayBuffer) {
		node.pendingBytes =
			value instanceof Uint8Array ? value : new Uint8Array(value);
		bytesVersion += 1;
		return `bytes:${bytesVersion}`;
	}
	node.pendingBytes = null;
	const src = str(value).trim();
	if (src === "") return "";
	const scheme = SCHEME.exec(src)?.[1]?.toLowerCase();
	if (scheme === undefined) {
		// `//host/a.png` borrows a page's scheme in a browser; an app has no page.
		if (src.startsWith("//")) {
			throw new E_ORBIT_IMAGE_SOURCE([
				quoted(src),
				"a scheme-relative address names no scheme: write https://",
			]);
		}
		return src.startsWith("/")
			? `file:${src}`
			: `asset:${src.replace(/^\.\//, "")}`;
	}
	if (scheme === "https" || scheme === "content") return src;
	if (scheme === "file") {
		// file:///data/x.jpg and file:/data/x.jpg name the same path.
		const path = src.slice(5).replace(/^\/\/(?=\/)/, "");
		try {
			return `file:${decodeURIComponent(path)}`;
		} catch {
			throw new E_ORBIT_IMAGE_SOURCE([quoted(src), "not a valid file URL"]);
		}
	}
	if (scheme === "http") throw new E_ORBIT_INSECURE_IMAGE_URL([quoted(src)]);
	throw new E_ORBIT_IMAGE_SOURCE([
		quoted(src),
		`${scheme}: is not an image source (https:, file:, content:, a bundled asset or bytes)`,
	]);
}

/**
 * `<img>`: an image the host decodes off the UI thread, at the size its box
 * is laid out to, and keeps in a bounded memory cache. Sized by its classes
 * (`w-*`, `h-*`, `size-*`, `aspect-*`): the box does not wait for the image
 * to learn its size. `object-*` fits it, `rounded-*` clips it, `alt` is what
 * the screen reader says.
 */
function imgElement(
	el: TElement,
	values: readonly unknown[],
	attrs: Attrs,
	s: Styled,
	ctx: Ctx,
): NativeNode {
	const raw = new Map<string, unknown>();
	for (const attr of el.attrs) raw.set(attr.name, attrValue(attr, values));
	const node = new NativeNode("OrbitImage", {}, []);
	const style = bindStyle(node, () => boxOf(s.computed(), ctx));
	const src = raw.get("src");
	const alt = raw.get("alt");
	// An address written in the template is the developer's: a refusal throws.
	// One that comes from data (a slot) is the content's: that image shows
	// nothing and the refusal goes to `mount`'s `onError`, as a browser shows a
	// broken image and draws the rest of the page.
	const fromData =
		el.attrs
			.find((attr) => attr.name === "src")
			?.parts.some((part) => typeof part === "number") ?? false;
	const source = (value: unknown): string => {
		if (!fromData) return imageSource(node, value);
		try {
			return imageSource(node, value);
		} catch (error) {
			if (
				error instanceof E_ORBIT_INSECURE_IMAGE_URL ||
				error instanceof E_ORBIT_IMAGE_SOURCE
			) {
				report(error);
				return "";
			}
			throw error;
		}
	};
	const initial = isGetter(src) ? untrack(src) : src;
	node.props = {
		...flatten(style),
		src: source(initial),
		alt: str(isGetter(alt) ? untrack(alt) : alt),
	};
	if (isGetter(alt)) {
		let mounted = false;
		effect(() => {
			const next = str(alt());
			if (mounted) node.setProps({ alt: next });
			mounted = true;
		});
	}
	if (isGetter(src)) {
		let first = true;
		effect(() => {
			const next = src();
			if (first) {
				first = false;
				return;
			}
			node.setProps({ src: source(next) });
		});
	}
	withSemantics(node, el, attrs, s);
	return withMotion(withEvents(node, attrs), attrs, s);
}

// ─── SVG ─────────────────────────────────────────────────────────

/** What orbit-host draws (`crates/orbit-host/src/vector.rs`); anything else is refused. */
const SVG_TAGS = new Set([
	"svg",
	"g",
	"path",
	"rect",
	"circle",
	"ellipse",
	"line",
	"polyline",
	"polygon",
	"title",
	"desc",
	"metadata",
]);

/** The attributes the host reads; the rest (xmlns, aria-*, class) stay here. */
const SVG_ATTRS = new Set([
	"viewBox",
	"preserveAspectRatio",
	"width",
	"height",
	"fill",
	"stroke",
	"stroke-width",
	"stroke-linecap",
	"stroke-linejoin",
	"stroke-miterlimit",
	"stroke-dasharray",
	"fill-rule",
	"fill-opacity",
	"stroke-opacity",
	"opacity",
	"shape-rendering",
	"transform",
	"d",
	"x",
	"y",
	"rx",
	"ry",
	"cx",
	"cy",
	"r",
	"x1",
	"y1",
	"x2",
	"y2",
	"points",
]);

type SvgNode = {
	t: string;
	a: { [name: string]: string | number };
	c: SvgNode[];
};

/** A paint attribute as the host reads it: ARGB, or `none` / `currentColor`. */
function svgPaint(value: string): string | number {
	const v = value.trim();
	if (v === "none" || v === "currentColor") return v;
	return colorToArgb(v);
}

/** An svg element and what it holds, read now (inside the drawing's effect). */
function svgTree(el: TElement, values: readonly unknown[]): SvgNode {
	if (!SVG_TAGS.has(el.tag)) {
		throw new E_ORBIT_UNSUPPORTED_ELEMENT([
			el.tag,
			"inside <svg> is not drawn: paths, basic shapes and g are",
		]);
	}
	const a: SvgNode["a"] = {};
	for (const attr of el.attrs) {
		if (!SVG_ATTRS.has(attr.name)) continue;
		const raw = attrValue(attr, values);
		const value = isGetter(raw) ? raw() : raw;
		if (value === null || value === undefined || value === false) continue;
		const text = str(value);
		if (attr.name !== "fill" && attr.name !== "stroke") {
			a[attr.name] = text;
			continue;
		}
		// A paint written in the template is the developer's: a colour orbit
		// cannot read throws. One from data is reported and left to its
		// default, as an image from data that cannot load.
		const fromData = attr.parts.some((part) => typeof part === "number");
		try {
			a[attr.name] = svgPaint(text);
		} catch (error) {
			if (!fromData || !(error instanceof E_ORBIT_INVALID_COLOR)) throw error;
			report(error);
		}
	}
	return { t: el.tag, a, c: svgChildren(el.children, values) };
}

/** Child elements, through the slots between them (`${body}`, lists, getters). */
function svgChildren(nodes: TNode[], values: readonly unknown[]): SvgNode[] {
	const out: SvgNode[] = [];
	const visit = (v: unknown): void => {
		if (isGetter(v)) visit(v());
		else if (Array.isArray(v)) v.forEach(visit);
		else if (isTemplateResult(v))
			out.push(...svgChildren(parse(v.strings), slotValues(v)));
	};
	for (const n of nodes) {
		if (n.kind === "el") out.push(svgTree(n, values));
		else
			for (const part of n.parts)
				if (typeof part === "number") visit(values[part]);
	}
	return out;
}

/** A length attribute in px (`24`, `24px`), or undefined for anything else (`100%`). */
function svgLength(el: TElement, name: string, values: readonly unknown[]) {
	const attr = el.attrs.find((a) => a.name === name);
	if (!attr) return undefined;
	const raw = attrValue(attr, values);
	const n = Number(str(isGetter(raw) ? untrack(raw) : raw).replace(/px$/, ""));
	return Number.isFinite(n) && n > 0 ? n : undefined;
}

/**
 * `<svg>`: a vector view orbit-host draws from its paths. The class gives its
 * box and its text colour (what `currentColor` paints with, else the colour
 * it inherits); `width` / `height` size it when the class does not, and the
 * viewBox keeps its proportions.
 */
function svgElement(
	el: TElement,
	values: readonly unknown[],
	ctx: Ctx,
	attrs: Attrs,
	s: Styled,
): NativeNode {
	const node = new NativeNode("OrbitVector", {}, []);
	const box = bindStyle(node, () => boxOf(s.computed(), ctx));
	const sized: Style = {};
	const width = svgLength(el, "width", values);
	const height = svgLength(el, "height", values);
	if (width !== undefined && box.width === undefined) sized.width = width;
	if (height !== undefined && box.height === undefined) sized.height = height;
	const viewBox = el.attrs.find((a) => a.name === "viewBox");
	const numbers = viewBox
		? str(attrValue(viewBox, values))
				.trim()
				.split(/[\s,]+/)
				.map(Number)
		: [];
	const [, , vw, vh] = numbers;
	if (
		vw !== undefined &&
		vh !== undefined &&
		vw > 0 &&
		vh > 0 &&
		box.aspectRatio === undefined &&
		(sized.width === undefined || sized.height === undefined)
	) {
		sized.aspectRatio = vw / vh;
	}
	const color = (): string => {
		const value = s.computed().text.color ?? ctx.text().color ?? "#000000";
		return typeof value === "string" ? value : "#000000";
	};
	const describe = () => {
		const root = svgTree(el, values);
		const { fill, stroke, ...rest } = s.computed().paint ?? {};
		if (fill !== undefined) root.a.fill = svgPaint(fill);
		if (stroke !== undefined) root.a.stroke = svgPaint(stroke);
		Object.assign(root.a, rest);
		return { color: colorToArgb(color()), root };
	};
	let first = true;
	let initial: ReturnType<typeof describe> | null = null;
	effect(() => {
		const next = describe();
		if (first) {
			first = false;
			initial = next;
		} else {
			node.setProps({ vector: next });
		}
	});
	node.props = { ...flatten({ ...sized, ...box }), vector: initial };
	withSemantics(node, el, attrs, s);
	return withMotion(withEvents(node, attrs), attrs, s);
}

/**
 * `flex` or `grid`: a container, whatever its tag. A link, a label or a span
 * laid out so holds items (an icon beside its text), as in CSS, not a text.
 * Read once, as the other choices of a native node are.
 */
function isContainer(s: Styled): boolean {
	const { flex, box } = untrack(s.computed);
	return flex || box.display === "grid";
}

function element(
	el: TElement,
	values: readonly unknown[],
	ctx: Ctx,
): NativeNode {
	if (UNSUPPORTED.has(el.tag)) {
		throw new E_ORBIT_UNSUPPORTED_ELEMENT([
			el.tag,
			"has no native mapping yet",
		]);
	}
	const attrs = readAttrs(el, values);
	const field =
		el.tag === "input" || el.tag === "textarea" || el.tag === "select";
	if (field && ctx.labelled && !attrs.attributes.has("id"))
		attrs.attributes.set("id", ctx.labelled);
	if (el.tag === "input") {
		const type = attributeOf(attrs, "type")?.toLowerCase();
		if (type === "checkbox" || type === "radio")
			return toggleElement(type, el, values, ctx, attrs);
		// A form's value, never shown: no form posts here.
		if (type === "hidden") {
			return new NativeNode("RCTView", { display: "none" }, []);
		}
		if (type === "range") return rangeElement(el, values, ctx, attrs);
	}
	if (el.tag === "select") return selectElement(el, values, ctx, attrs);
	const s = styled(el.tag, attrs, ctx, false, el.whitespace);
	return attach(s, elementNode(el, values, ctx, attrs, s));
}

function elementNode(
	el: TElement,
	values: readonly unknown[],
	ctx: Ctx,
	attrs: Attrs,
	s: Styled,
): NativeNode {
	if (el.tag === "input" || el.tag === "textarea") {
		return inputElement(el, values, ctx, attrs, s);
	}
	if (el.tag === "img") return imgElement(el, values, attrs, s, ctx);
	if (el.tag === "svg") return svgElement(el, values, ctx, attrs, s);
	const own = TAG_TEXT[el.tag] ?? NO_STYLE;
	// What the element is (a text, a scroll view, a flex container) is read once.
	const first = untrack(s.computed);
	const textBox = isTextBox(el, values);
	// `inline-flex` or `grid` lays out what the element holds, words included.
	const isText = TEXT_BLOCK.has(el.tag) || isInline(el);
	if (isText && !textBox && !isContainer(s)) {
		const node = new NativeNode(
			"RCTText",
			{},
			textChildren(el.children, values, childCtx(s, ctx, own)),
		);
		node.props = flatten(
			bindStyle(node, () => {
				const c = s.computed();
				return textProps(
					merged(merged(merged(ctx.text(), own), c.text), boxOf(c, ctx)),
				);
			}),
		);
		withEvents(withSemantics(node, el, attrs, s), attrs);
		if (el.tag === "label") labelPress(node, attrs);
		return withMotion(node, attrs, s);
	}
	if (first.scroll) return scrollElement(el, values, ctx, attrs, s);
	const inside = childCtx(s, ctx, own);
	if (el.tag === "label" && !attrs.attributes.has("for")) {
		labels += 1;
		inside.labelled = `orbit-label-${labels}`;
	}
	const node = new NativeNode(
		"RCTView",
		{},
		viewChildren(el.children, values, inside, first.flex),
	);
	// Words beside a field or a drawing: on its line, as inline content is.
	const line: Style = textBox && !first.flex ? LINE : NO_STYLE;
	const alone: Style =
		isInline(el) && !ctx.flexParent ? { alignSelf: "flex-start" } : NO_STYLE;
	const part =
		el.tag in TABLE ? () => tablePart(el.tag, attrs, s.computed()) : undefined;
	node.props = flatten(
		bindStyle(node, () =>
			isText
				? { ...line, ...alone, ...boxOf(s.computed(), ctx) }
				: {
						...part?.(),
						...onLine(s.computed(), ctx),
						...boxOf(s.computed(), ctx),
					},
		),
	);
	if (el.tag === "label") nameHeld(node, attrs);
	withSemantics(node, el, attrs, s);
	withEvents(node, attrs);
	if (el.tag === "label") labelPress(node, attrs);
	return withMotion(node, attrs, s);
}

const LINE: Style = Object.freeze({
	flexDirection: "row",
	flexWrap: "wrap",
	alignItems: "center",
});

function virtualText(
	el: TElement,
	values: readonly unknown[],
	ctx: Ctx,
): NativeNode {
	if (!isInline(el) && !TEXT_BLOCK.has(el.tag)) {
		throw new E_ORBIT_BLOCK_IN_TEXT([el.tag]);
	}
	const attrs = readAttrs(el, values);
	return textSpan(
		el,
		values,
		ctx,
		attrs,
		styled(el.tag, attrs, ctx, false, el.whitespace),
	);
}

/** An inline element, its style already read: a span of the text around it. */
function textSpan(
	el: TElement,
	values: readonly unknown[],
	ctx: Ctx,
	attrs: Attrs,
	s: Styled,
): NativeNode {
	const own = TAG_TEXT[el.tag] ?? NO_STYLE;
	const node = new NativeNode(
		"RCTVirtualText",
		{},
		textChildren(el.children, values, childCtx(s, ctx, own)),
	);
	attach(s, node);
	// Only its own style: the host cascades the rest from the text around it.
	node.props = flatten(
		bindStyle(node, () => {
			const c = s.computed();
			const mine = { ...own, ...c.text, ...c.box };
			const size = mine.fontSize ?? ctx.text().fontSize;
			const lh = textProps({
				fontSize: size ?? 16,
				lineHeight: mine.lineHeight ?? "",
			});
			return mine.lineHeight === undefined
				? mine
				: { ...mine, lineHeight: lh.lineHeight ?? "" };
		}),
	);
	withSemantics(node, el, attrs, s);
	// The host finds under the mouse only the runs it was told of.
	const { cursor } = untrack(s.computed);
	// It colours those it was told of too: a `<mark>`.
	const watched =
		attrs.states?.asked ||
		attrs.mouse ||
		cursor !== undefined ||
		untrack(s.computed).box.backgroundColor !== undefined;
	if (currentHost().semantics === true && watched) node.props.semantics ??= {};
	return withEvents(node, attrs);
}

/**
 * Static text and plain values next to each other, joined as one raw text;
 * a value a kept template may change (see `region`) is read through its cell.
 */
class PendingText {
	private text = "";
	private parts: Array<string | (() => unknown)> | null = null;

	/** Join `v` if it is text: false for anything else. */
	add(v: unknown): boolean {
		if (isPrimitive(v)) {
			this.text += str(v);
			return true;
		}
		if (!isLiveText(v)) return false;
		this.parts ??= [];
		if (this.text) this.parts.push(this.text);
		this.parts.push(v);
		this.text = "";
		return true;
	}

	/** The raw text of what was joined, or null for nothing. */
	take(): NativeNode | null {
		const parts = this.parts;
		const text = this.text;
		this.parts = null;
		this.text = "";
		if (!parts) return text ? rawText(text) : null;
		if (text) parts.push(text);
		return rawText(() => {
			let joined = "";
			for (const p of parts) joined += typeof p === "string" ? p : str(p());
			return joined;
		});
	}
}

// Children inside an RCTText: raw strings and nested virtual texts only.
// Static text next to plain values (`Ligne ${i} · série ${s}`) is one raw
// text: a node per piece cost a large list a third of its nodes.
function textChildren(
	nodes: TNode[],
	values: readonly unknown[],
	ctx: Ctx,
): Child[] {
	const out: Child[] = [];
	const pending = new PendingText();
	const flushText = () => {
		const raw = pending.take();
		if (raw) out.push(raw);
	};
	for (const n of nodes) {
		if (n.kind === "el") {
			if (n.tag === "br") {
				pending.add("\n");
				continue;
			}
			flushText();
			out.push(virtualText(n, values, ctx));
			continue;
		}
		for (const part of n.parts) {
			if (typeof part === "string") {
				pending.add(part);
				continue;
			}
			const v = values[part];
			if (pending.add(v)) continue;
			flushText();
			out.push(...textValue(v, ctx));
		}
	}
	flushText();
	return out;
}

function textValue(v: unknown, ctx: Ctx): Child[] {
	const list = readEach(v);
	const again = (value: unknown) => textValue(value, ctx);
	if (list) return [keyedRegion(list, again)];
	if (isGetter(v)) return [reactiveSlot(v, again).child];
	if (isTemplateResult(v)) {
		ownLifecycle(v);
		return textChildren(parse(v.strings), slotValues(v), ctx);
	}
	if (Array.isArray(v)) return v.flatMap(again);
	return isPrimitive(v) && str(v) ? [rawText(str(v))] : [];
}

// Children inside an RCTView: elements, plus text runs wrapped in RCTText.
// In a CSS flex container every child is its own flex item, inline or not;
// elsewhere inline content flows into a shared text run.
/** Whether a text node holds one value, with no text on either side. */
function standsAlone(nodes: TNode[], node: TNode): boolean {
	if (node.kind === "el") return false;
	const at = nodes.indexOf(node);
	const words = (n: TNode | undefined) => n?.kind === "el" && isInline(n);
	return (
		node.parts.filter((part) => typeof part !== "string" || /\S/.test(part))
			.length === 1 &&
		!words(nodes[at - 1]) &&
		!words(nodes[at + 1])
	);
}

/** `<br>`s alone between blocks: a line each, where "\n" would make one more. */
function linesOf(run: Child[]): Child[] {
	const [only] = run;
	if (run.length !== 1 || !(only instanceof NativeNode)) return run;
	const text = only.props.text;
	if (typeof text !== "string" || !/^\s*$/.test(text)) return run;
	const lines = text.split("\n").length - 1;
	return [rawText(Array(lines).fill("\u200b").join("\n"))];
}

/**
 * What a `display: contents` holds, for the box around it to lay out; null for
 * any other element. Read once, and one that listens keeps a box to be hit on.
 */
function boxless(
	el: TElement,
	values: readonly unknown[],
	ctx: Ctx,
	flexItems: boolean,
): Child[] | null {
	if (!splitClasses(classesOf(el, values)).includes("contents")) return null;
	if (el.attrs.some(({ name }) => name.startsWith("@"))) return null;
	const s = styled(el.tag, readAttrs(el, values), ctx);
	const inside = childCtx(s, ctx, TAG_TEXT[el.tag] ?? NO_STYLE);
	const { around, flexParent } = ctx;
	return viewChildren(
		el.children,
		values,
		{ ...inside, around, flexParent },
		flexItems,
	);
}

function viewChildren(
	nodes: TNode[],
	values: readonly unknown[],
	ctx: Ctx,
	flexItems = false,
): Child[] {
	const out: Child[] = [];
	let run: Child[] = [];
	// Static text and plain values next to each other: one raw text.
	const pending = new PendingText();
	const flushText = () => {
		const raw = pending.take();
		if (raw) run.push(raw);
	};
	const flushRun = () => {
		flushText();
		// A run of nothing but white space makes no box, as in CSS: the
		// spaces between `${…}` in a template are not flex items.
		const blank = run.every(
			(c) =>
				c instanceof NativeNode &&
				c.viewName === "RCTRawText" &&
				!/[\S\n]/.test(str(c.props.text)),
		);
		if (blank) trackEmptyText(ctx.parent, run);
		else if (run.length > 0) out.push(textRun(ctx, linesOf(run)));
		run = [];
	};
	/** A list or a template between words goes on with their line. */
	const add = (v: unknown): void => {
		if (pending.add(v)) return;
		if (!flexItems && Array.isArray(v) && !readEach(v)) v.forEach(add);
		else if (!flexItems && isTemplateResult(v)) {
			ownLifecycle(v);
			walk(parse(v.strings), slotValues(v));
		} else {
			flushRun();
			out.push(...viewValue(v, ctx));
		}
	};
	const place = (n: TElement, values: readonly unknown[]): void => {
		const inside = boxless(n, values, ctx, flexItems);
		if (inside) out.push(...inside);
		else out.push(element(n, values, ctx));
	};
	const walk = (among: TNode[], values: readonly unknown[]): void => {
		for (const n of among) {
			if (flexItems) flushRun();
			if (n.kind === "el") {
				if (n.tag === "br") {
					// Between flex items it is nothing, as in CSS.
					if (!flexItems) pending.add("\n");
					continue;
				}
				const classes = !flexItems && isInline(n) ? classesOf(n, values) : "";
				if (isOutOfFlow(classes)) {
					// Beside the sentence it is written in, which goes on.
					out.push(element(n, values, ctx));
					continue;
				}
				if (
					isInline(n) &&
					!flexItems &&
					!ownsLine(classes) &&
					!standsApart(n, among) &&
					!areShapes(among) &&
					!isTextBox(n, values)
				) {
					const attrs = readAttrs(n, values);
					const s = styled(n.tag, attrs, ctx, false, n.whitespace);
					if (isContainer(s)) {
						flushRun();
						out.push(attach(s, elementNode(n, values, ctx, attrs, s)));
					} else {
						flushText();
						run.push(textSpan(n, values, ctx, attrs, s));
					}
				} else {
					flushRun();
					place(n, values);
				}
				continue;
			}
			for (const part of n.parts) {
				if (typeof part === "string") {
					pending.add(part);
					continue;
				}
				const v = values[part];
				if (pending.add(v)) {
					// joined to the text around it
				} else if (isGetter(v) && !readEach(v)) {
					const slot = reactiveSlot(
						v,
						(value) => viewValue(value, ctx),
						run.length === 0 && standsAlone(among, n)
							? (raw) => textRun(ctx, [raw])
							: null,
					);
					if (slot.text) {
						flushText();
						run.push(slot.child);
					} else {
						flushRun();
						out.push(slot.child);
					}
				} else add(v);
			}
		}
	};
	walk(nodes, values);
	flushRun();
	return out;
}

function viewValue(v: unknown, ctx: Ctx): Child[] {
	if (v instanceof Stack) {
		return [
			v.attach(
				(result) => scoped(() => viewValue(result, ctx)),
				(end) => collecting?.push(end),
			),
		];
	}
	const list = readEach(v);
	const again = (value: unknown) => viewValue(value, ctx);
	if (list) return [keyedRegion(list, again)];
	if (isGetter(v)) return [region(v, again)];
	if (isTemplateResult(v)) {
		ownLifecycle(v);
		return viewChildren(parse(v.strings), slotValues(v), ctx, ctx.flexParent);
	}
	if (Array.isArray(v)) return v.flatMap(again);
	const text = str(v);
	return text ? [textRun(ctx, [rawText(text)])] : [];
}

/**
 * A template's values, each function bound to the providers the template was
 * written under: a component a slot builds later (a row, a branch, a pushed
 * screen's child) still injects what was provided around it.
 */
function slotValues(result: TemplateResult): unknown[] {
	const live = liveValues.get(result);
	if (live) return live;
	return result.values.map((value) => bindTemplateContext(result, value));
}

type ShowLayer = (
	build: (ctx: Ctx) => Child[],
	options: OverlayOptions,
) => () => void;

/** What shows nodes in a layer of each page. */
const layersOf = new WeakMap<Page, ShowLayer>();

/** Shows nodes in a layer of the window the user is in. */
function openLayer(...layer: Parameters<ShowLayer>): () => void {
	const page = currentPage();
	const show = page && layersOf.get(page);
	if (!show) throw new E_ORBIT_NOT_MOUNTED();
	return show(...layer);
}

/** A layer above the app: where `at` says, or over the whole window. */
function layerNode(
	build: (ctx: Ctx) => Child[],
	{ at }: OverlayOptions,
	ctx: Ctx,
	closed: () => boolean,
	onGone: () => void,
): NativeNode {
	const gone = signal(false);
	const place = memo(() => (gone() ? null : (at?.() ?? null)));
	// As text: a new place with the same ones restyles nothing.
	const said = memo(() => JSON.stringify(place()?.vars ?? {}));
	const vars = memo(() => {
		const given = Object.entries<string>(JSON.parse(said()));
		return given.length === 0
			? ctx.parent?.vars
			: new Map([...(ctx.parent?.vars ?? []), ...given]);
	});
	const parent: StyledElement = {
		tag: "",
		classes: () => [],
		attribute: () => null,
		parent: ctx.parent,
		previous: null,
		get vars() {
			return vars();
		},
	};
	const node = new NativeNode(
		"RCTView",
		{},
		// What it holds shrinks to its `maxHeight`.
		untrack(() => build({ ...ctx, parent, flexParent: true })),
	);
	node.props = flatten(
		bindStyle(node, () => {
			const style: Style = { position: "absolute", left: 0, top: 0 };
			if (!at) return { ...style, right: 0, bottom: 0 };
			const to = place();
			if (!to) return { ...style, opacity: 0 };
			Object.assign(style, { left: to.x, top: to.y, opacity: 1 });
			if (to.width !== undefined) style.width = to.width;
			if (to.maxHeight !== undefined) style.maxHeight = to.maxHeight;
			return style;
		}),
	);
	const leaving = memo(() => closed() || at?.()?.leaving === true);
	let exit: ReturnType<typeof setTimeout> | undefined;
	const end = () => {
		if (untrack(closed)) onGone();
		else gone(true);
	};
	effect(() => {
		node.leaving = leaving();
		clearTimeout(exit);
		if (!node.leaving) {
			gone(false);
			return;
		}
		untrack(() => {
			if (currentHost().semantics !== true || (at && place() === null)) {
				end();
				return;
			}
			beforeCommit(() => {
				if (!node.leaving) return;
				const ms = exitOf(node);
				// What the platform played holds its last frame until then.
				if (ms > 0) exit = setTimeout(end, ms + EXIT_MARGIN);
				else end();
			});
		});
	});
	collecting?.push(() => clearTimeout(exit));
	if (currentHost().semantics !== true) return node;
	// Not placed yet: nobody reads it, and no press stops at it.
	const placed = memo(() => !leaving() && (!at || place() !== null));
	effect(() => {
		const semantics: Semantics = placed()
			? { layer: true }
			: { layer: true, hidden: true, through: true };
		node.setProps({ semantics });
	});
	node.pendingProps = null;
	return node;
}

// The root text: a browser's 16px black, and Tailwind's preflight line height
// (`html { line-height: 1.5 }`), a multiple each text applies to its own size.
const ROOT_TEXT: Style = { fontSize: 16, color: "#000000", lineHeight: "1.5x" };

/**
 * A window's tree: `build` in the page's html and body, which the base layer's
 * `body { … }` (nebula's background and text colour) styles, its layers above,
 * then what `after` adds. `size`: none for the app's own window.
 */
function pageNode(
	build: (ctx: Ctx) => Child[],
	size: Signal<Size> | null,
	box: () => Style,
	after: Child[],
	made: (page: Page) => void,
): NativeNode {
	const top: Ctx = {
		text: () => ROOT_TEXT,
		parent: null,
		around: () => NO_STYLE,
		flexParent: false,
		siblings: { last: null },
		viewport: size ?? undefined,
	};
	const body = styled(
		"body",
		{
			className: "",
			gestures: new Map(),
			motion: null,
			style: null,
			scrollY: null,
			keys: null,
			focusing: null,
			mouse: null,
			inline: null,
			contextmenu: null,
			drag: null,
			wheel: null,
			states: null,
			attributes: new Map(),
		},
		top,
		true,
	);
	const inBody = childCtx(body, top);
	const layers = new Region();
	/** What cuts the exits that play, by name. */
	const leaving = new Map<string, () => void>();
	const show: ShowLayer = (build, options) => {
		const { name } = options;
		if (name !== undefined) leaving.get(name)?.();
		const closed = signal(false);
		const remove = () => {
			if (name !== undefined && leaving.get(name) === remove)
				leaving.delete(name);
			layers.set(layers.items.filter((other) => other !== layer));
			for (const end of disposers.splice(0)) end();
		};
		const [layer, disposers] = scoped(() =>
			layerNode(build, options, inBody, () => closed(), remove),
		);
		layers.set([...layers.items, layer]);
		return () => {
			if (disposers.length === 0) return;
			if (untrack(() => closed())) {
				remove();
				return;
			}
			if (name !== undefined) leaving.set(name, remove);
			closed(true);
		};
	};
	const page: Page = {
		size: size ?? viewportSize,
		open: (content, options) =>
			inPage(page, () => show((ctx) => viewValue(content(), ctx), options)),
	};
	layersOf.set(page, show);
	made(page);
	const node = new NativeNode("RCTView", {}, [
		...inPage(page, () => build(inBody)),
		layers,
		...after,
	]);
	attach(body, node);
	node.props = flatten(
		bindStyle(node, () => ({ ...box(), ...boxOf(body.computed(), top) })),
	);
	return node;
}

/**
 * Render an aurora template as native views through the Rust host. Returns
 * the root: it commits on its own after each change (batched to a microtask);
 * `flush()` commits synchronously.
 */
export function mount(result: TemplateResult, options: MountOptions): Root {
	setErrorListener(options.onError ?? null);
	viewportSize(options.viewport);
	/** Beside the app, laid out each in its own size: the other windows'. */
	const others = new Region();
	const openPage = (id: number, content: () => TemplateResult, first: Size) => {
		const size = signal(first);
		let opened: Page | null = null;
		const [node, disposers] = scoped(() =>
			pageNode(
				(ctx) => viewValue(untrack(content), ctx),
				size,
				() => ({ position: "absolute", left: 0, top: 0, ...size() }),
				[],
				(page) => {
					opened = page;
				},
			),
		);
		node.setProps({ semantics: { window: id } satisfies Semantics });
		node.pendingProps = null;
		if (opened) addPage(node, opened);
		others.set([...others.items, node]);
		return {
			tag: node.tag,
			close: () => {
				if (disposers.length === 0) return;
				removePage(node);
				others.set(others.items.filter((other) => other !== node));
				for (const end of disposers.splice(0)) end();
			},
		};
	};
	const tree = pageNode(
		(ctx) => viewValue(result, ctx),
		null,
		() => ({ flex: 1 }),
		[others],
		(page) => setMainPage(page, openPage),
	);
	return mountTree(tree, options);
}
