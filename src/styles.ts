import { type Signal, signal } from "@c9up/aurora/core";
import { colorToArgb } from "./color.js";
import { E_ORBIT_STYLE_TABLE } from "./errors.js";
import { type Finish, finishes, finishOf } from "./finish.js";
import { linearGradient } from "./gradient.js";
import { inlineDeclarations } from "./inlineStyle.js";
import { STATES, type State, type Style } from "./node.js";

/**
 * Styles from the app's own Tailwind build.
 *
 * `ream android:build` runs Tailwind over the app as its web build does, and
 * compiles the stylesheet into a table (`ream css:compile`): every utility
 * rule with its declarations already resolved against the theme (lengths in
 * px, colours as `#rrggbbaa`, light and dark), its variant as conditions, and
 * the custom properties classes compose at run time (`--tw-shadow`,
 * `--tw-leading`…) left as `var()`. This applies the table to orbit's tree
 * the way a browser applies the stylesheet: rules matched by class and
 * condition, cascaded by specificity then order, custom properties resolved,
 * and the result read into the host's style keys.
 */

type SchemeValue = string | { light: string; dark: string };

export type StyleCondition =
	| { attribute: string; equals: string | null }
	| { attribute: string; operator: "*" | "^" | "$" | "~" | "|"; value: string }
	| { state: string }
	| { scheme: "dark" }
	| { class: string }
	| { not: StyleCondition[] }
	| { any: StyleCondition[] }
	| { all: StyleCondition[] }
	| { ancestor: Relative }
	| { parent: Relative }
	| { previous: Relative }
	| { previousAdjacent: Relative }
	| { has: string }
	| { position: string; of?: string }
	| { dir: string };

interface Relative {
	classes: string[];
	when: StyleCondition[];
}

type Target =
	| "self"
	| { pseudo: string }
	| {
			relation: "child" | "descendant";
			tag: string | null;
			when: StyleCondition[];
			pseudo: string | null;
	  };

export interface StyleRule {
	/** The utility class it belongs to; absent for an element rule. */
	class?: string;
	/** A rule of the base layer: a tag, or `*` for every element. */
	element?: string;
	when?: StyleCondition[];
	target?: Target;
	media?: { minWidth?: number; maxWidth?: number };
	specificity: number;
	declarations: Array<[string, SchemeValue]>;
}

export interface StyleTable {
	version: 1;
	properties: { [name: string]: { initial: string | null; inherits: boolean } };
	rules: StyleRule[];
	inert: string[];
	/**
	 * The app's `@font-face`s whose file `ream android:*` found in
	 * `mobile.assets`: a `font-family` picks the first of its list declared here.
	 */
	fonts?: FontFace[];
}

/** An `@font-face` of the app's stylesheet. */
export interface FontFace {
	family: string;
	/** Its weight range: `[400, 400]` for one weight. */
	weight?: [number, number];
	italic?: boolean;
	/** Its file in the APK's assets. */
	src?: string;
}

/** What the resolver reads of an element: all reactive reads. */
export interface StyledElement {
	/** The tag; the root answers to `html` and `body` as well (`root`). */
	readonly tag: string;
	readonly root?: boolean;
	classes(): readonly string[];
	/** The attribute's value, `""` when present without one, null when absent. */
	attribute(name: string): string | null;
	/** What its own `style` says; the last word, after every class. */
	inline?(): string;
	/** Whether it is hovered, focused…; never, without the method. */
	state?(name: State): boolean;
	readonly parent: StyledElement | null;
	/** The element sibling just before this one, if any. */
	readonly previous: StyledElement | null;
	/**
	 * Its element children (reactive), kept when the table has `has-*` rules
	 * (`followsChildren`); absent, `has-*` never holds.
	 */
	children?(): readonly StyledElement[];
	/** Whether it has no child elements and no non-empty text (`:empty`). */
	empty?(): boolean;
	/** Literal white space trimmed at a block boundary still counts as text. */
	whitespace?: boolean;
	/**
	 * Its parent's element children in document order, itself included
	 * (reactive), kept when the table has position rules (`first:`, `odd:`,
	 * `nth-last-2:`); absent, those never hold, except on the root. `fromEnd`:
	 * the rule counts from the last child, so it needs the whole list.
	 */
	siblings?(fromEnd: boolean): readonly StyledElement[];
	/** Custom properties this element passes down (resolved), set once computed. */
	vars?: ReadonlyMap<string, string>;
}

export interface Paint {
	fill?: string;
	stroke?: string;
	"stroke-width"?: string;
}

/** An element's computed style, read into the host's keys. */
export interface Computed {
	box: Style;
	text: Style;
	/** `display: flex` or `grid`: each child is its own item. */
	flex: boolean;
	/** `overflow(-y): auto | scroll`. */
	scroll: boolean;
	/** The mouse's shape over it. */
	cursor?: string;
	/** `pointer-events: none`. */
	through?: boolean;
	/** `appearance: none`. */
	bare?: boolean;
	/** `inline-flex`, `inline-block`: on a line, as wide as what it holds. */
	inline?: boolean;
	/** `vertical-align`, which places what a table's cell holds. */
	valign?: string;
	/** `white-space: nowrap`: a table's cell does not go under its text. */
	nowrap?: boolean;
	/** What an `<svg>` paints with, over its attributes. */
	paint?: Paint;
	/** Its own corners, turn and scale, and how it moves. */
	finish?: Finish;
	/** `::placeholder`'s colour, for a text field. */
	placeholder?: string;
	vars: ReadonlyMap<string, string>;
}

interface Indexed {
	rule: StyleRule;
	order: number;
}

let selfRules = new Map<string, Indexed[]>();
let elementRules = new Map<string, Indexed[]>();
/** The app's font families, by their name in lower case. */
let families = new Map<string, string>();
let relatedRules = new Map<string, Indexed[]>();
let known = new Set<string>();
let properties: StyleTable["properties"] = {};
/** The table has `has-*` rules: elements keep their children for them. */
let hasRules = false;
/** The table has `empty:` rules: elements keep text runs for them. */
let emptyRules = false;
/** The table has position rules (`first:`, `odd:`, `nth-*`): elements keep their order. */
let positionRules = false;

/** Whether elements must keep their children, for `has-*` and position rules. */
export function followsChildren(): boolean {
	return hasRules || emptyRules || positionRules;
}

/** Whether blank text runs need to be kept for `empty:` rules. */
export function followsEmpty(): boolean {
	return emptyRules;
}

/**
 * Classes an element asked for that the app's stylesheet does not have: the
 * first ones met, up to `UNKNOWN_LIMIT` (class names can come from data).
 */
export const unknownClasses = new Set<string>();
const UNKNOWN_LIMIT = 1024;

/** The scheme `dark:` and the theme's dark values follow. */
export const colorScheme: Signal<"light" | "dark"> = signal<"light" | "dark">(
	"light",
);

/** The viewport, for `sm:` / `md:` and `vw` / `vh` (set by `mount`). */
export const viewportSize: Signal<{ width: number; height: number }> = signal({
	width: 0,
	height: 0,
});

const isObject = (v: unknown): v is { [key: string]: unknown } =>
	typeof v === "object" && v !== null && !Array.isArray(v);

function isRule(v: unknown): v is StyleRule {
	return (
		isObject(v) &&
		(typeof v.class === "string" || typeof v.element === "string") &&
		typeof v.specificity === "number" &&
		Array.isArray(v.declarations)
	);
}

/** A table `ream css:compile` wrote, checked rather than trusted (it is a file read at run time). */
export function isStyleTable(v: unknown): v is StyleTable {
	return (
		isObject(v) &&
		v.version === 1 &&
		isObject(v.properties) &&
		Array.isArray(v.rules) &&
		v.rules.every(isRule) &&
		Array.isArray(v.inert) &&
		(v.fonts === undefined ||
			(Array.isArray(v.fonts) &&
				v.fonts.every((f) => isObject(f) && typeof f.family === "string")))
	);
}

const isState = (name: string): name is State =>
	STATES.some((state) => state === name);

/** Whether `cond`, or a condition in it, is `:hover`. */
function onHover(cond: StyleCondition): boolean {
	if ("state" in cond) return cond.state === "hover";
	if ("not" in cond) return cond.not.some(onHover);
	if ("any" in cond) return cond.any.some(onHover);
	if ("all" in cond) return cond.all.some(onHover);
	if ("ancestor" in cond) return cond.ancestor.when.some(onHover);
	if ("parent" in cond) return cond.parent.when.some(onHover);
	if ("previous" in cond) return cond.previous.when.some(onHover);
	if ("previousAdjacent" in cond)
		return cond.previousAdjacent.when.some(onHover);
	return false;
}

