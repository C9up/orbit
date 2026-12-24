import { html, signal } from "@c9up/aurora/core";
import { beforeEach, describe, expect, it } from "vitest";
import { type MenuPress, mount, useHost, useStyles } from "../../src/index.js";
import { FakeHost } from "./fakeHost.js";

const HOVER = { state: "hover" };
/** `@media (hover: hover)`, and any other query orbit does not know. */
const MEDIA = { state: "media" };
const RED = 0xffff0000 | 0;
const BLUE = 0xff0000ff | 0;

const rule = (name: string, color: string, when: unknown[]) => ({
	class: name,
	when,
	specificity: 20,
	declarations: [["background-color", color]],
});

class DesktopHost extends FakeHost {
	readonly states = true;
	readonly cursors: string[] = [];

	cursor(name: string): void {
		this.cursors.push(name);
	}

	/** The mouse is over `tag`; `moved` unless the view slid under it. */
	over(tag: number, moved = true): void {
		this.handler?.(tag, "topHover", 0, 0, moved ? "moved" : "");
	}
}

function show<H extends FakeHost>(
	template: Parameters<typeof mount>[0],
	host: H,
) {
	useHost(host);
	const root = mount(template, { viewport: { width: 400, height: 800 } });
	const views = host.all("RCTView").map(([tag]) => tag);
	const color = (tag: number | undefined) => {
		root.flush();
		const value = host.nodes.get(tag ?? 0)?.props.backgroundColor;
		return typeof value === "number" ? value | 0 : (value ?? null);
	};
	/** The view whose `width` prop is `width`: how the tests find theirs. */
	const at = (width: number) =>
		views.find((tag) => host.nodes.get(tag)?.props.width === width) ?? 0;
	return { host, root, color, at };
}

beforeEach(() => {
	useStyles({
		version: 1,
		properties: {},
		inert: ["group"],
		rules: [
			...[10, 20, 30].map((width) => ({
				class: `w-${width}`,
				specificity: 10,
				declarations: [["width", `${width}px`]],
			})),
			{
				class: "bg-blue",
				specificity: 10,
				declarations: [["background-color", "#0000ffff"]],
			},
			rule("hover:bg-red", "#ff0000ff", [HOVER, MEDIA]),
			rule("motion-reduce:hover:bg-red", "#ff0000ff", [MEDIA, HOVER, MEDIA]),
			rule("active:bg-red", "#ff0000ff", [{ state: "active" }]),
			rule("focus:bg-red", "#ff0000ff", [{ state: "focus" }]),
			rule("focus-visible:bg-blue", "#0000ffff", [{ state: "focus-visible" }]),
			rule("focus-within:bg-red", "#ff0000ff", [{ state: "focus-within" }]),
			...["pointer", "wait"].map((shape) => ({
				class: `cursor-${shape}`,
				specificity: 10,
				declarations: [["cursor", shape]],
			})),
			rule("print:bg-red", "#ff0000ff", [MEDIA]),
			rule("group-hover:bg-red", "#ff0000ff", [
				{ ancestor: { classes: ["group"], when: [HOVER] } },
				MEDIA,
			]),
		],
	});
});

describe("hover:", () => {
	it("holds while the mouse is over the element or something in it", () => {
		const { host, color, at } = show(
			html`<div>
				<div class="w-10 bg-blue hover:bg-red"><div class="w-20"></div></div>
				<div class="w-30 bg-blue hover:bg-red"></div>
			</div>`,
			new DesktopHost(),
		);
		expect(color(at(10))).toBe(BLUE);
		host.over(at(20));
		expect(color(at(10))).toBe(RED);
		// Alike, and styled apart: the style they share is not the hovered one.
		expect(color(at(30))).toBe(BLUE);
		host.over(at(30));
		expect([color(at(10)), color(at(30))]).toEqual([BLUE, RED]);
		host.over(0);
		expect(color(at(30))).toBe(BLUE);
	});

	it("reaches what a hovered group holds", () => {
		const { host, color, at } = show(
			html`<div><div class="group w-10"><div class="w-20 group-hover:bg-red"></div></div></div>`,
			new DesktopHost(),
		);
		expect(color(at(20))).toBeNull();
		host.over(at(10));
		expect(color(at(20))).toBe(RED);
		host.over(0);
		expect(color(at(20))).toBeNull();
	});

	it("applies to a class added under a mouse that has not moved", () => {
		const live = signal(false);
		const { host, color, at } = show(
			html`<div><div class=${() => `w-10 ${live() ? "hover:bg-red" : ""}`}></div></div>`,
			new DesktopHost(),
		);
		host.over(at(10));
		live(true);
		expect(color(at(10))).toBe(RED);
	});

	it("leaves the media queries orbit does not know unmet", () => {
		const { host, color, at } = show(
			html`<div>
				<div class="w-10 motion-reduce:hover:bg-red"></div>
				<div class="w-20 print:bg-red"></div>
			</div>`,
			new DesktopHost(),
		);
		host.over(at(10));
		expect(color(at(10))).toBeNull();
		host.over(at(20));
		expect(color(at(20))).toBeNull();
	});

	it("never holds on a touch screen", () => {
		const { host, color, at } = show(
			html`<div><div class="w-10 bg-blue hover:bg-red"></div></div>`,
			new FakeHost(),
		);
		host.handler?.(at(10), "topHover", 0, 0, "");
		expect(color(at(10))).toBe(BLUE);
	});
});

