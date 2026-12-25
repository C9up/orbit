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

describe("the words a slot gives", () => {
	it("go on with the line they are in, listed or in a template", () => {
		const words = ["a ", html`<mark>b</mark>`, " c"];
		const { host } = show(html`<div>${words}${html`<b>, d</b>`}</div>`);
		const texts = host.all("RCTText");
		expect(texts).toHaveLength(1);
		expect(host.text(texts[0]?.[0] ?? 0)).toBe("a b c, d");
	});

	it("take their own line with a class that says so", () => {
		useStyles(
			table({ ...under, class: "block", declarations: [["display", "block"]] }),
		);
		const line = (text: string) =>
			html`<span class=${() => "block"}>${text}</span>`;
		const { host } = show(html`<div>${line("a")}${line("b")}</div>`);
		expect(host.all("RCTText").map(([tag]) => host.text(tag))).toEqual([
			"a",
			"b",
		]);
	});

	it("have the room their padding asks for, in a box of their own", () => {
		useStyles(
			table({
				...under,
				class: "roomy",
				declarations: [["padding-inline", "8px"]],
			}),
		);
		const { host } = show(
			html`<div><p class=${() => "roomy"}>${() => [html`<b>a</b>`, " c"]}</p><p>b</p></div>`,
		);
		const texts = host.all("RCTText");
		// All its words in one text, whatever gives them.
		expect(texts.map(([tag]) => host.text(tag))).toEqual(["a c", "b"]);
		for (const [, text] of texts)
			expect(text.props.paddingHorizontal).toBeUndefined();
		const padded = host
			.all("RCTView")
			.filter(([, view]) => view.props.paddingHorizontal === 8);
		expect(padded.map(([, view]) => view.children)).toEqual([[texts[0]?.[0]]]);
	});

	it("are told monospaced, coloured behind, and sized by their digits", () => {
		useStyles(
			table(
				{
					...under,
					class: "mono",
					declarations: [["font-family", "Menlo, monospace"]],
				},
				{
					...under,
					class: "ink",
					declarations: [["background-color", "#ff0000ff"]],
				},
				{
					...under,
					class: "wide",
					declarations: [["width", "calc(2ch + 16px)"]],
				},
			),
		);
		const { host, runs } = show(
			html`<div class="mono wide">a <mark class="ink">b</mark></div>`,
		);
		expect(host.all("RCTText")[0]?.[1].props.mono).toBe(true);
		expect(runs()[0]?.[1].props).toMatchObject({ semantics: {} });
		const wide = host.all("RCTView").map(([, view]) => view.props.width);
		expect(wide).toContainEqual(2 * 0.61 * 16 + 16);
	});
});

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

	it("wraps in a flex row that lacks room", () => {
		useStyles(
			table({
				class: "flex",
				specificity: 10,
				declarations: [["display", "flex"]],
			}),
		);
		const { host } = show(html`<div class="flex"><i></i>some words</div>`);
		const [words] = host.all("RCTText").slice(-1);
		expect(host.text(words?.[0] ?? 0)).toBe("some words");
		expect(words?.[1].props.flexShrink).toBe(1);
	});

	it("leaves what a `display: contents` holds to the box around it", () => {
		const press = () => {};
		const { host } = show(
			html`<main><div class="contents"><h1>a</h1><p>b</p></div><div class="contents" @click=${press}><p>c</p></div></main>`,
		);
		const names = (tag: number) =>
			host.nodes
				.get(tag)
				?.children.map((child) => host.nodes.get(child)?.viewName);
		const main = host
			.all("RCTView")
			.find(([, node]) => node.children.length === 3);
		expect(names(main?.[0] ?? 0)).toEqual(["RCTText", "RCTText", "RCTView"]);
	});

	it("tells a desktop alone its z-index", () => {
		useStyles(
			table({
				class: "z-10",
				specificity: 10,
				declarations: [["z-index", "10"]],
			}),
		);
		const stacks = (host: FakeHost) => {
			show(html`<div><div class="z-10"></div></div>`, host as DesktopHost);
			return [...host.nodes.values()].map(({ props }) => props.stack);
		};
		expect(stacks(new DesktopHost())).toContainEqual({ z: 10 });
		expect(stacks(new FakeHost()).some(Boolean)).toBe(false);
	});
});