/**
 * Tailwind's `hover:` asks for a device that hovers too, `@media (hover:
 * hover)`, which the table writes as any media query orbit does not know. One
 * beside a `:hover` is that one, and says no more than `:hover` does here; a
 * second one (`motion-reduce:hover:`) still never holds.
 */
function withoutHoverMedia(rule: StyleRule): StyleRule {
	const when = rule.when ?? [];
	const media = when.findIndex((c) => "state" in c && c.state === "media");
	if (media < 0) return rule;
	const target =
		typeof rule.target === "object" && "when" in rule.target
			? rule.target.when
			: [];
	if (![...when, ...target].some(onHover)) return rule;
	return { ...rule, when: when.filter((_, at) => at !== media) };
}

/** Give orbit the app's style table (`ream android:*` does it before the app runs). */
export function useStyles(table: unknown): void {
	if (!isStyleTable(table)) {
		throw new E_ORBIT_STYLE_TABLE();
	}
	selfRules = new Map();
	relatedRules = new Map();
	elementRules = new Map();
	shapes.clear();
	computedCache.clear();
	known = new Set(table.inert);
	properties = table.properties;
	families = new Map(
		(table.fonts ?? []).map((f) => [f.family.toLowerCase(), f.family]),
	);
	hasRules = table.rules.some((rule) => (rule.when ?? []).some(usesHas));
	emptyRules = table.rules.some((rule) =>
		[...(rule.when ?? []), ...targetWhen(rule)].some(usesEmpty),
	);
	positionRules = table.rules.some((rule) =>
		[...(rule.when ?? []), ...targetWhen(rule)].some(usesPosition),
	);
	hasSelectors.clear();
	table.rules.forEach((written, order) => {
		const rule = withoutHoverMedia(written);
		if (rule.class === undefined) {
			const tag = rule.element ?? "*";
			const list = elementRules.get(tag) ?? [];
			list.push({ rule, order });
			elementRules.set(tag, list);
			return;
		}
		known.add(rule.class);
		const into =
			rule.target === undefined ||
			rule.target === "self" ||
			!("relation" in rule.target)
				? selfRules
				: relatedRules;
		const list = into.get(rule.class) ?? [];
		list.push({ rule, order });
		into.set(rule.class, list);
	});
	unknownClasses.clear();
}

// ─── Matching ────────────────────────────────────────────────────────

function matches(el: StyledElement, rel: Relative): boolean {
	const classes = el.classes();
	return (
		rel.classes.every((c) => classes.includes(c)) &&
		rel.when.every((cond) => holds(cond, el))
	);
}

function holds(cond: StyleCondition, el: StyledElement): boolean {
	if ("attribute" in cond) {
		const value =
			cond.attribute === "class"
				? el.classes().join(" ")
				: el.attribute(cond.attribute);
		if ("operator" in cond) {
			if (value === null) return false;
			switch (cond.operator) {
				case "*":
					return value.includes(cond.value);
				case "^":
					return value.startsWith(cond.value);
				case "$":
					return value.endsWith(cond.value);
				case "~":
					return value.split(/\s+/).includes(cond.value);
				default:
					return value === cond.value || value.startsWith(`${cond.value}-`);
			}
		}
		return cond.equals === null ? value !== null : value === cond.equals;
	}
	if ("scheme" in cond) {
		reads.scheme = true;
		return colorScheme() === cond.scheme;
	}
	if ("class" in cond) return el.classes().includes(cond.class);
	if ("not" in cond) return !cond.not.every((c) => holds(c, el));
	if ("any" in cond) return cond.any.some((c) => holds(c, el));
	if ("all" in cond) return cond.all.every((c) => holds(c, el));
	if ("ancestor" in cond) {
		for (let a = el.parent; a; a = a.parent)
			if (matches(a, cond.ancestor)) return true;
		return false;
	}
	if ("parent" in cond)
		return el.parent !== null && matches(el.parent, cond.parent);
	if ("previous" in cond) {
		for (let p = el.previous; p; p = p.previous)
			if (matches(p, cond.previous)) return true;
		return false;
	}
	if ("previousAdjacent" in cond)
		return el.previous !== null && matches(el.previous, cond.previousAdjacent);
	if ("dir" in cond) return cond.dir === "ltr";
	if ("has" in cond) return contains(el, cond.has);
	if ("position" in cond) return atPosition(el, cond.position, cond.of);
	// hover, focus, active: only where a pointer and a keyboard are (a
	// desktop); a touch screen never is.
	if ("state" in cond && isState(cond.state))
		return el.state?.(cond.state) ?? false;
	return false;
}

/** `:first-child`, `:last-of-type`, `:nth-last-child(2)`… on `el`, among its siblings. */
function atPosition(el: StyledElement, name: string, of?: string): boolean {
	if (name === "empty") return el.empty?.() ?? false;
	const fromEnd =
		name.startsWith("last-") ||
		name.startsWith("only-") ||
		name.startsWith("nth-last-");
	const all = el.siblings
		? el.siblings(fromEnd)
		: el.parent === null
			? [el]
			: null;
	if (!all) return false;
	const among = name.endsWith("-of-type")
		? all.filter((s) => s.tag === el.tag)
		: all;
	const i = among.indexOf(el);
	if (i < 0) return false;
	const n = among.length;
	switch (name) {
		case "first-child":
		case "first-of-type":
			return i === 0;
		case "last-child":
		case "last-of-type":
			return i === n - 1;
		case "only-child":
		case "only-of-type":
			return n === 1;
	}
	const nth = of === undefined ? null : anb(of);
	if (!nth) return false;
	const [a, b] = nth;
	const at = name.startsWith("nth-last-") ? n - i : i + 1;
	if (a === 0) return at === b;
	const steps = (at - b) / a;
	return Number.isInteger(steps) && steps >= 0;
}

const anbs = new Map<string, [number, number] | null>();

/** `An+B` (`odd`, `even`, `3`, `2n+1`, `-n+3`) as [A, B]; null past it (`2 of .x`). */
function anb(text: string): [number, number] | null {
	const known = anbs.get(text);
	if (known !== undefined) return known;
	const t = text.replace(/\s+/g, "").toLowerCase();
	let out: [number, number] | null = null;
	if (t === "odd") out = [2, 1];
	else if (t === "even") out = [2, 0];
	else if (/^[+-]?\d+$/.test(t)) out = [0, Number(t)];
	else {
		const m = /^([+-]?\d*)n([+-]\d+)?$/.exec(t);
		if (m) {
			const a =
				m[1] === "" || m[1] === "+" ? 1 : m[1] === "-" ? -1 : Number(m[1]);
			out = [a, m[2] ? Number(m[2]) : 0];
		}
	}
	if (anbs.size >= CACHE_LIMIT) anbs.clear();
	anbs.set(text, out);
	return out;
}

function usesPosition(cond: StyleCondition): boolean {
	if ("position" in cond) return true;
	if ("not" in cond) return cond.not.some(usesPosition);
	if ("any" in cond) return cond.any.some(usesPosition);
	if ("all" in cond) return cond.all.some(usesPosition);
	if ("ancestor" in cond) return cond.ancestor.when.some(usesPosition);
	if ("parent" in cond) return cond.parent.when.some(usesPosition);
	if ("previous" in cond) return cond.previous.when.some(usesPosition);
	if ("previousAdjacent" in cond)
		return cond.previousAdjacent.when.some(usesPosition);
	return false;
}

/** The conditions a rule puts on the child or descendant it aims at. */
function targetWhen(rule: StyleRule): StyleCondition[] {
	const target = rule.target;
	return target && typeof target === "object" && "relation" in target
		? target.when
		: [];
}

function usesHas(cond: StyleCondition): boolean {
	if ("has" in cond) return true;
	if ("not" in cond) return cond.not.some(usesHas);
	if ("any" in cond) return cond.any.some(usesHas);
	if ("all" in cond) return cond.all.some(usesHas);
	if ("ancestor" in cond) return cond.ancestor.when.some(usesHas);
	if ("parent" in cond) return cond.parent.when.some(usesHas);
	if ("previous" in cond) return cond.previous.when.some(usesHas);
	if ("previousAdjacent" in cond)
		return cond.previousAdjacent.when.some(usesHas);
	return false;
}

function usesEmpty(cond: StyleCondition): boolean {
	if ("position" in cond) return cond.position === "empty";
	if ("not" in cond) return cond.not.some(usesEmpty);
	if ("any" in cond) return cond.any.some(usesEmpty);
	if ("all" in cond) return cond.all.some(usesEmpty);
	if ("ancestor" in cond) return cond.ancestor.when.some(usesEmpty);
	if ("parent" in cond) return cond.parent.when.some(usesEmpty);
	if ("previous" in cond) return cond.previous.when.some(usesEmpty);
	if ("previousAdjacent" in cond)
		return cond.previousAdjacent.when.some(usesEmpty);
	return false;
}

