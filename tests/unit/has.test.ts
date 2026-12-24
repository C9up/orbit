import { each, html, signal, type TemplateResult } from "@c9up/aurora/core";
import { afterEach, describe, expect, it } from "vitest";
import { mount, useHost, useStyles } from "../../src/index.js";
import { FakeHost } from "./fakeHost.js";

const table = (...rules: object[]) => ({
	version: 1,
	properties: {},
	rules,
	inert: ["group", "x"],
});
/** `box` is 10 high, and half seen where it holds `selector`. */
const boxes = (selector: string) =>
	table(
		{ class: "box", specificity: 10, declarations: [["height", "10px"]] },
		{
			class: "box",
			when: [{ has: selector }],
			specificity: 20,
			declarations: [["opacity", "0.5"]],
		},
	);

afterEach(() => useStyles(table()));

function show(template: TemplateResult) {
	const host = new FakeHost();
	useHost(host);
	const root = mount(template, { viewport: { width: 400, height: 800 } });
	const dimmed = () => {
		root.flush();
		return host
			.all("RCTView")
			.filter(([, node]) => node.props.height === 10)
			.map(([, node]) => node.props.opacity === 0.5);
	};
	return { root, dimmed };
}

describe(":has()", () => {
	it("follows as what it holds comes, goes and changes", () => {
		useStyles(boxes(":is([data-slot=x][aria-invalid=true])"));
		const shown = signal(false);
		const invalid = signal("true");
		const { dimmed } = show(
			html`<div class="box"><div><div>${() =>
				shown()
					? html`<div data-slot="x" aria-invalid=${() => invalid()}></div>`
					: null}</div></div></div>`,
		);
		expect(dimmed()).toEqual([false]);
		shown(true);
		expect(dimmed()).toEqual([true]);
		invalid("false");
		expect(dimmed()).toEqual([false]);
		invalid("true");
		expect(dimmed()).toEqual([true]);
		shown(false);
		expect(dimmed()).toEqual([false]);
	});

	it.each([
		["> a,  > button", true],
		["> [data-slot=x]", false],
		["button [data-slot=x]", true],
		["> button > [data-slot=x]", true],
		["> div [data-slot=x]", false],
		["button:first-child", true],
		["button:last-child", false],
		["button:not([disabled])", true],
		["button:not(:hover)", true],
		["button:not(:unheard)", false],
		[":where([data-slot^='x'])", true],
		[".x", true],
		["button + .x", true],
		[".x + button", false],
		["button ~ .x", true],
		["~ [data-slot=after]", true],
		["~ [data-slot=before]", false],
		["+ [data-slot=after]", true],
		["*", true],
		["!", false],
	])("%s: %s", (selector, expected) => {
		useStyles(boxes(selector));
		const { dimmed } = show(
			html`<div><p data-slot="before">a</p><div class="box"><button><span data-slot="x">b</span></button><div class="x"></div></div><p data-slot="after">c</p></div>`,
		);
		expect(dimmed()).toEqual([expected]);
	});

	it("is read of a group, and each of a list on its own", () => {
		useStyles(
			table({
				class: "box",
				when: [
					{ ancestor: { classes: ["group"], when: [{ has: "> [data-on]" }] } },
				],
				specificity: 20,
				declarations: [["opacity", "0.5"]],
			}),
		);
		const rows = signal([1, 2, 3]);
		const on = signal(2);
		const { dimmed } = show(
			html`<div>${each(
				() => rows(),
				(row) => row,
				(row) =>
					html`<div class="group"><div style="height: 10px" class="box"></div><div data-on=${() => (on() === row() ? "" : null)}></div></div>`,
			)}</div>`,
		);
		expect(dimmed()).toEqual([false, true, false]);
		on(3);
		expect(dimmed()).toEqual([false, false, true]);
		rows([1, 3]);
		expect(dimmed()).toEqual([false, true]);
	});

	it("sends nothing of a style it takes back before the first commit", () => {
		useStyles(
			table(
				{ class: "box", specificity: 10, declarations: [["padding", "10px"]] },
				{
					class: "box",
					when: [{ has: "> p" }],
					specificity: 20,
					declarations: [["padding-left", "6px"]],
				},
				{
					class: "box",
					when: [{ has: "> p" }],
					specificity: 30,
					declarations: [["padding", "6px"]],
				},
			),
		);
		const host = new FakeHost();
		useHost(host);
		mount(html`<div class="box"><p>a</p></div>`, {
			viewport: { width: 400, height: 800 },
		});
		for (const [, node] of host.nodes)
			expect(Object.values(node.props)).not.toContain(null);
	});
});
