/**
 * `style=${{ … }}` on native views: a motion property never commits, a drawn
 * or laid out one patches its node alone, and none of them builds a node.
 */
import { html, signal } from "@c9up/aurora/core";
import { describe, expect, it } from "vitest";
import { colorToArgb, MotionValue, mount, useHost } from "../../src/index.js";
import { FakeHost } from "./fakeHost.js";

const viewport = { width: 400, height: 800 };

function setup(): FakeHost {
	const host = new FakeHost();
	useHost(host);
	return host;
}

/** The only node whose props hold `key`. */
function holding(host: FakeHost, key: string) {
	const found = [...host.nodes].filter(([, n]) => key in n.props);
	expect(found).toHaveLength(1);
	const [entry] = found;
	if (entry === undefined) throw new Error(`no ${key}`);
	return { tag: entry[0], props: entry[1].props };
}

/** What moves `view`'s property `prop` (0 opacity, 2 translateY…). */
function bound(host: FakeHost, view: number, prop: number): unknown {
	return host.motion.find(
		([name, v, p]) => name === "bind" && v === view && p === prop,
	)?.[3];
}

describe("a style object", () => {
	it("sets a motion property from a signal without a commit", async () => {
		const host = setup();
		const opacity = signal(1);
		mount(
			html`<div><div style=${{ opacity, height: 64 }}><p>title</p></div></div>`,
			{ viewport },
		);
		const { tag } = holding(host, "height");
		const value = bound(host, tag, 0);
		expect(value).toBeTypeOf("number");
		const batches = host.batches.length;
		opacity(0.4);
		await Promise.resolve();
		expect(host.motion.at(-1)).toEqual(["set", value, 0.4]);
		expect(host.batches).toHaveLength(batches);
	});

	it("patches the props of its node alone for the others", async () => {
		const host = setup();
		const color = signal("#ffffff");
		const height = signal<number | null>(64);
		mount(
			html`<div><div class="p-4" style=${{ backgroundColor: color, height }}><p>title</p></div></div>`,
			{ viewport },
		);
		const { tag, props } = holding(host, "height");
		expect(props).toMatchObject({
			padding: 16,
			height: 64,
			backgroundColor: colorToArgb("#ffffff"),
		});
		color("#ff0000");
		await Promise.resolve();
		expect(host.batches.at(-1)).toEqual([
			["u", tag, { backgroundColor: colorToArgb("#ff0000") }],
		]);
		height(100);
		await Promise.resolve();
		expect(host.batches.at(-1)).toEqual([["u", tag, { height: 100 }]]);
		height(null);
		await Promise.resolve();
		expect(host.batches.at(-1)).toEqual([["u", tag, { height: null }]]);
	});

	it("goes over the classes, a shorthand over their sides", () => {
		const host = setup();
		mount(
			html`<div><div class="px-4 h-2" style=${{ padding: 3, height: 9 }}></div></div>`,
			{ viewport },
		);
		const { props } = holding(host, "height");
		expect(props).toMatchObject({ padding: 3, height: 9 });
		expect(props).not.toHaveProperty("paddingHorizontal");
	});

	it("writes the MotionDemo header: the scroll drives it on the UI thread", () => {
		const host = setup();
		const y = new MotionValue(0);
		const opacity = y.interpolate([0, 200], [1, 0.2]);
		const translateY = y.interpolate([0, 200], [0, -12]);
		mount(
			html`<div class="flex flex-col flex-1">
				<div style=${{ opacity, translateY, height: 80 }}><h1>Title</h1></div>
				<div class="flex-1 overflow-y-auto" scroll-y=${y}><p>row</p></div>
			</div>`,
			{ viewport },
		);
		const { tag } = holding(host, "height");
		expect(bound(host, tag, 0)).toBe(opacity.tag);
		expect(bound(host, tag, 2)).toBe(translateY.tag);
		const [scroll] = host.all("RCTScrollView");
		expect(host.motion).toContainEqual(["bindScroll", scroll?.[0], y.tag]);
	});

	it("binds a text too, and takes constants", () => {
		const host = setup();
		mount(
			html`<div><p style=${{ translateX: 5, visible: false }}>a</p></div>`,
			{
				viewport,
			},
		);
		const [text] = host.all("RCTText");
		const tag = text?.[0] ?? 0;
		for (const [prop, value] of [
			[1, 5],
			[4, 0],
		] as const) {
			expect(host.motion).toContainEqual([
				"set",
				bound(host, tag, prop),
				value,
			]);
		}
	});

	it("frees its motion values with the element", async () => {
		const host = setup();
		const open = signal(true);
		mount(
			html`<div>${() => (open() ? html`<div style=${{ scale: 2, height: 7 }}></div>` : null)}</div>`,
			{ viewport },
		);
		const value = bound(host, holding(host, "height").tag, 3);
		open(false);
		await Promise.resolve();
		expect(host.motion).toContainEqual(["dispose", value]);
	});

	it("gives a null opacity back to the classes", () => {
		const host = setup();
		const opacity = signal<number | null>(1);
		mount(
			html`<div><div class="opacity-50 h-2" style=${{ opacity }}></div></div>`,
			{ viewport },
		);
		const { tag, props } = holding(host, "opacity");
		opacity(null);
		expect(host.motion.at(-1)).toEqual([
			"set",
			bound(host, tag, 0),
			props.opacity,
		]);
	});

	it("refuses what aurora refuses", () => {
		setup();
		expect(() =>
			mount(html`<div style=${{ rotate: 4 }}></div>`, { viewport }),
		).toThrow(/style\.rotate is not supported/);
	});
});
