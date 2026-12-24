import { html, signal } from "@c9up/aurora/core";
import { afterEach, describe, expect, it } from "vitest";
import { mount, overlay, useHost, useStyles } from "../../src/index.js";
import { FakeHost } from "./fakeHost.js";

const table = (...declarations: Array<[string, string]>) => ({
	version: 1,
	properties: {},
	rules: [{ class: "it", specificity: 10, declarations }],
	inert: [],
});

afterEach(() => useStyles(table()));

function props(...declarations: Array<[string, string]>) {
	useStyles(table(["max-height", "77px"], ...declarations));
	const host = new FakeHost();
	useHost(host);
	mount(html`<div><div class="it"><i>a</i> <i>b</i></div></div>`, {
		viewport: { width: 400, height: 800 },
	});
	const it = host.all("RCTView").find(([, n]) => n.props.maxHeight === 77);
	return it?.[1].props ?? {};
}

const columns = (value: string) =>
	props(["display", "grid"], ["grid-template-columns", value])
		.gridTemplateColumns;

describe("display: grid", () => {
	it("tells the host its tracks, in dp", () => {
		expect(columns("repeat(3, minmax(0, 1fr))")).toBe(
			"minmax(0,1fr) minmax(0,1fr) minmax(0,1fr)",
		);
		expect(columns("[side] 2em auto fit-content(10vw) 50% min-content")).toBe(
			"32 auto fit-content(40) 50% min-content",
		);
		expect(columns("repeat(auto-fill, minmax(100px, 1fr))")).toBe(
			"auto-fill(minmax(100,1fr))",
		);
		expect(columns("none")).toBe("");
		expect(columns("subgrid")).toBeUndefined();
		expect(columns("minmax(1fr, 10px)")).toBeUndefined();
		expect(String(columns("repeat(99999, 1fr)")).split(" ")).toHaveLength(1000);
	});

	it("makes each child an item, in no row of its own", () => {
		const said = props(["display", "inline-grid"]);
		expect(said.display).toBe("grid");
		expect(said.flexDirection).toBeUndefined();
	});

	it("places an item", () => {
		expect(props(["grid-column", "span 2 / span 2"])).toMatchObject({
			gridColumnStart: "span 2",
			gridColumnEnd: "span 2",
		});
		expect(
			props(["grid-row", "2"], ["grid-column-start", "side"]),
		).toMatchObject({
			gridRowStart: "2",
			gridRowEnd: "auto",
			gridColumnStart: "auto",
		});
		expect(props(["grid-area", "1 / 2 / -1 / 99999"])).toMatchObject({
			gridRowStart: "1",
			gridColumnStart: "2",
			gridRowEnd: "-1",
			gridColumnEnd: "1000",
		});
	});

	it("aligns both ways at once", () => {
		expect(
			props(["place-items", "center"], ["place-self", "end start"]),
		).toMatchObject({
			alignItems: "center",
			justifyItems: "center",
			alignSelf: "flex-end",
			justifySelf: "flex-start",
		});
	});

	it("belongs to the content of a grid that scrolls", () => {
		useStyles(
			table(
				["display", "grid"],
				["overflow-y", "auto"],
				["grid-template-columns", "1fr 1fr"],
			),
		);
		const host = new FakeHost();
		useHost(host);
		mount(html`<div class="it"><p>a</p></div>`, {
			viewport: { width: 400, height: 800 },
		});
		const outer = host.all("RCTScrollView")[0]?.[1].props;
		expect(outer?.gridTemplateColumns).toBeUndefined();
		expect(outer?.display).toBeUndefined();
		const content = host
			.all("RCTView")
			.find(([, node]) => node.props.gridTemplateColumns);
		expect(content?.[1].props.display).toBe("grid");
	});
});

describe("overlay's vars", () => {
	it("are custom properties for what the layer holds", () => {
		const height = "min(252px, calc(var(--room) - 36px))";
		useStyles(table(["height", height], ["max-height", "77px"]));
		const host = new FakeHost();
		useHost(host);
		const root = mount(html`<div class="it"></div>`, {
			viewport: { width: 400, height: 800 },
		});
		const room = signal("100px");
		overlay(() => html`<div><div class="it"></div></div>`, {
			at: () => ({ x: 0, y: 0, vars: { "--room": room() } }),
		});
		const heights = () => {
			root.flush();
			return host
				.all("RCTView")
				.filter(([, n]) => n.props.maxHeight === 77)
				.map(([, n]) => n.props.height);
		};
		expect(heights()).toEqual([undefined, 64]);
		room("900px");
		expect(heights()).toEqual([undefined, 252]);
	});
});
