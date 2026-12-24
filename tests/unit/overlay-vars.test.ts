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
