import { component, html, onUnmount, signal } from "@c9up/aurora/core";
import { describe, expect, it, vi } from "vitest";
import {
	afterExit,
	boxOf,
	mount,
	onPressOutside,
	overlay,
	type Place,
	reveal,
	textOf,
	useHost,
	useStyles,
	watchBox,
	windowSize,
} from "../../src/index.js";
import { FakeHost } from "./fakeHost.js";

const viewport = { width: 400, height: 600 };

class DesktopHost extends FakeHost {
	readonly semantics = true;
	readonly states = true;
}

function show(template: Parameters<typeof mount>[0], host = new DesktopHost()) {
	useHost(host);
	const root = mount(template, { viewport });
	const at = (height: number) =>
		[...host.nodes].find(([, node]) => node.props.height === height)?.[0] ?? -1;
	const layers = () =>
		(host.nodes.get(host.root ?? -1)?.children ?? [])
			.map((tag) => host.nodes.get(tag)?.props ?? {})
			.filter((props) => props.position === "absolute");
	return { host, root, at, layers };
}

describe("overlay", () => {
	it("floats above the app where it is told, until it is closed", () => {
		let ended = 0;
		const Panel = component(() => {
			onUnmount(() => {
				ended += 1;
			});
			return html`<div class="h-4"></div>`;
		});
		const { root, layers } = show(html`<div></div>`);
		const at = signal<Place | null>(null);
		const close = overlay(() => html`${Panel({})}`, { at });
		root.flush();
		expect(layers()).toMatchObject([
			{ opacity: 0, semantics: { layer: true, hidden: true, through: true } },
		]);
		at({ x: 10, y: 20, width: 90 });
		root.flush();
		expect(layers()).toMatchObject([
			{ left: 10, top: 20, width: 90, opacity: 1, semantics: { layer: true } },
		]);
		close();
		close();
		root.flush();
		expect(layers()).toEqual([]);
		expect(ended).toBe(1);
	});

	it("covers the window without a place, over the layers before it", () => {
		const { root, layers } = show(html`<div></div>`);
		const first = overlay(() => html`<div></div>`, {
			at: () => ({ x: 1, y: 1 }),
		});
		overlay(() => html`<div></div>`);
		root.flush();
		expect(layers()).toMatchObject([{ left: 1 }, { left: 0, right: 0 }]);
		first();
		root.flush();
		expect(layers()).toMatchObject([{ left: 0, right: 0, bottom: 0 }]);
	});
});

describe("watchBox", () => {
	it("follows an element through commits and scrolls, until it is gone", () => {
		const above = signal(true);
		const there = signal(true);
		const { host, root } = show(
			html`<div>
				<div class="overflow-y-auto">
					${() => (above() ? html`<div class="h-10"></div>` : null)}
					${() => (there() ? html`<div id="row" class="h-15"></div>` : null)}
				</div>
			</div>`,
		);
		const seen: Array<number | null> = [];
		const stop = watchBox("row", (box) => seen.push(box?.y ?? null));
		const [scroll] = host.all("RCTScrollView")[0] ?? [-1];
		host.swipeTo(scroll, 15);
		expect(boxOf("row")).toMatchObject({ y: 25, height: 60 });
		above(false);
		root.flush();
		there(false);
		root.flush();
		expect(seen).toEqual([40, 25, -15, null]);
		stop();
		there(true);
		root.flush();
		expect(seen).toHaveLength(4);
	});
});

describe("a box in what is scaled", () => {
	it("is where it shows, with its size as laid out", () => {
		const { root } = show(
			html`<div .style="${"height:100px;transform:translate(0px,0px) scale(0.5)"}">
				<div class="h-10"></div>
				<div id="in" class="h-10"></div>
			</div>`,
		);
		root.flush();
		// About the middle of the 400 x 100 box: (200, 50).
		expect(boxOf("in")).toEqual({
			x: 100,
			y: 45,
			width: 400,
			height: 40,
			scale: 0.5,
		});
	});
});

describe("reveal", () => {
	it("scrolls a list just enough to show a row", () => {
		const rows = Array.from(
			{ length: 12 },
			(_, at) => html`<div id="row-${at}" class="h-15"></div>`,
		);
		const { host } = show(
			html`<div><div class="overflow-y-auto">${rows}</div></div>`,
		);
		const by = () => host.scrolls.map(([, moved]) => moved);
		reveal("row-0");
		reveal("none");
		expect(by()).toEqual([]);
		// Twice before the host tells where the first one led.
		reveal("row-10");
		reveal("row-11");
		reveal("row-11");
		expect(by()).toEqual([60, 60]);
		reveal("row-0");
		expect(by()).toEqual([60, 60, -120]);
	});
});

