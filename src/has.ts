/**
 * `:has(…)`: an element styled by what it holds. The table gives its selector
 * as written; it is read here, once, into conditions on the elements inside.
 */
import { STATES } from "./node.js";
import type { StyleCondition, StyledElement } from "./styles.js";

type Combinator = " " | ">" | "+" | "~";

/** One element of a selector, and how it stands to the one before it. */
interface Step {
	combinator: Combinator;
	tag: string | null;
	when: StyleCondition[];
}

const read = new Map<string, Step[][]>();

/** The index after the bracket that closes the one opened at `from`. */
function closing(text: string, from: number): number {
	let depth = 0;
	for (let i = from; i < text.length; i++) {
		const c = text[i];
		if (c === "\\") i++;
		else if (c === '"' || c === "'") {
			for (i++; i < text.length && text[i] !== c; i++)
				if (text[i] === "\\") i++;
		} else if (c === "(" || c === "[") depth++;
		else if ((c === ")" || c === "]") && --depth === 0) return i + 1;
	}
	return text.length;
}

function alternatives(text: string): string[] {
	const out: string[] = [];
	let start = 0;
	for (let i = 0; i < text.length; i++) {
		const c = text[i];
		if (c === "\\") i++;
		else if (c === "(" || c === "[") i = closing(text, i) - 1;
		else if (c === ",") {
			out.push(text.slice(start, i));
			start = i + 1;
		}
	}
	return [...out, text.slice(start)].map((one) => one.trim());
}

const NAME = /^(?:\\.|[\w-]|[^\0-\x7f])+/;
const plain = (name: string) => name.replace(/\\(.)/g, "$1");
const NEVER: StyleCondition = { state: "unsupported" };

function attribute(body: string): StyleCondition {
	const said = /^([\w-]+)\s*(?:([*^$~|]?)=\s*(.*))?$/.exec(body.trim());
	if (!said) return NEVER;
	const [, name = "", operator, raw] = said;
	if (raw === undefined) return { attribute: name, equals: null };
	const value = raw.replace(/\s+[is]$/, "").replace(/^(["'])(.*)\1$/, "$2");
	switch (operator) {
		case "*":
		case "^":
		case "$":
		case "~":
		case "|":
			return { attribute: name, operator, value };
		default:
			return { attribute: name, equals: value };
	}
}

function pseudo(name: string, args: string | null): StyleCondition {
	if (args !== null) {
		if (name === "is" || name === "where" || name === "not") {
			const any = alternatives(args).map((one): StyleCondition => {
				const steps = selector(one);
				const [step] = steps ?? [];
				if (!step || steps?.length !== 1 || step.combinator !== " ")
					return NEVER;
				const when = [...step.when];
				if (step.tag !== null) when.push({ tag: step.tag });
				return { all: when };
			});
			if (name !== "not") return { any };
			// What cannot be told is not known to be otherwise either.
			return JSON.stringify(any).includes('"unsupported"')
				? NEVER
				: { not: [{ any }] };
		}
		return name.startsWith("nth-")
			? { position: name, of: args.trim() }
			: NEVER;
	}
	switch (name) {
		case "disabled":
		case "checked":
		case "indeterminate":
			return { attribute: name, equals: null };
		case "enabled":
			return { not: [{ attribute: "disabled", equals: null }] };
		default:
			if (/^(first|last|only)-(child|of-type)$/.test(name))
				return { position: name };
			return STATES.some((state) => state === name) ? { state: name } : NEVER;
	}
}

function selector(text: string): Step[] | null {
	const steps: Step[] = [];
	let combinator: Combinator = " ";
	let step: Step | null = null;
	const now = (): Step => {
		if (!step) {
			step = { combinator, tag: null, when: [] };
			steps.push(step);
		}
		return step;
	};
	for (let i = 0; i < text.length; ) {
		const c = text[i] ?? "";
		const between = /^\s*([>+~]?)\s*/.exec(text.slice(i));
		if (between?.[0]) {
			combinator = (between[1] || " ") as Combinator;
			step = null;
			i += between[0].length;
			continue;
		}
		if (c === "*") {
			now();
			i++;
		} else if (c === "[") {
			const end = closing(text, i);
			now().when.push(attribute(text.slice(i + 1, end - 1)));
			i = end;
		} else {
			const at = c === "." || c === ":" ? i + 1 : i;
			const name = NAME.exec(text.slice(at))?.[0];
			if (name === undefined) return null;
			i = at + name.length;
			if (c === ".") now().when.push({ class: plain(name) });
			else if (c !== ":") now().tag = name.toLowerCase();
			else if (text[i] === "(") {
				const end = closing(text, i);
				now().when.push(pseudo(name, text.slice(i + 1, end - 1)));
				i = end;
			} else now().when.push(pseudo(name, null));
		}
	}
	return steps;
}

type Holds = (cond: StyleCondition, el: StyledElement) => boolean;

/** Whether `el` is what the steps up to `at` lead to from `scope`. */
function leads(
	steps: Step[],
	at: number,
	el: StyledElement,
	scope: StyledElement,
	holds: Holds,
): boolean {
	const step = steps[at];
	if (!step || (step.tag !== null && step.tag !== el.tag)) return false;
	if (!step.when.every((cond) => holds(cond, el))) return false;
	const from = (other: StyledElement | null): boolean =>
		other !== null &&
		(at === 0
			? other === scope
			: other !== scope && leads(steps, at - 1, other, scope, holds));
	switch (step.combinator) {
		case ">":
			return from(el.parent);
		case "+":
			return from(el.previous);
		case "~":
			for (let p = el.previous; p; p = p.previous) if (from(p)) return true;
			return false;
		default:
			for (let a = el.parent; a; a = a.parent) if (from(a)) return true;
			return false;
	}
}

function anyInside(
	el: StyledElement,
	deep: boolean,
	test: (inside: StyledElement) => boolean,
): boolean {
	for (const child of el.children?.() ?? [])
		if (test(child) || (deep && anyInside(child, true, test))) return true;
	return false;
}

/** Whether `:has(text)` holds for `el` (reactive). */
export function has(text: string, el: StyledElement, holds: Holds): boolean {
	let list = read.get(text);
	if (!list) {
		list = alternatives(text).flatMap((one) => {
			const steps = selector(one);
			return steps?.length ? [steps] : [];
		});
		if (read.size >= 1024) read.clear();
		read.set(text, list);
	}
	return list.some((steps) => {
		const beside = steps[0]?.combinator === "+" || steps[0]?.combinator === "~";
		const root = beside ? el.parent : el;
		if (!root) return false;
		const deep = steps.length > 1 || steps[0]?.combinator === " ";
		return anyInside(root, deep, (inside) =>
			leads(steps, steps.length - 1, inside, el, holds),
		);
	});
}
