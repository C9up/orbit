import { html, signal } from "@c9up/aurora/core";
import { describe, expect, it } from "vitest";
import { mount, useHost } from "../../src/index.js";
import { FakeHost } from "./fakeHost.js";

const viewport = { width: 400, height: 800 };

class DesktopHost extends FakeHost {
	readonly semantics = true;
}

function show(template: Parameters<typeof mount>[0]) {
	const host = new DesktopHost();
	useHost(host);
	const root = mount(template, { viewport });
	const boxes = () =>
		[...host.nodes].filter(([, node]) => {
			const said = node.props.semantics;
			return typeof said === "object" && said !== null && "checked" in said;
		});
	return {
		host,
		root,
		checked: () => {
			root.flush();
			return boxes().map(([, node]) =>
				Reflect.get(Object(node.props.semantics), "checked"),
			);
		},
		press: (index: number) =>
			host.handler?.(boxes()[index]?.[0] ?? -1, "topPress", 0, 0, ""),
	};
}

describe("a checkbox", () => {
	it("turns when pressed, says so, and follows what is bound", () => {
		const on = signal(false);
		const heard: boolean[] = [];
		const { host, press, checked } = show(
			html`<div><input type="checkbox" .checked=${on} @change=${(e: { target: { checked: boolean } }) => heard.push(e.target.checked)} /></div>`,
		);
		expect(host.all("OrbitTextInput")).toEqual([]);
		press(0);
		expect(checked()).toEqual(["true"]);
		press(0);
		expect(heard).toEqual([true, false]);
		on(true);
		expect(checked()).toEqual(["true"]);
	});

	it("starts checked as written, and does not turn when disabled", () => {
		const { press, checked } = show(
			html`<div><input type="checkbox" checked disabled /><input type="checkbox" ?checked=${false} .indeterminate=${true} /></div>`,
		);
		press(0);
		expect(checked()).toEqual(["true", "mixed"]);
		press(1);
		expect(checked()).toEqual(["true", "true"]);
	});

	it("is turned by its label, around it or naming it", () => {
		const { host, checked } = show(
			html`<div><label><input type="checkbox" /> Around</label><label for="b">Naming</label><input id="b" type="checkbox" /></div>`,
		);
		const labels = [...host.nodes].filter(
			([, node]) =>
				node.props.gestures === 1 &&
				!Reflect.has(Object(node.props.semantics), "checked"),
		);
		expect(labels).toHaveLength(2);
		for (const [tag] of labels) host.handler?.(tag, "topPress", 0, 0, "");
		expect(checked()).toEqual(["true", "true"]);
		// Read by a screen reader with the words around it.
		const said = [...host.nodes.values()].map((n) => Object(n.props.semantics));
		const around = said.find(
			(semantics) => semantics.for !== "b" && semantics.for,
		);
		expect(said.some(({ id }) => id === around?.for)).toBe(true);
	});
});

describe("radio buttons", () => {
	it("hold one choice for a name", () => {
		const { press, checked } = show(
			html`<div><input type="radio" name="a" checked /><input type="radio" name="a" /><input type="radio" name="b" checked /></div>`,
		);
		press(1);
		press(1);
		expect(checked()).toEqual(["false", "true", "true"]);
	});
});

describe("fields and drawings among words", () => {
	it("make a box of the text element that holds them", () => {
		const icon = html`<svg viewBox="0 0 8 8" class="size-4"><path d="M0 0h8" /></svg>`;
		const { host } = show(
			html`<div>
				<span class="size-4"><input type="checkbox" /></span>
				<p><span>${icon}</span> Saved</p>
				<p>Only <b>words</b></p>
			</div>`,
		);
		expect(host.all("OrbitVector").length).toBeGreaterThan(0);
		const line = [...host.nodes.values()].find(
			(node) => node.props.flexWrap === "wrap" && node.children.length === 2,
		);
		expect(line?.props).toMatchObject({ flexDirection: "row" });
		expect(host.text(line?.children[1] ?? -1).trim()).toBe("Saved");
		expect(
			host.all("RCTText").some(([tag]) => host.text(tag) === "Only words"),
		).toBe(true);
	});

	it("lays the words of an inline-flex out as a flex container does", () => {
		const { host } = show(
			html`<div class="flex"><span class="inline-flex items-center justify-center h-10">New</span></div>`,
		);
		const badge = [...host.nodes.values()].find((n) => n.props.height === 40);
		expect(badge).toMatchObject({
			viewName: "RCTView",
			props: { justifyContent: "center", alignItems: "center" },
		});
	});
});
