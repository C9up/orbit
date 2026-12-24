import { each, html, signal } from "@c9up/aurora/core";
import { afterEach, describe, expect, it } from "vitest";
import { mount, useHost, useStyles } from "../../src/index.js";
import { FakeHost } from "./fakeHost.js";

const rule = (name: string, position: string, of?: string) => ({
	class: name,
	when: [of === undefined ? { position } : { position, of }],
	specificity: 20,
	declarations: [["opacity", "0.5"]],
});

const table = (...rules: object[]) => ({
	version: 1,
	properties: {},
	rules,
	inert: ["row"],
});

afterEach(() => useStyles(table()));

function dimmed(host: FakeHost): boolean[] {
	return host
		.all("RCTView")
		.filter(([, node]) => node.props.height === 10)
		.map(([, node]) => node.props.opacity === 0.5);
}

const tall = {
	class: "row",
	specificity: 10,
	declarations: [["height", "10px"]],
};

describe("a style that asks where an element stands", () => {
	it("follows as its siblings come and go, text aside", () => {
		useStyles(
			table(tall, rule("end", "last-child"), rule("start", "first-child")),
		);
		const host = new FakeHost();
		useHost(host);
		const rows = signal(["a", "b"]);
		const root = mount(
			html`<div>text ${() => rows().map(() => html`<div class="row end"></div>`)} text</div>`,
			{ viewport: { width: 400, height: 800 } },
		);
		expect(dimmed(host)).toEqual([false, true]);
		rows(["a", "b", "c"]);
		root.flush();
		expect(dimmed(host)).toEqual([false, false, true]);
		rows(["a"]);
		root.flush();
		expect(dimmed(host)).toEqual([true]);
	});

	it.each([
		["odd", [true, false, true, false]],
		["2n", [false, true, false, true]],
		["3", [false, false, true, false]],
		["-n+2", [true, true, false, false]],
		["n + 3", [false, false, true, true]],
	])("reads nth-child(%s)", (of, expected) => {
		useStyles(table(tall, rule("nth", "nth-child", of)));
		const host = new FakeHost();
		useHost(host);
		mount(
			html`<div>${[1, 2, 3, 4].map(() => html`<div class="row nth"></div>`)}</div>`,
			{ viewport: { width: 400, height: 800 } },
		);
		expect(dimmed(host)).toEqual(expected);
	});

	it("counts the rows a lazy list has not built", async () => {
		useStyles(
			table(tall, rule("end", "last-child"), rule("even", "nth-child", "2n"), {
				class: "scroll",
				specificity: 10,
				declarations: [["overflow-y", "auto"]],
			}),
		);
		const host = new FakeHost();
		useHost(host);
		const ids = Array.from({ length: 500 }, (_, id) => id);
		mount(
			html`<div class="scroll">${each(
				() => ids,
				(id) => id,
				() => html`<div class="row end"></div>`,
				{ lazy: { estimate: 10, overscan: 50 } },
			)}</div>`,
			{ viewport: { width: 400, height: 100 } },
		);
		for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 0));
		const built = dimmed(host);
		expect(built.length).toBeLessThan(200);
		expect(built).not.toContain(true);
	});
});