describe("focus: and active:", () => {
	it("hold for what has the keyboard and what is held down", () => {
		const heard: string[] = [];
		const hear = (event: { type: string }) => heard.push(event.type);
		const { host, color, at } = show(
			html`<div>
				<div class="w-10 focus-within:bg-red active:bg-red">
					<div class="w-20 focus:bg-red focus-visible:bg-blue" @focus=${hear} @blur=${hear}></div>
				</div>
				<div class="w-30"></div>
			</div>`,
			new DesktopHost(),
		);
		const send = (type: string, tag: number, data = "") =>
			host.handler?.(tag, type, 0, 0, data);
		send("topFocused", at(20));
		expect([color(at(10)), color(at(20))]).toEqual([RED, RED]);
		// The keyboard was used since: the same focus, now shown.
		send("topFocused", at(20), "visible");
		expect(color(at(20))).toBe(BLUE);
		send("topFocused", at(30));
		expect([color(at(10)), color(at(20))]).toEqual([null, null]);
		expect(heard).toEqual(["focus", "blur"]);
		send("topActive", at(20));
		expect(color(at(10))).toBe(RED);
		send("topActive", 0);
		expect(color(at(10))).toBeNull();
	});
});

describe("cursor-*", () => {
	it("is the nearest one around the mouse, as it changes", () => {
		const busy = signal(false);
		const { host, at } = show(
			html`<div>
				<div class=${() => `w-10 ${busy() ? "cursor-wait" : "cursor-pointer"}`}><div class="w-20"></div></div>
				<div class="w-30"></div>
			</div>`,
			new DesktopHost(),
		);
		host.over(at(20));
		busy(true);
		host.over(at(30));
		expect(host.cursors).toEqual(["pointer", "wait", ""]);
	});

	it("tells an element when the mouse comes and goes, not its insides", () => {
		const told: string[] = [];
		const on = (name: string) => () => void told.push(name);
		const { host, at } = show(
			html`<div class="w-10" @mouseenter=${on("in a")} @mouseleave=${on("out a")}>
				<div class="w-20" @mouseenter=${on("in b")} @mouseleave=${on("out b")}></div>
				<div class="w-30"></div>
			</div>`,
			new DesktopHost(),
		);
		host.over(at(20));
		host.over(at(20));
		host.over(at(30));
		host.over(0);
		expect(told).toEqual(["in a", "in b", "out b", "out a"]);
	});

	it("says whether it is the mouse that moved, or the element", () => {
		const moved: boolean[] = [];
		const { host, at } = show(
			html`<div><div class="w-10" @mouseenter=${(event: { moved: boolean }) => void moved.push(event.moved)}></div></div>`,
			new DesktopHost(),
		);
		host.over(at(10));
		host.over(0);
		host.over(at(10), false);
		expect(moved).toEqual([true, false]);
	});
});

describe("@contextmenu", () => {
	it("is heard from what was pressed up, with its place in the window", () => {
		const heard: string[] = [];
		const on =
			(name: string, stops = false) =>
			(event: MenuPress) => {
				event.preventDefault();
				if (stops) event.stopPropagation();
				heard.push(`${name} ${event.clientX},${event.clientY}`);
			};
		const { host, at } = show(
			html`<div @contextmenu=${on("page")}>
				<div class="w-10" @contextmenu=${on("row")}><div class="w-20"></div></div>
				<div class="w-30" @contextmenu=${on("own", true)}></div>
			</div>`,
			new DesktopHost(),
		);
		host.handler?.(at(20), "topContextMenu", 5, 6, "");
		host.handler?.(at(30), "topContextMenu", 7, 8, "");
		host.handler?.(0, "topContextMenu", 1, 1, "");
		expect(heard).toEqual(["row 5,6", "page 5,6", "own 7,8"]);
	});
});

describe("a size of the window less a length", () => {
	it("is that of a fixed element, and gives way to a later one", () => {
		const rule = (name: string, ...declarations: [string, string][]) => ({
			class: name,
			specificity: 10,
			declarations,
		});
		useStyles({
			version: 1,
			properties: {},
			inert: [],
			rules: [
				rule("less", ["max-width", "calc(100% - 32px)"]),
				rule("fixed", ["position", "fixed"]),
				rule("small", ["max-width", "100px"]),
			],
		});
		const of = (className: string) => {
			const { host } = show(
				html`<div class=${className}></div>`,
				new DesktopHost(),
			);
			return host.all("RCTView").at(-1)?.[1].props.maxWidth;
		};
		expect(of("less fixed")).toBe(400 - 32);
		expect(of("less fixed small")).toBe(100);
		expect(of("less")).toBeUndefined();
	});
});

describe("translate and fit-content", () => {
	it("reach the host, and leave with their classes", () => {
		const rules = [
			["over", "translate", "calc(100% - 2px) -50%"],
			["none", "translate", "0px 0px"],
			["fit", "width", "fit-content"],
		].map(([name, property, value]) => ({
			class: name,
			specificity: 10,
			declarations: [[property, value]],
		}));
		useStyles({ version: 1, properties: {}, inert: [], rules });
		const classes = signal("over fit");
		const { host, root } = show(
			html`<div class=${classes}></div>`,
			new DesktopHost(),
		);
		const props = () => {
			root.flush();
			return host
				.all("RCTView")
				.map(([, node]) => node.props)
				.find((p) => "shiftXPercent" in p || p.width === "fit-content");
		};
		expect(props()).toMatchObject({
			shiftX: -2,
			shiftXPercent: 100,
			shiftYPercent: -50,
			width: "fit-content",
		});
		classes("none fit");
		const after = props();
		expect(after?.shiftX ?? null).toBeNull();
		expect(after?.shiftXPercent ?? null).toBeNull();
	});
});
