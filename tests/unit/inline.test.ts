import { html } from "@c9up/aurora/core";
import { afterEach, describe, expect, it } from "vitest";
import { mount, useHost, useStyles } from "../../src/index.js";
import { FakeHost } from "./fakeHost.js";

class DesktopHost extends FakeHost {
	readonly semantics = true;
	readonly states = true;
	cursor(): void {}
}

const hovered = {
	class: "warm",
	when: [{ state: "hover" }],
	specificity: 20,
	declarations: [["color", "#ff0000ff"]],
};
const under = {
	class: "under",
	specificity: 10,
	declarations: [["text-decoration-line", "underline"]],
};
const table = (...rules: object[]) => ({
	version: 1,
	properties: {},
	rules,
	inert: ["plain"],
});

afterEach(() => useStyles(table()));

function show(template: Parameters<typeof mount>[0], host = new DesktopHost()) {
	useHost(host);
	const root = mount(template, { viewport: { width: 400, height: 800 } });
	const send = (tag: number, type: string, data = "") => {
		host.handler?.(tag, type, 0, 0, data);
		root.flush();
	};
	return { host, send, runs: () => host.all("RCTVirtualText") };
}

describe("an element inside a text, on a desktop", () => {
	it("is pressed and hovered by itself", () => {
		useStyles(table(hovered, under));
		let pressed = 0;
		const { runs, send } = show(
			html`<p>See <a href="/doc" class="warm under" @click=${() => {
				pressed += 1;
			}}>the <b>docs</b></a></p>`,
		);
		const [[tag, link] = [0, null], [, bold] = [0, null]] = runs();
		expect(link?.props.semantics).toMatchObject({ role: "link", press: true });
		expect(link?.props.textDecoration).toBe("underline");
		expect(bold?.props.semantics).toBeUndefined();
		const color = link?.props.color;
		send(tag, "topHover", "moved");
		expect(link?.props.color).not.toBe(color);
		send(tag, "topPress", "{}");
		expect(pressed).toBe(1);
	});

	it("is told to the host when only its style asks", () => {
		useStyles(table(hovered));
		const { runs } = show(
			html`<p><span class="warm">a</span> <span class="plain">b</span></p>`,
		);
		expect(runs().map(([, run]) => run.props.semantics)).toEqual([
			{},
			undefined,
		]);
	});

	it("stays in its sentence when it is a link in a block", () => {
		const inBlock = html`<div>See <a href="/a">this</a> first</div>`;
		expect(show(inBlock).host.all("RCTText")).toHaveLength(1);
		const alone = html`<div><a href="/a">one</a> <a href="/b">two</a></div>`;
		expect(show(alone).host.all("RCTText")).toHaveLength(2);
		// A phone presses views, not words.
		expect(show(inBlock, new FakeHost() as DesktopHost).runs()).toEqual([]);
	});

	it("has the look HTML gives its element", () => {
		const { host } = show(
			html`<p>Was <s>12</s>, is <u>9</u>, press <kbd>Ctrl</kbd></p>`,
		);
		expect(
			host.all("RCTVirtualText").map(([, run]) => run.props),
		).toMatchObject([
			{ textDecoration: "line-through" },
			{ textDecoration: "underline" },
			{ fontFamily: "monospace" },
		]);
	});

	it("keeps the space between two elements, not the one between blocks", () => {
		const { host } = show(
			html`<div><p><s>12</s> <u>9</u></p> <p><b>a</b>
				<i>b</i></p></div>`,
		);
		const texts = host.all("RCTText").map(([tag]) => host.text(tag));
		expect(texts).toEqual(["12 9", "a b"]);
	});

	it("breaks its lines at a br", () => {
		const { host } = show(
			html`<div><p>One <br> two<br/><b>three<br>four</b><br></p><div>a<br>b</div><div><i></i><br><i></i></div><div class="flex">x<br>y</div></div>`,
		);
		const texts = host.all("RCTText").map(([tag]) => host.text(tag));
		expect(texts).toContain("One\ntwo\nthree\nfour");
		expect(texts).toContain("a\nb");
		const alone = show(html`<div><div>a</div><br><div>b</div></div>`).host;
		expect(alone.all("RCTText").map(([tag]) => alone.text(tag))).toEqual(
			expect.arrayContaining(["a", "\u200b", "b"]),
		);
	});

	it("is a shape of its own when there are no words at all", () => {
		const { host } = show(
			html`<div><button><span class="warm"></span></button><span><span class="warm"></span></span></div>`,
		);
		expect(host.all("RCTVirtualText")).toHaveLength(0);
		expect(host.all("RCTText")).toHaveLength(2);
		// In a sentence it stays a run of it.
		const said = show(html`<p>a <span class="warm"></span> b</p>`).host;
		expect(said.all("RCTVirtualText")).toHaveLength(1);
	});

	it("is no part of the sentence once out of the flow", () => {
		const { host } = show(
			html`<div>One <span class="sr-only">unseen</span>two</div>`,
		);
		const texts = host.all("RCTText").map(([tag]) => host.text(tag));
		expect(texts).toEqual(["unseen", "One two"]);
	});

	it("tells which way a toolbar goes", () => {
		const { host } = show(
			html`<div><div role="toolbar" aria-orientation="vertical"></div><div role="toolbar" aria-orientation="horizontal"></div></div>`,
		);
		const said = host.all("RCTView").map(([, node]) => node.props.semantics);
		expect(said).toContainEqual({ role: "toolbar", vertical: true });
		expect(said).toContainEqual({ role: "toolbar" });
	});
});
