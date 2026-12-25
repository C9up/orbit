import { html, signal } from "@c9up/aurora/core";
import { describe, expect, it } from "vitest";
import { mount, type StyleTable, useHost, useStyles } from "../../src/index.js";
import { FakeHost } from "./fakeHost.js";

class DesktopHost extends FakeHost {
	readonly semantics = true;
}

const [RED, BLUE] = [0xffff0000 | 0, 0xff0000ff | 0];
const EASE = "cubic-bezier(0.4, 0, 0.2, 1)";
const TRANSITION: Array<[string, string]> = [
	["transition-property", "color,background-color,translate"],
	["transition-timing-function", `var(--tw-ease,${EASE})`],
	["transition-duration", "var(--tw-duration,0.15s)"],
];
const classes: Record<string, Array<[string, string]>> = {
	round: [["border-radius", "8px"]],
	flat: [
		["border-bottom-right-radius", "0"],
		["border-bottom-left-radius", "0"],
	],
	turned: [["rotate", "180deg"]],
	small: [["scale", "95% 95%"]],
	moving: TRANSITION,
	slow: [["--tw-duration", "0.4s"]],
	aside: [["translate", "calc(100% - 2px) 0"]],
	under: [
		["border-bottom-style", "solid"],
		["border-bottom-width", "1px"],
	],
	line: [["border-width", "1px"]],
	filled: [
		["fill", "currentColor"],
		["stroke", "#ff0000ff"],
		["stroke-width", "3px"],
	],
	bars: [["border-block-width", "1px"]],
	sides: [["border-inline-width", "1px"]],
	entering: [
		[
			"animation",
			"enter var(--tw-duration,0.15s)var(--tw-ease,ease)var(--delay,0s)var(--count,1)",
		],
	],
	faded: [["--tw-enter-opacity", "0"]],
	above: [["--tw-enter-translate-y", "-8px"]],
	turning: [["animation", "spin 1s linear infinite"]],
	shutting: [["animation", "accordion-up .2s ease-out"]],
	fading: [
		["--from", "#ffffffff"],
		[
			"background-image",
			"linear-gradient(to right in oklab, var(--from) 0%, currentcolor 50%, #00000000)",
		],
	],
	cornered: [
		["background-image", "linear-gradient(to top left,#ff0000ff,#0000ffff)"],
	],
	striped: [
		[
			"background-image",
			"repeating-linear-gradient(135deg,#00000000 0 6px,#ff0000ff 6px 8px)",
		],
	],
	conic: [
		[
			"background-image",
			"repeating-conic-gradient(#d4d4d4ff 0% 25%,#ffffffff 0% 50%)",
		],
	],
	lettered: [
		["background-image", "linear-gradient(#ff0000ff,#0000ffff)"],
		["background-clip", "text"],
	],
	unknown: [["animation", "wobble 1s linear infinite"]],
};

function finishes(
	template: Parameters<typeof mount>[0],
	host: FakeHost = new DesktopHost(),
) {
	useStyles({
		version: 1,
		properties: { "--tw-enter-opacity": { initial: "1", inherits: false } },
		inert: [],
		rules: Object.entries(classes).map(([name, declarations]) => ({
			class: name,
			specificity: 10,
			declarations,
		})),
	} as StyleTable);
	useHost(host);
	const root = mount(template, { viewport: { width: 400, height: 800 } });
	const all = () =>
		[...host.nodes.values()]
			.map((node) => node.props.finish)
			.filter((finish) => finish !== undefined);
	return { all, root };
}

