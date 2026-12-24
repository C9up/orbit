import { html, signal } from "@c9up/aurora/core";
import { describe, expect, it } from "vitest";
import { mount, useHost } from "../../src/index.js";
import { FakeHost } from "./fakeHost.js";

class DesktopHost extends FakeHost {
	readonly semantics = true;
	readonly states = true;
	override layout(): string {
		return JSON.stringify([[10, 100, 116, 30]]);
	}
}

interface Said {
	role?: string;
	expanded?: boolean;
	active?: string;
	id?: string;
	disabled?: boolean;
	selected?: boolean;
}

function show(template: Parameters<typeof mount>[0], host = new DesktopHost()) {
	useHost(host);
	const root = mount(template, { viewport: { width: 400, height: 800 } });
	const said = (tag: number) =>
		Object(host.nodes.get(tag)?.props.semantics) as Said;
	const textOf = (tag: number): string => {
		const node = host.nodes.get(tag);
		if (!node || node.props.height === 0) return "";
		return `${node.props.text ?? ""}${node.children.map(textOf).join("")}`;
	};
	const all = (role: string) =>
		[...host.nodes.keys()].filter((tag) => said(tag).role === role);
	const box = all("combobox")[0] ?? 0;
	const send = (tag: number, type: string, data: object) => {
		host.handler?.(tag, type, 0, 0, JSON.stringify(data));
		root.flush();
	};
	const options = () => all("option");
	return {
		host,
		root,
		said: () => said(box),
		shown: () => textOf(box),
		options: () => options().map(textOf),
		selected: () =>
			options()
				.filter((tag) => said(tag).selected)
				.map(textOf),
		on: () => {
			const { active } = said(box);
			const at = options().find((tag) => said(tag).id === active);
			return at === undefined ? null : textOf(at);
		},
		open: () => send(box, "topPress", {}),
		pick: (label: string) =>
			send(options().find((t) => textOf(t) === label) ?? 0, "topPress", {}),
		key: (key: string) => send(box, "topKeyDown", { key, id: 1 }),
	};
}

type Chosen = {
	type: string;
	target: { value: string; selectedIndex: number };
};

describe("a select", () => {
	it("shows its first choice, or the one marked, and lists them all", () => {
		const { shown, open, options, said, selected } = show(
			html`<div><select><option>One</option><option value="2" selected>Two</option></select></div>`,
		);
		expect(shown()).toBe("Two");
		expect(options()).toEqual([]);
		expect(said().expanded).toBe(false);
		open();
		expect(said().expanded).toBe(true);
		expect(options()).toEqual(["One", "Two"]);
		expect(selected()).toEqual(["Two"]);
	});

	it("tells what is chosen, once, and closes", () => {
		const heard: string[] = [];
		const hear = (e: Chosen) =>
			heard.push(`${e.type} ${e.target.value} ${e.target.selectedIndex}`);
		const { shown, open, options, pick } = show(
			html`<div><select @input=${hear} @change=${hear}><option value="1">One</option><optgroup label="More"><option value="2">Two</option></optgroup></select></div>`,
		);
		open();
		pick("Two");
		expect(shown()).toBe("Two");
		expect(options()).toEqual([]);
		open();
		pick("Two");
		expect(heard).toEqual(["input 2 1", "change 2 1"]);
	});

	it("follows what it is bound to, and choices that come later", () => {
		const bound = signal("b");
		const list = signal(["a"]);
		const { shown, root } = show(
			html`<div><select .value=${() => bound()}>${() => list().map((v) => html`<option value=${v}>${v.toUpperCase()}</option>`)}</select></div>`,
		);
		expect(shown()).toBe("");
		list(["a", "b", "c"]);
		root.flush();
		expect(shown()).toBe("B");
		bound("c");
		root.flush();
		expect(shown()).toBe("C");
	});

	it("is used by the keyboard, past what cannot be chosen", () => {
		const { shown, key, on, options } = show(
			html`<div><select><option value="" hidden selected>Choose</option><optgroup label="G"><option>Apple</option><option disabled>Lemon</option><option>Banana</option></optgroup><option>Blueberry</option></select></div>`,
		);
		expect(shown()).toBe("Choose");
		key("ArrowDown");
		expect(options()).toEqual(["Apple", "Lemon", "Banana", "Blueberry"]);
		key("ArrowDown");
		expect(on()).toBe("Apple");
		key("ArrowDown");
		expect(on()).toBe("Banana");
		key("End");
		key("ArrowDown");
		expect(on()).toBe("Blueberry");
		key("Home");
		key("Escape");
		expect([shown(), options()]).toEqual(["Choose", []]);
		key("ArrowUp");
		key("End");
		key("Enter");
		expect(shown()).toBe("Blueberry");
	});

	it("finds a choice by its first letters", () => {
		const { shown, key } = show(
			html`<div><select><option>Apple</option><option>Banana</option><option>Blueberry</option></select></div>`,
		);
		key("b");
		expect(shown()).toBe("Banana");
		key("l");
		expect(shown()).toBe("Blueberry");
	});

	it("does not open while disabled", () => {
		const { open, options, key, said } = show(
			html`<div><select disabled><option>One</option></select></div>`,
		);
		open();
		key("ArrowDown");
		expect(options()).toEqual([]);
		expect(said().disabled).toBe(true);
	});

	it("closes with what holds it", () => {
		const there = signal(true);
		const { open, options, root } = show(
			html`<div>${() => (there() ? html`<select><option>One</option></select>` : null)}</div>`,
		);
		open();
		expect(options()).toEqual(["One"]);
		there(false);
		root.flush();
		expect(options()).toEqual([]);
	});

	it("is refused with several choices at once", () => {
		expect(() =>
			show(html`<div><select multiple><option>One</option></select></div>`),
		).toThrow(/select multiple/);
	});
});
