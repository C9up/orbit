import { html, signal } from "@c9up/aurora/core";
import { beforeEach, describe, expect, it } from "vitest";
import { mount, useHost, useStyles } from "../../src/index.js";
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
	readonly hover = true;

	over(tag: number): void {
		this.handler?.(tag, "topHover", 0, 0, "");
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