// ─── :has() ──────────────────────────────────────────────────────────

/** One compound selector of a `:has()`: a tag (or any) and its conditions. */
interface Compound {
	tag: string | null;
	when: StyleCondition[];
}

/** A `:has()` argument: its children only (`>`) or all descendants; any of `of`. */
interface HasSelector {
	child: boolean;
	of: Compound[];
}

/** Parsed `:has()` arguments, null when orbit cannot read one (it then never holds). */
const hasSelectors = new Map<string, HasSelector | null>();

/** Pseudo-classes as the stylesheet's own variants read them (`disabled:` is the attribute). */
const PSEUDO: { [name: string]: StyleCondition } = {
	checked: { attribute: "checked", equals: null },
	disabled: { attribute: "disabled", equals: null },
	enabled: { not: [{ attribute: "disabled", equals: null }] },
};

const ATTRIBUTE =
	/^\[\s*([\w-]+)\s*(?:([*^$~|]?)=\s*(?:"([^"]*)"|'([^']*)'|([^\]\s"']+))\s*)?\]/;

const isOperator = (op: string): op is "*" | "^" | "$" | "~" | "|" =>
	op.length === 1 && "*^$~|".includes(op);

/** `svg`, `[data-slot="x"]`, `.a:checked`: one compound, or null past what orbit reads. */
function compound(text: string): Compound | null {
	let rest = text;
	let tag: string | null = null;
	const head = /^(\*|[a-zA-Z][\w-]*)/.exec(rest);
	if (head) {
		tag = head[0] === "*" ? null : head[0].toLowerCase();
		rest = rest.slice(head[0].length);
	}
	const when: StyleCondition[] = [];
	while (rest !== "") {
		const attr = ATTRIBUTE.exec(rest);
		if (attr) {
			const [all, name, op, dq, sq, bare] = attr;
			if (name === undefined) return null;
			const value = dq ?? sq ?? bare;
			if (value === undefined) when.push({ attribute: name, equals: null });
			else if (op === "" || op === undefined)
				when.push({ attribute: name, equals: value });
			else if (isOperator(op))
				when.push({ attribute: name, operator: op, value });
			else return null;
			rest = rest.slice(all.length);
			continue;
		}
		const other = /^([.:])([\w-]+)/.exec(rest);
		if (!other) return null;
		const [all, kind, name] = other;
		if (name === undefined) return null;
		if (kind === ".") when.push({ class: name });
		// A state orbit does not follow (`:focus-visible`) never holds, as in `hits`.
		else when.push(PSEUDO[name] ?? { state: name });
		rest = rest.slice(all.length);
	}
	return tag === null && when.length === 0 && !head ? null : { tag, when };
}

/** `> svg`, `:is([data-slot=x], img)`: what `has-*` compiles to. */
function parseHas(selector: string): HasSelector | null {
	let text = selector.trim();
	const child = text.startsWith(">");
	if (child) text = text.slice(1).trim();
	const list =
		text.startsWith(":is(") && text.endsWith(")")
			? splitTop(text.slice(4, -1))
			: [text];
	const of: Compound[] = [];
	for (const item of list) {
		const c = compound(item.trim());
		// A descendant chain or a combinator inside is past what orbit reads.
		if (!c) return null;
		of.push(c);
	}
	return of.length > 0 ? { child, of } : null;
}

/** `a, b` split at its top-level commas. */
function splitTop(text: string): string[] {
	const out: string[] = [];
	let depth = 0;
	let start = 0;
	for (let i = 0; i < text.length; i++) {
		const ch = text[i];
		if (ch === "(" || ch === "[") depth++;
		else if (ch === ")" || ch === "]") depth--;
		else if (ch === "," && depth === 0) {
			out.push(text.slice(start, i));
			start = i + 1;
		}
	}
	out.push(text.slice(start));
	return out;
}

function selectorOf(text: string): HasSelector | null {
	if (hasSelectors.has(text)) return hasSelectors.get(text) ?? null;
	const parsed = parseHas(text);
	if (hasSelectors.size >= CACHE_LIMIT) hasSelectors.clear();
	hasSelectors.set(text, parsed);
	return parsed;
}

/** `:has(<selector>)` on `el`: a child (`>`) or a descendant matches. */
function contains(el: StyledElement, selector: string): boolean {
	const sel = selectorOf(selector);
	if (!sel) return false;
	const visit = (parent: StyledElement): boolean => {
		for (const kid of parent.children?.() ?? []) {
			if (sel.of.some((c) => matchesCompound(kid, c))) return true;
			if (!sel.child && visit(kid)) return true;
		}
		return false;
	};
	return visit(el);
}

function matchesCompound(el: StyledElement, c: Compound): boolean {
	return (
		(c.tag === null || el.tag === c.tag) &&
		c.when.every((cond) => holds(cond, el))
	);
}

function mediaHolds(media: StyleRule["media"]): boolean {
	if (!media) return true;
	reads.viewport = true;
	const { width } = viewportSize();
	if (media.minWidth !== undefined && width < media.minWidth) return false;
	if (media.maxWidth !== undefined && width > media.maxWidth) return false;
	return true;
}

interface Hit {
	specificity: number;
	order: number;
	declarations: StyleRule["declarations"];
	pseudo: string | null;
}

/** The rules that apply to `el`, in cascade order. */
/**
 * Tailwind's preflight on `[hidden]`: `!important`, which the table does not
 * keep, and the reason a `flex` element hides all the same.
 */
const hides = (rule: StyleRule): boolean =>
	(rule.when ?? []).some((c) => "attribute" in c && c.attribute === "hidden") &&
	rule.declarations.some(
		([prop, value]) => prop === "display" && value === "none",
	);

function hits(el: StyledElement): Hit[] {
	const out: Hit[] = [];
	// The base layer's element rules: `*`, the tag, and html / body at the root.
	const tags = el.root ? ["*", el.tag, "html", "body"] : ["*", el.tag];
	for (const tag of tags) {
		for (const { rule, order } of elementRules.get(tag) ?? []) {
			if (!(rule.when ?? []).every((c) => holds(c, el))) continue;
			const pseudo =
				typeof rule.target === "object" &&
				"pseudo" in rule.target &&
				!("relation" in rule.target)
					? rule.target.pseudo
					: null;
			out.push({
				specificity: hides(rule) ? Infinity : rule.specificity,
				order,
				declarations: rule.declarations,
				pseudo,
			});
		}
	}
	for (const cls of el.classes()) {
		const list = selfRules.get(cls);
		if (!list) {
			if (!known.has(cls) && unknownClasses.size < UNKNOWN_LIMIT)
				unknownClasses.add(cls);
			continue;
		}
		for (const { rule, order } of list) {
			if (!mediaHolds(rule.media)) continue;
			if (!(rule.when ?? []).every((c) => holds(c, el))) continue;
			const pseudo =
				typeof rule.target === "object" &&
				"pseudo" in rule.target &&
				!("relation" in rule.target)
					? rule.target.pseudo
					: null;
			out.push({
				specificity: rule.specificity,
				order,
				declarations: rule.declarations,
				pseudo,
			});
		}
	}
	// Rules an ancestor's class aims at its children or descendants (`[&_svg]:`, `*:`).
	aimedAt(el, ({ rule, order }, pseudo) => {
		out.push({
			specificity: rule.specificity,
			order,
			declarations: rule.declarations,
			pseudo,
		});
	});
	out.sort((x, y) => x.specificity - y.specificity || x.order - y.order);
	return out;
}

/** The rules an ancestor's class aims at this element, and that hold now. */
function aimedAt(
	el: StyledElement,
	tell: (rule: Indexed, pseudo: string | null) => void,
): void {
	if (relatedRules.size === 0) return;
	for (let a = el.parent, depth = 0; a; a = a.parent, depth++) {
		for (const cls of a.classes()) {
			for (const indexed of relatedRules.get(cls) ?? []) {
				const { rule } = indexed;
				const target = rule.target;
				if (typeof target !== "object" || !("relation" in target)) continue;
				if (target.relation === "child" && depth > 0) continue;
				if (target.tag !== null && target.tag !== el.tag) continue;
				if (!mediaHolds(rule.media)) continue;
				if (!target.when.every((c) => holds(c, el))) continue;
				if (!(rule.when ?? []).every((c) => holds(c, a))) continue;
				tell(indexed, target.pseudo);
			}
		}
	}
}

// ─── Values ──────────────────────────────────────────────────────────

function pick(value: SchemeValue): string {
	if (typeof value === "string") return value;
	reads.scheme = true;
	return value[colorScheme()];
}

/** `)` matching the `(` before `from`. */
function closing(s: string, from: number): number {
	let depth = 1;
	for (let i = from; i < s.length; i++) {
		if (s[i] === "(") depth++;
		else if (s[i] === ")" && --depth === 0) return i;
	}
	return -1;
}

/** Substitute `var()`; null when one resolves to nothing (invalid at computed time). */
function substitute(
	value: string,
	lookup: (name: string) => string | null,
	depth = 0,
): string | null {
	if (depth > 16) return null;
	let out = "";
	let rest = value;
	for (;;) {
		const at = rest.indexOf("var(");
		if (at < 0) return out + rest;
		const end = closing(rest, at + 4);
		if (end < 0) return null;
		out += rest.slice(0, at);
		const inner = rest.slice(at + 4, end);
		const comma = inner.indexOf(",");
		const name = (comma < 0 ? inner : inner.slice(0, comma)).trim();
		const own = lookup(name);
		const raw = own ?? (comma < 0 ? null : inner.slice(comma + 1));
		if (raw === null) return null;
		const resolved = substitute(raw, lookup, depth + 1);
		if (resolved === null) return null;
		out += resolved;
		rest = rest.slice(end + 1);
		// `var(--a)var(--b)`: two words, once their values stand there.
		if (/^[\w#-]/.test(rest)) out += " ";
	}
}

/** `calc()` over px, % and numbers, once `var()`s are gone. */
function evaluateCalc(value: string): string {
	let rest = value;
	let at = rest.indexOf("calc(");
	while (at >= 0) {
		const end = closing(rest, at + 5);
		if (end < 0) return rest;
		const result = arithmetic(rest.slice(at + 5, end));
		const text = result === null ? `calc(${rest.slice(at + 5, end)})` : result;
		rest = rest.slice(0, at) + text + rest.slice(end + 1);
		at = rest.indexOf("calc(", at + (result === null ? 5 : text.length));
	}
	return rest;
}

function arithmetic(expr: string): string | null {
	const tokens = expr.match(
		/-?\d*\.?\d+(?:e-?\d+)?(?:px|%|deg|grad|rad|turn)?|[-+*/()]/g,
	);
	if (!tokens) return null;
	let pos = 0;
	type Q = { n: number; unit: string };
	const atom = (): Q | null => {
		const t = tokens[pos++];
		if (t === undefined) return null;
		if (t === "(") {
			const q = sum();
			pos++;
			return q;
		}
		const m = /^(-?\d*\.?\d+(?:e-?\d+)?)(px|%|deg|grad|rad|turn)?$/.exec(t);
		return m ? { n: Number(m[1]), unit: m[2] ?? "" } : null;
	};
	const product = (): Q | null => {
		let q = atom();
		while (q && (tokens[pos] === "*" || tokens[pos] === "/")) {
			const op = tokens[pos++];
			const r = atom();
			if (!r) return null;
			if (op === "*") q = { n: q.n * r.n, unit: q.unit || r.unit };
			else if (r.unit === "" && r.n !== 0) q = { n: q.n / r.n, unit: q.unit };
			else return null;
		}
		return q;
	};
	const sum = (): Q | null => {
		let q = product();
		while (q && (tokens[pos] === "+" || tokens[pos] === "-")) {
			const op = tokens[pos++];
			const r = product();
			if (!r) return null;
			const unit =
				q.unit === r.unit || r.n === 0 ? q.unit : q.n === 0 ? r.unit : null;
			if (unit === null) return null;
			q = { n: op === "+" ? q.n + r.n : q.n - r.n, unit };
		}
		return q;
	};
	const q = sum();
	if (!q || pos !== tokens.length) return null;
	return `${Math.round(q.n * 10000) / 10000}${q.unit}`;
}

/** The CSS keywords a font-family list ends with, as the phone names them. */
const GENERIC_FAMILIES: { [name: string]: string } = {
	"sans-serif": "sans-serif",
	"ui-sans-serif": "sans-serif",
	"system-ui": "sans-serif",
	serif: "serif",
	"ui-serif": "serif",
	monospace: "monospace",
	"ui-monospace": "monospace",
};

/**
 * What a `font-family` list draws with, as a browser picks it: the first
 * family the app declares (`@font-face`) or the first generic one; a list
 * of fonts the phone does not have falls back to its default. Null for
 * `inherit` and the like: the parent's family stays.
 */
function fontFamily(list: string): string | null {
	const names = split(list, ",").map((n) =>
		n.replace(/^(["'])(.*)\1$/, "$2").trim(),
	);
	if (
		names.length === 1 &&
		/^(inherit|unset|revert(-layer)?)$/.test(names[0] ?? "")
	)
		return null;
	for (const name of names) {
		const lower = name.toLowerCase();
		const own = families.get(lower);
		if (own !== undefined) return own;
		const generic = GENERIC_FAMILIES[lower];
		if (generic !== undefined) return generic;
	}
	return "sans-serif";
}

/** Split at top-level commas or spaces. */
function split(value: string, by: "," | " "): string[] {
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

const isColor = (v: string) =>
	/^#[0-9a-f]{8}$/i.test(v) || v === "currentcolor";

/** `#rrggbbaa` to the `#rrggbb` / `rgba()` orbit's colour reader takes. */
function cssColor(v: string, current: string | undefined): string | undefined {
	if (v === "currentcolor") return current;
	// What the build could not mix: the text colour faded over transparent
	// (`color-mix(in oklab, currentcolor 50%, transparent)`).
	const mix =
		/^color-mix\(in [a-z]+,\s*(currentcolor|#[0-9a-f]{8})\s+([\d.]+)%,\s*#00000000\)$/i.exec(
			v,
		);
	if (mix) {
		const base =
			mix[1] === "currentcolor" ? current : cssColor(mix[1] ?? "", current);
		if (base === undefined) return undefined;
		return withAlpha(base, Number(mix[2]) / 100);
	}
	const m = /^#([0-9a-f]{6})([0-9a-f]{2})$/i.exec(v);
	if (!m) return undefined;
	const alpha = Number.parseInt(m[2] ?? "ff", 16) / 255;
	if (alpha >= 1) return `#${m[1]}`;
	const n = Number.parseInt(m[1] ?? "0", 16);
	return `rgba(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255}, ${Math.round(alpha * 1000) / 1000})`;
}

/** A colour orbit writes (`#rrggbb` or `rgba()`) with its alpha scaled. */
function withAlpha(css: string, factor: number): string {
	let r = 0;
	let g = 0;
	let b = 0;
	let a = 1;
	const hex = /^#([0-9a-f]{6})$/i.exec(css);
	const rgba =
		/^rgba?\(([\d.]+),\s*([\d.]+),\s*([\d.]+)(?:,\s*([\d.]+))?\)$/.exec(css);
	if (hex) {
		const n = Number.parseInt(hex[1] ?? "0", 16);
		[r, g, b] = [(n >> 16) & 255, (n >> 8) & 255, n & 255];
	} else if (rgba) {
		[r, g, b] = [Number(rgba[1]), Number(rgba[2]), Number(rgba[3])];
		a = rgba[4] === undefined ? 1 : Number(rgba[4]);
	}
	return `rgba(${r}, ${g}, ${b}, ${Math.round(a * factor * 1000) / 1000})`;
}

/**
 * `object-view-box`, normalized for the host: `xywh x y w h` or `inset t r b
 * l`, in the image's px. `xywh()` and `inset()` with px (or unitless 0)
 * lengths; `none` or anything else gives no view box.
 */
function viewBox(v: string): string | undefined {
	const m = /^(xywh|inset)\(([^)]*)\)$/.exec(v.trim());
	if (!m) return undefined;
	const parts = split(m[2] ?? "", " ").map((x) =>
		/^-?\d*\.?\d+(px)?$/.test(x) ? Number.parseFloat(x) : Number.NaN,
	);
	if (parts.some(Number.isNaN)) return undefined;
	if (m[1] === "xywh") {
		const [x, y, w, h] = parts;
		if (parts.length !== 4 || !(Number(w) > 0 && Number(h) > 0))
			return undefined;
		return `xywh ${x} ${y} ${w} ${h}`;
	}
	const four = fourSides(parts.map(String));
	return four ? `inset ${four.join(" ")}` : undefined;
}

function length(v: string, fontSize: number): number | string | undefined {
	if (v === "auto") return "auto";
	if (v.endsWith("%")) return v;
	const least = /^min\(([^,()]+),([^,()]+)\)$/.exec(v);
	if (least) {
		const [a, b] = [least[1], least[2]].map((x = "") =>
			length(x.trim(), fontSize),
		);
		return typeof a === "number" && typeof b === "number"
			? Math.min(a, b)
			: undefined;
	}
	const m = /^(-?\d*\.?\d+(?:e-?\d+)?)(px|em|vw|vh|dvh|svh|lvh)?$/.exec(v);
	if (!m) return undefined;
	const n = Number(m[1]);
	switch (m[2]) {
		case undefined:
		case "px":
			return n;
		case "em":
			return n * fontSize;
		case "vw":
			reads.viewport = true;
			return (n / 100) * viewportSize().width;
		default:
			reads.viewport = true;
			return (n / 100) * viewportSize().height;
	}
}

/**
 * A grid track as the host reads it: a length (px), a percentage (`"12%"`),
 * `"auto"`, `"min-content"`, `"max-content"`, a flexible length (`"1fr"`),
 * `{ min, max }` for `minmax()` and `{ fit }` for `fit-content()`.
 */
export type Track =
	number | string | { min: Track; max: Track } | { fit: number | string };

/** A template's entry: a track, or `repeat()` of tracks. */
export type TemplateTrack =
	Track | { repeat: number | "auto-fill" | "auto-fit"; tracks: Track[] };

/** One track (`1fr`, `minmax(0, 1fr)`, `12rem` once resolved), or undefined. */
function track(v: string, fontSize: number): Track | undefined {
	if (v === "auto" || v === "min-content" || v === "max-content") return v;
	if (/^\d*\.?\d+fr$/.test(v)) return v;
	const fn = /^(minmax|fit-content)\((.*)\)$/.exec(v);
	if (fn) {
		const args = split(fn[2] ?? "", ",");
		if (fn[1] === "fit-content") {
			const fit =
				args.length === 1 ? length(args[0] ?? "", fontSize) : undefined;
			return fit === undefined || fit === "auto" ? undefined : { fit };
		}
		const [lo, hi] = args.map((a) => track(a, fontSize));
		// A flexible minimum is invalid in CSS (`minmax(1fr, 2fr)`).
		if (args.length !== 2 || lo === undefined || hi === undefined)
			return undefined;
		if (typeof lo === "string" && lo.endsWith("fr")) return undefined;
		return { min: lo, max: hi };
	}
	const n = length(v, fontSize);
	return n === "auto" ? "auto" : n;
}

/**
 * `grid-template-*` / `grid-auto-*`: the tracks, or undefined for `none`
 * and what the host does not read (named lines, `subgrid`, `masonry`).
 */
function trackList(
	v: string,
	fontSize: number,
	template: boolean,
): TemplateTrack[] | undefined {
	if (v === "none" || v.includes("[")) return undefined;
	const out: TemplateTrack[] = [];
	for (const part of split(v, " ")) {
		const rep = /^repeat\((.*)\)$/.exec(part);
		if (rep && template) {
			const [count = "", ...rest] = split(rep[1] ?? "", ",");
			const tracks: Track[] = [];
			for (const text of split(rest.join(","), " ")) {
				const t = track(text, fontSize);
				if (t === undefined) return undefined;
				tracks.push(t);
			}
			if (!tracks.length) return undefined;
			const n = Number(count);
			if (count === "auto-fill" || count === "auto-fit")
				out.push({ repeat: count, tracks });
			else if (Number.isInteger(n) && n > 0) out.push({ repeat: n, tracks });
			else return undefined;
			continue;
		}
		const t = track(part, fontSize);
		if (t === undefined) return undefined;
		out.push(t);
	}
	return out.length ? out : undefined;
}

/** A grid line: a line number (`2`, `-1`), `"span n"`, or `"auto"`. */
function gridLine(v: string): number | string | undefined {
	if (v === "auto") return "auto";
	const span = /^span\s+(\d+)$/.exec(v);
	if (span) return Number(span[1]) > 0 ? `span ${span[1]}` : undefined;
	const n = Number(v);
	return Number.isInteger(n) && n !== 0 ? n : undefined;
}

const SHIFTS = ["shiftX", "shiftY", "shiftXPercent", "shiftYPercent"] as const;

/**
 * One side of a `translate`, in dp and in percents of the element's own size:
 * a length, a percentage, or their sum (`calc(100% - 2px)`).
 */
function shift(v: string, fontSize: number): [dp: number, percent: number] {
	const sum = /^calc\((\S+) ([+-]) (\S+)\)$/.exec(v);
	if (sum) {
		const [, a = "", sign, b = ""] = sum;
		const [dp, percent] = shift(a, fontSize);
		const [dp2, percent2] = shift(b, fontSize);
		const by = sign === "-" ? -1 : 1;
		return [dp + by * dp2, percent + by * percent2];
	}
	const n = length(v, fontSize);
	if (typeof n === "number") return [n, 0];
	const percent = Number.parseFloat(n ?? "");
	return [0, Number.isFinite(percent) ? percent : 0];
}

const ALIGN: { [v: string]: string } = {
	start: "flex-start",
	"flex-start": "flex-start",
	end: "flex-end",
	"flex-end": "flex-end",
	center: "center",
	stretch: "stretch",
	baseline: "baseline",
	normal: "stretch",
	"space-between": "space-between",
	"space-around": "space-around",
	"space-evenly": "space-evenly",
};

const camel = (prop: string): string =>
	prop.replace(/-(\w)/g, (_, c: string) => c.toUpperCase());

const SIDES = ["Top", "Right", "Bottom", "Left"] as const;

/** `a`, `a b`, `a b c` or `a b c d` → top, right, bottom, left. */
function fourSides(values: string[]): [string, string, string, string] | null {
	const [a, b = a, c = a, d = b] = values;
	return a === undefined ||
		b === undefined ||
		c === undefined ||
		d === undefined
		? null
		: [a, b, c, d];
}

const TEXT_KEYS = new Set([
	"color",
	"fontSize",
	"fontWeight",
	"fontStyle",
	"fontFamily",
	"textDecoration",
	"textAlign",
	"lineHeight",
	"letterSpacing",
]);

/** One declaration into the host's keys (`out`); what orbit does not draw is skipped. */
function apply(
	prop: string,
	v: string,
	out: Style,
	state: {
		flex: boolean;
		scroll: boolean;
		fontSize: number;
		weight: number;
		color?: string;
		cursor?: string;
		paint?: Paint;
		inline?: boolean;
		valign?: string;
		nowrap?: boolean;
		through?: boolean;
		bare?: boolean;
		/** `position: fixed`: its percentages are the window's. */
		fixed?: boolean;
		/** Sizes that mix a percentage and a length, by the host's key. */
		mixed?: Map<string, string>;
	},
): void {
	const len = (x: string) => length(x, state.fontSize);
	const set = (key: string, x: string | number | undefined) => {
		if (x !== undefined) out[key] = x;
	};
	const sides = (prefix: string, suffix: string, value: string) => {
		const four = fourSides(split(value, " "));
		if (!four) return;
		four.forEach((x, i) => {
			set(`${prefix}${SIDES[i]}${suffix}`, len(x));
		});
	};
	switch (prop) {
		case "display":
			state.inline = v.startsWith("inline-");
			// The host lays a box out as flex unless told `none` or `grid`.
			if (v === "none" || v === "grid") out.display = v;
			else if (v === "inline-grid") out.display = "grid";
			else delete out.display;
			state.flex = v === "flex" || v === "inline-flex";
			return;
		case "grid-template-columns":
		case "grid-template-rows":
		case "grid-auto-columns":
		case "grid-auto-rows": {
			const key = prop.replace(/-(\w)/g, (_, c: string) => c.toUpperCase());
			const list = trackList(v, state.fontSize, prop.includes("template"));
			// Sent as JSON text: a style value is a string or a number, and an
			// unchanged list then compares equal.
			if (list) out[key] = JSON.stringify(list);
			else delete out[key];
			return;
		}
		case "grid-auto-flow":
			if (/^(row|column)?\s*(dense)?$/.test(v))
				out.gridAutoFlow = `${/column/.test(v) ? "column" : "row"}${/dense/.test(v) ? " dense" : ""}`;
			return;
		case "grid-column":
		case "grid-row": {
			const [a = "auto", b] = v.split("/").map((x) => x.trim());
			const base = prop === "grid-column" ? "gridColumn" : "gridRow";
			// `grid-column: 2` alone ends `auto`: one track after its start.
			set(`${base}Start`, gridLine(a));
			set(`${base}End`, gridLine(b ?? "auto"));
			return;
		}
		case "grid-column-start":
		case "grid-column-end":
		case "grid-row-start":
		case "grid-row-end":
			set(camel(prop), gridLine(v));
			return;
		case "grid-area": {
			// row-start / column-start / row-end / column-end.
			const [top = "auto", left = "auto", bottom = "auto", right = "auto"] = v
				.split("/")
				.map((x) => x.trim());
			set("gridRowStart", gridLine(top));
			set("gridColumnStart", gridLine(left));
			set("gridRowEnd", gridLine(bottom));
			set("gridColumnEnd", gridLine(right));
			return;
		}
		case "justify-items":
		case "justify-self": {
			const key = prop === "justify-items" ? "justifyItems" : "justifySelf";
			set(key, ALIGN[v.replace(/^(safe|unsafe|legacy) /, "")]);
			return;
		}
		case "place-items":
		case "place-self":
		case "place-content": {
			const [a = "", b = a] = split(v, " ");
			const [alignKey, justifyKey] =
				prop === "place-items"
					? ["alignItems", "justifyItems"]
					: prop === "place-self"
						? ["alignSelf", "justifySelf"]
						: ["alignContent", "justifyContent"];
			set(alignKey, ALIGN[a]);
			set(justifyKey, ALIGN[b]);
			return;
		}
		case "width":
		case "height":
		case "min-width":
		case "min-height":
		case "max-width":
		case "max-height": {
			const key = prop.replace(/-(\w)/, (_, c: string) => c.toUpperCase());
			state.mixed?.delete(key);
			if (v.startsWith("calc(") && v.includes("%")) {
				state.mixed ??= new Map();
				state.mixed.set(key, v);
				return;
			}
			// `max-w-none` lifts a limit set before it (the preflight's
			// `max-width: 100%` on an image).
			if (v === "none") {
				delete out[key];
				return;
			}
			// The host makes a stretched box as wide as its content.
			if (key === "width" || key === "height")
				if (v === "fit-content" || v === "max-content") {
					out[key] = "fit-content";
					return;
				} else delete out[key];
			if (/content$/.test(v)) return;
			set(key, len(v));
			return;
		}
		case "translate": {
			for (const key of SHIFTS) delete out[key];
			if (v === "none") return;
			split(v, " ").forEach((part, i) => {
				const [dp, percent] = shift(part, state.fontSize);
				const axis = i === 0 ? "X" : "Y";
				if (dp !== 0) out[`shift${axis}`] = dp;
				if (percent !== 0) out[`shift${axis}Percent`] = percent;
			});
			return;
		}
		case "padding":
		case "margin":
			sides(prop, "", v);
			return;
		case "padding-inline":
		case "margin-inline":
		case "padding-block":
		case "margin-block": {
			const [a, b = a] = split(v, " ");
			const base = prop.startsWith("padding") ? "padding" : "margin";
			const [x, y] = prop.endsWith("inline")
				? ["Left", "Right"]
				: ["Top", "Bottom"];
			if (a !== undefined && b !== undefined) {
				set(`${base}${x}`, len(a));
				set(`${base}${y}`, len(b));
			}
			return;
		}
		case "padding-block-start":
		case "padding-block-end":
		case "padding-inline-start":
		case "padding-inline-end":
		case "margin-block-start":
		case "margin-block-end":
		case "margin-inline-start":
		case "margin-inline-end":
		case "padding-top":
		case "padding-right":
		case "padding-bottom":
		case "padding-left":
		case "margin-top":
		case "margin-right":
		case "margin-bottom":
		case "margin-left": {
			const [base = "", ...rest] = prop.split("-");
			const where = rest.join("-");
			const side =
				{
					"block-start": "Top",
					"block-end": "Bottom",
					"inline-start": "Left",
					"inline-end": "Right",
				}[where] ?? `${where.charAt(0).toUpperCase()}${where.slice(1)}`;
			set(`${base}${side}`, len(v));
			return;
		}
		case "inset":
			sides("", "", v);
			for (const s of SIDES) {
				const k = s;
				if (out[k] !== undefined) {
					out[k.toLowerCase()] = out[k];
					delete out[k];
				}
			}
			return;
		case "inset-inline":
		case "inset-block": {
			const [a, b = a] = split(v, " ");
			const [x, y] =
				prop === "inset-inline" ? ["left", "right"] : ["top", "bottom"];
			if (a !== undefined && b !== undefined) {
				set(x, len(a));
				set(y, len(b));
			}
			return;
		}
		case "top":
		case "right":
		case "bottom":
		case "left":
			set(prop, len(v));
			return;
		case "inset-inline-start":
			set("left", len(v));
			return;
		case "inset-inline-end":
			set("right", len(v));
			return;
		case "gap":
		case "row-gap":
		case "column-gap": {
			const [a, b = a] = split(v, " ");
			if (prop === "gap" && a !== undefined && b !== undefined) {
				set("rowGap", len(a));
				set("columnGap", len(b));
			} else set(prop === "row-gap" ? "rowGap" : "columnGap", len(v));
			return;
		}
		case "flex": {
			const parts = split(v, " ");
			if (v === "none")
				Object.assign(out, { flexGrow: 0, flexShrink: 0, flexBasis: "auto" });
			else if (v === "auto")
				Object.assign(out, { flexGrow: 1, flexShrink: 1, flexBasis: "auto" });
			else {
				const [grow, shrink = "1", basis = "0%"] = parts;
				set("flexGrow", Number(grow));
				set("flexShrink", Number(shrink));
				set("flexBasis", len(basis));
			}
			return;
		}
		case "flex-grow":
			set("flexGrow", Number(v));
			return;
		case "flex-shrink":
			set("flexShrink", Number(v));
			return;
		case "flex-basis":
			set("flexBasis", len(v));
			return;
		case "flex-direction":
			set("flexDirection", v);
			return;
		case "flex-wrap":
			set("flexWrap", v);
			return;
		case "align-items":
		case "align-self":
		case "align-content":
		case "justify-content":
		case "justify-items":
		case "justify-self":
			set(camel(prop), ALIGN[v.replace(/^safe /, "")]);
			return;
		case "position":
			state.fixed = v === "fixed";
			set(
				"position",
				v === "absolute" || v === "fixed" ? "absolute" : "relative",
			);
			return;
		case "pointer-events":
			state.through = v === "none";
			return;
		case "fill":
		case "stroke": {
			const paint = /^(none|currentcolor)$/i.test(v)
				? v.replace(/^currentcolor$/i, "currentColor")
				: cssColor(v, state.color);
			if (paint !== undefined) state.paint = { ...state.paint, [prop]: paint };
			return;
		}
		case "stroke-width":
			state.paint = { ...state.paint, [prop]: v.replace(/px$/, "") };
			return;
		case "vertical-align":
			state.valign = v;
			return;
		case "white-space":
			state.nowrap = v === "nowrap" || v === "pre";
			return;
		case "cursor":
			state.cursor = v;
			return;
		case "overflow":
		case "overflow-y":
		case "overflow-x":
			if (v === "auto" || v === "scroll") {
				if (prop !== "overflow-x") state.scroll = true;
			} else if (v === "hidden" || v === "clip") out.overflow = "hidden";
			return;
		case "aspect-ratio": {
			const [a, b] = v.split("/").map((x) => Number(x.trim()));
			if (a !== undefined && Number.isFinite(a))
				set("aspectRatio", b !== undefined && b > 0 ? a / b : a);
			return;
		}
		case "border-width":
			sides("border", "Width", v);
			if (new Set(SIDES.map((s) => out[`border${s}Width`])).size === 1)
				for (const s of SIDES) {
					out.borderWidth = out[`border${s}Width`] ?? 0;
					delete out[`border${s}Width`];
				}
			return;
		case "border-inline-width":
		case "border-block-width": {
			const [a, b = a] = split(v, " ");
			const [x, y] =
				prop === "border-inline-width" ? ["Left", "Right"] : ["Top", "Bottom"];
			if (a !== undefined && b !== undefined) {
				set(`border${x}Width`, len(a));
				set(`border${y}Width`, len(b));
			}
			return;
		}
		case "border-top-width":
		case "border-right-width":
		case "border-bottom-width":
		case "border-left-width": {
			const side = prop.split("-")[1] ?? "";
			set(`border${side.charAt(0).toUpperCase()}${side.slice(1)}Width`, len(v));
			return;
		}
		case "border-style":
			if (v === "none" || v === "hidden") out.borderStyleNone = 1;
			else delete out.borderStyleNone;
			return;
		case "border-color":
		case "border-inline-color":
		case "border-block-color":
		case "border-top-color":
		case "border-bottom-color":
		case "border-left-color":
		case "border-right-color": {
			const [first] = split(v, " ");
			if (first !== undefined) set("borderColor", cssColor(first, state.color));
			return;
		}
		case "border-radius": {
			const [first] = split(v, " ");
			if (first !== undefined) set("borderRadius", len(first));
			return;
		}
		case "background-color":
			set("backgroundColor", cssColor(v, state.color));
			return;
		case "background-image": {
			const gradient = linearGradient(v, (token) => {
				const css = cssColor(token, state.color);
				if (css === undefined) return undefined;
				const argb = colorToArgb(css);
				return [
					((argb >> 16) & 255) / 255,
					((argb >> 8) & 255) / 255,
					(argb & 255) / 255,
					((argb >>> 24) & 255) / 255,
				];
			});
			if (gradient === null) delete out.backgroundGradient;
			else out.backgroundGradient = gradient;
			return;
		}
		case "color": {
			const c = cssColor(v, state.color);
			if (c) {
				out.color = c;
				state.color = c;
			}
			return;
		}
		case "appearance":
			state.bare = v === "none";
			return;
		case "opacity":
			set(
				"opacity",
				v.endsWith("%") ? Number(v.slice(0, -1)) / 100 : Number(v),
			);
			return;
		case "font-size": {
			const n = len(v);
			if (typeof n === "number") {
				out.fontSize = n;
				state.fontSize = n;
			}
			return;
		}
		case "font-weight": {
			// bolder / lighter: CSS's relative weights, from the inherited one.
			const w = state.weight;
			const weight =
				v === "bold"
					? 700
					: v === "normal"
						? 400
						: v === "bolder"
							? w < 350
								? 400
								: w < 550
									? 700
									: 900
							: v === "lighter"
								? w < 550
									? 100
									: w < 750
										? 400
										: 700
								: Number(v);
			if (Number.isFinite(weight)) {
				out.fontWeight = String(weight);
				state.weight = weight;
			}
			return;
		}
		case "font-style":
			set("fontStyle", v);
			return;
		case "font-family": {
			const family = fontFamily(v);
			if (family) out.fontFamily = family;
			return;
		}
		case "line-height": {
			// Unitless: a multiple of the font size, kept so it follows a size set later.
			if (/^\d*\.?\d+$/.test(v)) set("lineHeight", `${v}x`);
			else set("lineHeight", len(v));
			return;
		}
		case "letter-spacing":
			set("letterSpacing", len(v));
			return;
		case "text-decoration":
		case "text-decoration-line":
			out.textDecoration = v;
			return;
		case "text-align":
			set("textAlign", v === "start" ? "left" : v === "end" ? "right" : v);
			return;
		case "object-fit":
			set("objectFit", v);
			return;
		case "image-rendering":
			// Tailwind has no utility for it: `[image-rendering:pixelated]`.
			set("imageRendering", v);
			return;
		case "object-view-box":
			// One rectangle of the image, in its own px, shown as if it were
			// the whole image: a sprite cut from an atlas.
			// `[object-view-box:xywh(16px_0_16px_16px)]`.
			set("objectViewBox", viewBox(v));
			return;
		case "field-sizing":
			set("fieldSizing", v);
			return;
		case "backdrop-filter": {
			const m = /blur\(([\d.]+)px\)/.exec(v);
			if (m) set("backdropBlur", Number(m[1]));
			return;
		}
		case "box-shadow":
			shadow(v, out, state.color);
			return;
		default:
			return;
	}
}

/** The first visible outer shadow of a `box-shadow` list (orbit draws one). */
function shadow(v: string, out: Style, current: string | undefined): void {
	for (const layer of split(v, ",")) {
		const parts = split(layer, " ");
		if (parts.includes("inset")) continue;
		const color = parts.find(isColor);
		const numbers = parts.filter((p) => !isColor(p)).map((p) => length(p, 16));
		if (!color || numbers.some((n) => typeof n !== "number")) continue;
		const [x = 0, y = 0, blur = 0, spread = 0] = numbers.map(Number);
		const css = cssColor(color, current);
		if (!css || (/^#[0-9a-f]{8}$/i.test(color) && color.endsWith("00")))
			continue;
		if (x === 0 && y === 0 && blur === 0 && spread === 0) continue;
		Object.assign(out, {
			shadowX: x,
			shadowY: y,
			shadowBlur: blur,
			shadowSpread: spread,
			shadowColor: css,
		});
		return;
	}
}

/**
 * Equal sides back into one key (`padding`, `marginHorizontal`, `gap`), and
 * nothing the host already assumes (a zero margin or padding, a border colour
 * without a border): the base layer sets those on every element. A border
 * nothing colours takes the text's, `current`.
 */
function compact(style: Style, current: string | undefined): void {
	for (const [key, value] of Object.entries(style))
		if (value === 0 && /^(margin|padding)/.test(key)) delete style[key];
	const bordered = [
		"borderWidth",
		"borderTopWidth",
		"borderRightWidth",
		"borderBottomWidth",
		"borderLeftWidth",
	].some((k) => typeof style[k] === "number" && style[k] !== 0);
	if (!bordered) delete style.borderColor;
	else if (style.borderColor === undefined && current !== undefined)
		style.borderColor = current;
	for (const base of ["padding", "margin"]) {
		const [t, r, b, l] = SIDES.map((side) => style[`${base}${side}`]);
		if (t !== undefined && t === r && r === b && b === l) {
			for (const side of SIDES) delete style[`${base}${side}`];
			style[base] = t;
			continue;
		}
		if (l !== undefined && l === r) {
			delete style[`${base}Left`];
			delete style[`${base}Right`];
			style[`${base}Horizontal`] = l;
		}
		if (t !== undefined && t === b) {
			delete style[`${base}Top`];
			delete style[`${base}Bottom`];
			style[`${base}Vertical`] = t;
		}
	}
	if (style.rowGap !== undefined && style.rowGap === style.columnGap) {
		style.gap = style.rowGap;
		delete style.rowGap;
		delete style.columnGap;
	}
}

// ─── Sharing computed styles ─────────────────────────────────────────
//
// A list's rows have the same classes, inherit the same text style and sit
// under parents whose variables are the same: computing each row's style
// anew was most of a large update's JavaScript (orbit story 04-04). An
// element's style is shared with those it has all of this in common with: the
// cache key holds everything `resolve` reads, and of its ancestors and
// siblings, which of the rules that look at them hold; scheme and viewport are only read (and
// keyed) when the element's rules read them, so an element depends on the
// same signals whether its style came from the cache or not.

/** What an element's tag and classes say about sharing its style. */
interface Shape {
	/** The conditions that look at ancestors or siblings: whether they hold. */
	around: StyleCondition[];
	/** Attributes the rules that may apply look at. */
	attributes: string[];
}

interface CacheEntry {
	/** Whether `resolve` read the scheme or the viewport for this key. */
	scheme: boolean;
	viewport: boolean;
	/** By scheme and viewport, when read. */
	computed: Map<string, Computed>;
}

const shapes = new Map<string, Shape>();
const computedCache = new Map<string, CacheEntry>();
/** Past this many keys the cache starts over (keys hold identities of variable maps). */
const CACHE_LIMIT = 4096;
/** The reactive values the running `resolve` read. */
let reads = { scheme: false, viewport: false };
const varsIds = new WeakMap<ReadonlyMap<string, string>, number>();
let nextVarsId = 1;

function varsId(vars: ReadonlyMap<string, string> | undefined): number {
	if (vars === undefined) return -1;
	if (vars.size === 0) return 0;
	let id = varsIds.get(vars);
	if (id === undefined) {
		id = nextVarsId++;
		varsIds.set(vars, id);
	}
	return id;
}

/** `:hover`… among the attributes a shape reads: no attribute is named so. */
const stateNames = new Map<string, State>(STATES.map((s) => [`:${s}`, s]));

/** Whether `cond` looks at other elements; the attribute names it reads go to `attributes`. */
function structural(cond: StyleCondition, attributes: Set<string>): boolean {
	if ("attribute" in cond) {
		if (cond.attribute !== "class") attributes.add(cond.attribute);
		return false;
	}
	if ("state" in cond && isState(cond.state)) attributes.add(`:${cond.state}`);
	if ("not" in cond) return cond.not.some((c) => structural(c, attributes));
	if ("any" in cond) return cond.any.some((c) => structural(c, attributes));
	if ("all" in cond) return cond.all.some((c) => structural(c, attributes));
	return (
		"ancestor" in cond ||
		"parent" in cond ||
		"previous" in cond ||
		"previousAdjacent" in cond ||
		"has" in cond ||
		"position" in cond
	);
}

function shapeOf(
	el: StyledElement,
	classes: readonly string[],
	key: string,
): Shape {
	const known = shapes.get(key);
	if (known) return known;
	const attributes = new Set<string>();
	const around: StyleCondition[] = [];
	const tags = el.root ? ["*", el.tag, "html", "body"] : ["*", el.tag];
	const candidates = [
		...tags.flatMap((tag) => elementRules.get(tag) ?? []),
		...classes.flatMap((cls) => selfRules.get(cls) ?? []),
	];
	for (const { rule } of candidates)
		for (const cond of rule.when ?? [])
			if (structural(cond, attributes)) around.push(cond);
	const shape = { around, attributes: [...attributes] };
	if (shapes.size >= CACHE_LIMIT) shapes.clear();
	shapes.set(key, shape);
	return shape;
}

/** The key `el`'s style is shared under; null: computed for `el` alone. */
function cacheKey(el: StyledElement, inherited: Style): string | null {
	// Written for one element, and often again at each move.
	if (el.inline?.()) return null;
	const classes = el.classes();
	const head = `${el.root ? "!" : ""}${el.tag} ${classes.join(" ")}`;
	const shape = shapeOf(el, classes, head);
	let key = `${head}|${inherited.fontSize}|${inherited.color}|${inherited.fontWeight}|${varsId(el.parent?.vars)}`;
	for (const name of shape.attributes) {
		const state = stateNames.get(name);
		if (state) {
			if (el.state?.(state)) key += `|${name}`;
			continue;
		}
		const value = el.attribute(name);
		// Quoted: a value holding `|` cannot pose as the next attribute.
		key += value === null ? "|-" : `|${JSON.stringify(value)}`;
	}
	for (const cond of shape.around) key += holds(cond, el) ? "|1" : "|0";
	aimedAt(el, ({ order }) => {
		key += `|@${order}`;
	});
	return key;
}

function variant(entry: CacheEntry): string {
	const scheme = entry.scheme ? colorScheme() : "";
	if (!entry.viewport) return scheme;
	const { width, height } = viewportSize();
	return `${scheme} ${width}x${height}`;
}

/**
 * `el`'s style: the table's rules cascaded, custom properties resolved, read
 * into the host's keys. `inherited` is the text style it inherits (and its
 * colour, for `currentcolor`). Elements alike share one (read-only) result.
 */
export function computeStyle(el: StyledElement, inherited: Style): Computed {
	const key = cacheKey(el, inherited);
	if (key === null) return resolve(el, inherited);
	let entry = computedCache.get(key);
	if (entry) {
		const hit = entry.computed.get(variant(entry));
		if (hit) return hit;
	} else {
		if (computedCache.size >= CACHE_LIMIT) computedCache.clear();
		entry = { scheme: false, viewport: false, computed: new Map() };
		computedCache.set(key, entry);
	}
	const outer = reads;
	reads = { scheme: false, viewport: false };
	let computed: Computed;
	let read: typeof reads;
	try {
		computed = resolve(el, inherited);
	} finally {
		read = reads;
		reads = outer;
	}
	if ((read.scheme && !entry.scheme) || (read.viewport && !entry.viewport)) {
		// Results stored without that dimension in their key are no longer told apart.
		entry.scheme ||= read.scheme;
		entry.viewport ||= read.viewport;
		entry.computed.clear();
	}
	entry.computed.set(variant(entry), computed);
	return computed;
}

function resolve(el: StyledElement, inherited: Style): Computed {
	const own = new Map<string, string>();
	const declared: Array<[string, string]> = [];
	const placeholder: Array<[string, string]> = [];
	for (const hit of hits(el)) {
		for (const [prop, value] of hit.declarations) {
			const v = pick(value);
			if (hit.pseudo === "placeholder") placeholder.push([prop, v]);
			else if (hit.pseudo !== null) continue;
			else if (prop.startsWith("--")) own.set(prop, v);
			else declared.push([prop, v]);
		}
	}
	const inline = el.inline?.();
	if (inline)
		for (const [prop, value] of inlineDeclarations(inline)) {
			if (prop.startsWith("--")) own.set(prop, value);
			else declared.push([prop, value]);
		}
	const parentVars = el.parent?.vars;
	const resolving = new Set<string>();
	const lookup = (name: string): string | null => {
		const mine = own.get(name);
		if (mine !== undefined) {
			if (resolving.has(name)) return null;
			resolving.add(name);
			const r = substitute(mine, lookup);
			resolving.delete(name);
			return r;
		}
		const registered = properties[name];
		if (!registered || registered.inherits) {
			const up = parentVars?.get(name);
			if (up !== undefined) return up;
		}
		return registered?.initial ?? null;
	};
	const vars = new Map<string, string>();
	for (const name of own.keys()) {
		const r = lookup(name);
		if (r !== null) vars.set(name, r);
	}
	if (parentVars) {
		for (const [name, value] of parentVars) {
			const registered = properties[name];
			if (!vars.has(name) && (!registered || registered.inherits))
				vars.set(name, value);
		}
	}
	const inheritedSize = inherited.fontSize;
	const inheritedColor = inherited.color;
	const inheritedWeight = Number(inherited.fontWeight ?? 400);
	const state = {
		flex: false,
		scroll: false,
		fontSize: typeof inheritedSize === "number" ? inheritedSize : 16,
		weight: Number.isFinite(inheritedWeight) ? inheritedWeight : 400,
		color: typeof inheritedColor === "string" ? inheritedColor : undefined,
		cursor: undefined as string | undefined,
		paint: undefined as Paint | undefined,
		inline: false,
		valign: undefined as string | undefined,
		nowrap: false,
		through: false,
		bare: false,
		fixed: false,
		mixed: undefined as Map<string, string> | undefined,
	};
	const style: Style = {};
	// font-size, color and font-weight first: em lengths, currentcolor and
	// bolder read them.
	const first = (p: string) =>
		p === "font-size" || p === "color" || p === "font-weight";
	const ordered = [
		...declared.filter(([p]) => first(p)),
		...declared.filter(([p]) => !first(p)),
	];
	const finished = new Map<string, string>();
	for (const [prop, raw] of ordered) {
		const v = substitute(raw, lookup);
		if (v === null) continue;
		const value = evaluateCalc(v).trim();
		apply(prop, value, style, state);
		if (finishes(prop)) {
			// In the order they were said, the last one last.
			finished.delete(prop);
			finished.set(prop, value);
		}
	}
	if (state.fixed) {
		for (const [key, value] of state.mixed ?? []) {
			const [dp, percent] = shift(value, state.fontSize);
			const { width, height } = viewportSize();
			const of = /width$/i.test(key) ? width : height;
			style[key] = Math.max(0, (percent / 100) * of + dp);
		}
	}
	compact(style, state.color);
	if (style.borderStyleNone !== undefined) {
		delete style.borderStyleNone;
		for (const side of SIDES) delete style[`border${side}Width`];
		style.borderWidth = 0;
	}
	// Said side by side and all the same: one border, which the host strokes.
	const [top, ...others] = SIDES.map(
		(side) => style[`border${side}Width`] ?? style.borderWidth ?? 0,
	);
	if (top !== undefined && others.every((width) => width === top)) {
		if (top !== 0 || style.borderWidth !== undefined) style.borderWidth = top;
		for (const side of SIDES) delete style[`border${side}Width`];
	}
	const box: Style = {};
	const text: Style = {};
	for (const [key, value] of Object.entries(style)) {
		(TEXT_KEYS.has(key) ? text : box)[key] = value;
	}
	if (state.flex && box.flexDirection === undefined)
		box.flexDirection = "row";
	const computed: Computed = {
		box,
		text,
		flex: state.flex,
		scroll: state.scroll,
		vars,
	};
	const dp = (key: (typeof SHIFTS)[number]) => Number(box[key] ?? 0);
	const finish = finishOf(
		finished,
		lookup,
		(text) => length(evaluateCalc(text), state.fontSize),
		[dp("shiftX"), dp("shiftXPercent"), dp("shiftY"), dp("shiftYPercent")],
		SIDES.map((side) =>
			Number(box[`border${side}Width`] ?? box.borderWidth ?? 0),
		),
	);
	if (finish) computed.finish = finish;
	if (state.through) computed.through = true;
	if (state.bare) computed.bare = true;
	if (state.inline) computed.inline = true;
	if (state.valign !== undefined) computed.valign = state.valign;
	if (state.nowrap) computed.nowrap = true;
	if (state.paint !== undefined) computed.paint = state.paint;
	if (state.cursor !== undefined) computed.cursor = state.cursor;
	for (const [prop, raw] of placeholder) {
		const v = substitute(raw, lookup);
		if (prop === "color" && v !== null)
			computed.placeholder = cssColor(v.trim(), state.color);
	}
	return computed;
}