describe("finish", () => {
	it("tells the host a table's parts", () => {
		const host = new DesktopHost();
		const over = signal(2);
		const { root } = finishes(
			html`<table><tbody><tr><th>Name</th></tr><tr><td colspan="${over}" .style="white-space: nowrap; vertical-align: top">Ada</td></tr></tbody></table>`,
			host,
		);
		const parts = () =>
			host
				.all("RCTView")
				.map(([, node]) => node.props)
				.filter((props) => props.table !== undefined);
		expect(
			parts()
				.map((props) => props.table)
				.sort(),
		).toEqual(["cell", "cell", "row", "row", "table"]);
		const cell = () => parts().find((props) => props.nowrap === 1);
		expect(cell()).toMatchObject({ colspan: 2, justifyContent: "flex-start" });
		over(3);
		root.flush();
		expect(cell()).toMatchObject({ colspan: 3 });
	});

	it("a section that closes is laid out closed, for the host to slide", () => {
		const host = new DesktopHost();
		finishes(html`<div class="shutting"><p>In</p></div>`, host);
		const [, shut] =
			host.all("RCTView").find(([, node]) => node.props.finish) ?? [];
		expect(shut?.props).toMatchObject({
			height: 0,
			finish: { animation: { name: "accordion-up", ms: 200 } },
		});
		const phone = new FakeHost();
		finishes(html`<div class="shutting"><p>In</p></div>`, phone);
		expect(phone.all("RCTView").some(([, n]) => n.props.height === 0)).toBe(
			false,
		);
	});

	it("a linear gradient is told as it is laid out", () => {
		const told = (template: Parameters<typeof mount>[0], host?: FakeHost) => {
			const drawn = host ?? new DesktopHost();
			finishes(template, drawn);
			return drawn
				.all("RCTView")
				.map(([, node]) => node.props.backgroundGradient as string | undefined)
				.find(Boolean);
		};
		// "<angle> <cornerX> <cornerY>", then each stop: ARGB and where it is (0 to 1).
		const fading = (told(html`<div class="fading"></div>`) ?? "").split(" ");
		expect(fading.slice(0, 5)).toEqual(["90", "0", "0", "4294967295", "0"]);
		// in oklab: CSS's colours eight steps apart between two stops.
		expect(fading).toHaveLength(3 + 2 * 17);
		expect(fading.slice(-2)).toEqual(["0", "1"]);
		expect(told(html`<div class="cornered"></div>`)).toBe(
			`180 -1 -1 ${RED >>> 0} 0 ${BLUE >>> 0} 1`,
		);
		const own = "background: linear-gradient(rgb(255 0 0 / 0.5), #00f)";
		const half = (told(html`<div style="${own}"></div>`) ?? "").split(" ");
		expect(half.slice(0, 5)).toEqual(["180", "0", "0", `${0x80ff0000}`, "0"]);
		expect(half.slice(-2)).toEqual([`${BLUE >>> 0}`, "1"]);
		// A stop at a length, and a repeating gradient, are not drawn.
		expect(told(html`<div class="striped"></div>`)).toBeUndefined();
		expect(told(html`<div class="conic"></div>`)).toBeUndefined();
		expect(told(html`<div class="lettered"></div>`)).toBeUndefined();
	});

	it("a class paints an svg over its attributes", () => {
		const host = new DesktopHost();
		finishes(
			html`<svg class="filled" fill="none" stroke="currentColor" viewBox="0 0 9 9"><path d="M0 0h9" /></svg>`,
			host,
		);
		const vector = [...host.nodes.values()].find((n) => n.props.vector)?.props
			.vector;
		expect(vector).toMatchObject({
			root: {
				a: { fill: "currentColor", stroke: -65536, "stroke-width": "3" },
			},
		});
	});

	it("an element's own style has the last word, and follows its value", () => {
		const host = new DesktopHost();
		const size = signal(10);
		const { root } = finishes(
			html`<div class="line round" .style="${() => `height: ${size()}px; transform: translateY(${size() * 2}px) scale(0.5); border-width: 3px`}"></div>
			<div style="width: 25%; background: hsl(120 100% 25%); color: red; nonsense; margin-top:"></div>`,
			host,
		);
		const boxes = () => host.all("RCTView").map(([, node]) => node.props);
		const tall = () => boxes().find((props) => "height" in props);
		expect(tall()).toMatchObject({ height: 10, shiftY: 20, borderWidth: 3 });
		size(30);
		root.flush();
		expect(tall()).toMatchObject({ height: 30, shiftY: 60 });
		expect(boxes().find((props) => props.width === "25%")).toMatchObject({
			backgroundColor: -16744448,
		});
	});

	it("four sides said apart and all the same are one border", () => {
		const host = new DesktopHost();
		finishes(
			html`<div class="bars sides"></div><div class="bars"></div>`,
			host,
		);
		const [whole, two] = host
			.all("RCTView")
			.map(([, node]) => node.props)
			.filter((props) => "borderWidth" in props || "borderTopWidth" in props);
		expect(whole?.borderWidth).toBe(1);
		expect(whole).not.toHaveProperty("borderTopWidth");
		expect(two).toMatchObject({ borderTopWidth: 1, borderBottomWidth: 1 });
	});

	it("says the corners, the turn, the scale and the edges that are its own", () => {
		const { all } = finishes(html`<div>
			<div class="round flat"></div>
			<div class="round"></div>
			<div class="turned small"></div>
			<div class="under"></div>
			<div class="line"></div>
		</div>`);
		expect(all()).toEqual([
			{ corners: [8, 8, 0, 0] },
			{ turn: 180, scale: 0.95 },
			{ edges: [0, 0, 1, 0] },
		]);
	});

	it("says how changes play, and follows them", () => {
		const on = signal(false);
		const { all, root } = finishes(
			html`<div><div class=${() => `moving slow ${on() ? "aside" : ""}`}></div></div>`,
		);
		const transition = { what: 5, ms: 400, delay: 0, ease: [0.4, 0, 0.2, 1] };
		expect(all()).toEqual([{ transition, shift: [0, 0, 0, 0] }]);
		on(true);
		root.flush();
		expect(all()).toEqual([{ transition, shift: [-2, 100, 0, 0] }]);
	});

	it("reads the animations the platform knows", () => {
		const { all } = finishes(html`<div>
			<div class="entering faded above"></div>
			<div class="turning"></div>
			<div class="unknown"></div>
		</div>`);
		expect(all()).toEqual([
			{
				animation: {
					name: "enter",
					ms: 150,
					delay: 0,
					ease: [0.25, 0.1, 0.25, 1],
					count: 1,
					opacity: 0,
					scale: 1,
					shift: [0, 0, -8, 0],
				},
			},
			{
				animation: {
					name: "spin",
					ms: 1000,
					delay: 0,
					ease: [0, 0, 1, 1],
					count: 0,
				},
			},
		]);
	});

	it("is not sent to a phone", () => {
		const template = html`<div><div class="round flat moving"></div></div>`;
		expect(finishes(template, new FakeHost()).all()).toEqual([]);
	});

	it("gives a border nothing colours the text's colour", () => {
		const host = new DesktopHost();
		finishes(html`<div><div class="line"></div></div>`, host);
		const colors = [...host.nodes.values()].map((n) => n.props.borderColor);
		expect(colors.filter((color) => color !== undefined)).toHaveLength(1);
	});
});

describe("an empty slot", () => {
	const shown = (
		between: (open: () => boolean) => Parameters<typeof mount>[0],
	) => {
		const open = signal(false);
		const host = new DesktopHost();
		const { root } = finishes(between(open), host);
		open(true);
		root.flush();
		return [...host.nodes.values()]
			.map((node) => node.props.text)
			.filter((text) => typeof text === "string" && text.trim() !== "");
	};

	it('may start as "" and become an element', () => {
		expect(
			shown(
				(open) => html`<div>${() => (open() ? html`<p>in</p>` : "")}</div>`,
			),
		).toEqual(["in"]);
	});

	it("stays text next to text", () => {
		const texts = shown(
			(open) => html`<p>Hello ${() => (open() ? "Ann" : "")}</p>`,
		);
		expect(texts.join("")).toBe("Hello Ann");
	});
});