describe("onPressOutside", () => {
	it("hears a button go down anywhere but in the elements named", () => {
		const { host, at } = show(
			html`<div><div id="menu"><div class="h-10"></div></div><div class="h-15"></div></div>`,
		);
		let heard = 0;
		const stop = onPressOutside(["menu"], () => {
			heard += 1;
		});
		const down = (tag: number) => host.handler?.(tag, "topDown", 0, 0, "");
		down(at(40));
		expect(heard).toBe(0);
		down(at(60));
		down(0);
		expect(heard).toBe(2);
		stop();
		down(0);
		expect(heard).toBe(2);
	});
});

describe("textOf and windowSize", () => {
	it("read what an element shows, and the window", () => {
		const name = signal("Ana");
		show(html`<div id="greeting">Hello <b>${name}</b></div>`);
		expect(textOf("greeting").replace(/\s+/g, " ")).toBe("Hello Ana");
		expect(textOf("none")).toBe("");
		expect(windowSize()).toEqual(viewport);
	});
});

// Last: it puts its own styles in place.
describe("a closed layer", () => {
	const out = (state: string) =>
		html`<div id="panel" class="leaves" data-state="${state}"></div>`;

	function leaving() {
		const shown = show(html`<div></div>`);
		useStyles({
			version: 1,
			properties: {},
			inert: [],
			rules: [
				{
					class: "leaves",
					specificity: 10,
					declarations: [
						["animation", "exit 100ms ease"],
						["--tw-exit-opacity", "0"],
					],
				},
			],
		});
		return shown;
	}

	it("shows until its exit is over, out of reach", () => {
		vi.useFakeTimers();
		const { root, layers } = leaving();
		const close = overlay(() => out("closed"), { at: () => ({ x: 7, y: 8 }) });
		root.flush();
		expect(boxOf("panel")).not.toBeNull();
		close();
		root.flush();
		expect(layers()).toMatchObject([
			{
				left: 7,
				opacity: 1,
				semantics: { layer: true, hidden: true, through: true },
			},
		]);
		expect(boxOf("panel")).toBeNull();
		vi.advanceTimersByTime(200);
		root.flush();
		expect(layers()).toEqual([]);
		vi.useRealTimers();
	});

	it("goes at once for another of its name", () => {
		const { root, layers } = leaving();
		const options = { at: () => ({ x: 7, y: 8 }), name: "menu" };
		overlay(() => out("closed"), options)();
		root.flush();
		expect(layers()).toHaveLength(1);
		overlay(() => out("open"), options);
		root.flush();
		expect(layers()).toMatchObject([{ semantics: { layer: true } }]);
		expect(boxOf("panel")).not.toBeNull();
	});

	it("stays laid out, unseen, when its place says it left", () => {
		vi.useFakeTimers();
		const { root, layers } = leaving();
		const at = signal<Place | null>({ x: 7, y: 8 });
		overlay(() => out("closed"), { at });
		root.flush();
		at({ x: 7, y: 8, leaving: true });
		root.flush();
		expect(layers()).toMatchObject([{ opacity: 1, left: 7 }]);
		vi.advanceTimersByTime(200);
		root.flush();
		expect(layers()).toMatchObject([{ opacity: 0 }]);
		at({ x: 9, y: 8 });
		root.flush();
		expect(layers()).toMatchObject([{ opacity: 1, left: 9 }]);
		vi.useRealTimers();
	});

	it("tells when an element's exit is over", () => {
		vi.useFakeTimers();
		const { root, layers } = leaving();
		overlay(() => out("closed"), { at: () => ({ x: 7, y: 8 }) });
		root.flush();
		expect(layers()).toHaveLength(1);
		const [panel, none, forgotten] = [vi.fn(), vi.fn(), vi.fn()];
		afterExit("panel", panel);
		afterExit("nothing", none);
		afterExit("nothing", forgotten)();
		overlay(() => html`<i></i>`);
		root.flush();
		expect(none).toHaveBeenCalledTimes(1);
		expect(forgotten).not.toHaveBeenCalled();
		vi.advanceTimersByTime(100);
		expect(panel).not.toHaveBeenCalled();
		vi.advanceTimersByTime(100);
		expect(panel).toHaveBeenCalledTimes(1);
		vi.useRealTimers();
	});
});
