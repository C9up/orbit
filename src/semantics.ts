/**
 * What an element is, for those who do not see it or have no mouse: a host
 * that says `semantics` (a desktop) receives it with the node, and gives it
 * to the keyboard and to the system's screen reader. Other hosts are sent
 * nothing.
 */

import { untrack } from "@c9up/aurora/core";
import { currentHost } from "./host.js";
import type { NativeNode } from "./node.js";
import { effect } from "./page.js";

/** Only what is said: an element nobody needs to know about has none. */
export type Semantics = {
	/** Its ARIA role: the one given, or its tag's. */
	role?: string;
	/** A heading's. */
	level?: number;
	/** `@click`: it can be pressed. */
	press?: true;
	/** `@keydown` or `@keyup`: it hears the keys typed in it. */
	keys?: true;
	disabled?: true;
	hidden?: true;
	/** `pointer-events: none`: the mouse goes through it; false: not here. */
	through?: boolean;
	/** `user-select`: whether the mouse selects the texts it holds. */
	select?: boolean;
	/** `data-window-drag`: held by it, the window moves. */
	drag?: true;
	/** `@contextmenu`: it has a menu of its own. */
	menu?: true;
	/** It floats above the app: an `overlay()`. */
	layer?: true;
	/** What another window than the app's own shows, by its number. */
	window?: number;
	modal?: true;
	tabindex?: number;
	/** A toolbar's, whose arrows are then up and down. */
	vertical?: true;
	/** `aria-label`: said instead of its text. */
	label?: string;
	/** Its `id`, and those of the elements that name or describe it. */
	id?: string;
	labelledby?: string;
	describedby?: string;
	/** `<label for>`: the id of the field it names. */
	for?: string;
	checked?: "true" | "false" | "mixed";
	expanded?: boolean;
	selected?: boolean;
	/** `aria-valuenow`, `-valuemin`, `-valuemax`: a progress bar's. */
	value?: [number, number, number];
	live?: "polite" | "assertive";
	/** `aria-activedescendant`: what of it, or of its list, is chosen now. */
	active?: string;
};

const ROLES: { [tag: string]: string } = {
	button: "button",
	h1: "heading",
	h2: "heading",
	h3: "heading",
	h4: "heading",
	h5: "heading",
	h6: "heading",
	ul: "list",
	ol: "list",
	li: "listitem",
	nav: "navigation",
	table: "table",
	tr: "row",
	th: "columnheader",
	td: "cell",
	main: "main",
	aside: "complementary",
	form: "form",
	dialog: "dialog",
	// `<input type>`: asked by that.
	checkbox: "checkbox",
	radio: "radio",
	range: "slider",
};

/** The attributes read here, besides `role`, `id` and `tabindex`. */
const READ =
	/^(aria-|role$|id$|tabindex$|disabled$|for$|href$|data-window-drag$)/;

/** What its style lets the mouse do. */
interface Reach {
	readonly through?: boolean;
	readonly select?: boolean;
}

type Read = (name: string) => string | null;

function semanticsOf(
	tag: string,
	press: boolean,
	keys: boolean,
	read: Read,
	{ through, select }: Reach,
	menu: boolean,
): Semantics {
	const out: Semantics = {};
	const bool = (name: string): boolean | undefined => {
		const value = read(name);
		return value === null || value === "undefined"
			? undefined
			: value !== "false";
	};
	const role =
		read("role")?.trim().split(/\s+/)[0] ||
		(tag === "a" && read("href") !== null ? "link" : ROLES[tag]);
	if (role) out.role = role;
	if (role === "heading") {
		const level = Number(read("aria-level") ?? tag.slice(1));
		out.level = Number.isInteger(level) && level > 0 ? level : 2;
	}
	// A surface for the mouse alone: the keyboard has another way.
	if (press && role !== "presentation" && role !== "none") out.press = true;
	if (keys) out.keys = true;
	if (read("disabled") !== null || bool("aria-disabled")) out.disabled = true;
	if (bool("aria-hidden")) out.hidden = true;
	if (through !== undefined) out.through = through;
	if (select !== undefined) out.select = select;
	if (menu) out.menu = true;
	if (bool("data-window-drag")) out.drag = true;
	if (bool("aria-modal")) out.modal = true;
	const tabindex = read("tabindex");
	if (tabindex !== null && Number.isInteger(Number(tabindex)))
		out.tabindex = Number(tabindex);
	if (role === "toolbar" && read("aria-orientation") === "vertical")
		out.vertical = true;
	const label = read("aria-label")?.trim();
	if (label) out.label = label;
	const id = read("id");
	if (id) out.id = id;
	const labelledby = read("aria-labelledby");
	if (labelledby) out.labelledby = labelledby;
	const describedby = read("aria-describedby");
	if (describedby) out.describedby = describedby;
	const named = tag === "label" ? read("for") : null;
	if (named) out.for = named;
	const checked = read("aria-checked") ?? read("aria-pressed");
	if (checked === "true" || checked === "false" || checked === "mixed")
		out.checked = checked;
	const expanded = bool("aria-expanded");
	if (expanded !== undefined) out.expanded = expanded;
	const selected = bool("aria-selected") ?? bool("aria-current");
	if (selected !== undefined) out.selected = selected;
	const now = read("aria-valuenow");
	if (now !== null && Number.isFinite(Number(now)))
		out.value = [
			Number(now),
			Number(read("aria-valuemin") ?? 0) || 0,
			Number(read("aria-valuemax") ?? 100) || 0,
		];
	const active = read("aria-activedescendant");
	if (active) out.active = active;
	const live = read("aria-live");
	if (live === "polite" || live === "assertive") out.live = live;
	else if (live === null && role === "alert") out.live = "assertive";
	else if (live === null && role === "status") out.live = "polite";
	return out;
}

/** Keep `node`'s `semantics` prop equal to what its attributes say. */
export function bindSemantics(
	node: NativeNode,
	tag: string,
	press: boolean,
	keys: boolean,
	names: Iterable<string>,
	read: Read,
	reach: () => Reach = () => ({}),
	menu = false,
): void {
	if (currentHost().semantics !== true) return;
	const own = ROLES[tag] !== undefined;
	const reached = untrack(reach);
	if (
		!press &&
		!keys &&
		!own &&
		!menu &&
		reached.through === undefined &&
		reached.select === undefined &&
		![...names].some((name) => READ.test(name))
	)
		return;
	let sent = "{}";
	let first = true;
	effect(() => {
		const next = semanticsOf(tag, press, keys, read, reach(), menu);
		const text = JSON.stringify(next);
		if (text !== sent) {
			sent = text;
			// The first is part of the node's creation.
			if (first) node.props.semantics = next;
			else node.setProps({ semantics: next });
		}
		first = false;
	});
}
