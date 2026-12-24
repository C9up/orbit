import { html, signal } from "@c9up/aurora/core";
import { expect, it } from "vitest";
import { mount, useHost } from "../../src/index.js";
import { FakeHost } from "./fakeHost.js";

it("a slot alone in its box is text, then an icon, then text again", () => {
	const host = new FakeHost();
	useHost(host);
	const what = signal<string | null>("1");
	const colour = signal("#ff0000");
	const root = mount(
		html`<div class="flex" style=${() => `color: ${colour()}`}>${() =>
			what() === "icon"
				? html`<svg viewBox="0 0 2 2"><path d="M0 0" /></svg>`
				: what()}</div>`,
		{ viewport: { width: 100, height: 100 } },
	);
	const shown = () => {
		root.flush();
		return [
			host.all("OrbitVector").length,
			host.all("RCTText").map(([tag]) => host.text(tag)),
		];
	};
	expect(shown()).toEqual([0, ["1"]]);
	const [first] = host.all("RCTText")[0] ?? [];
	what("2");
	expect(shown()).toEqual([0, ["2"]]);
	expect(host.all("RCTText")[0]?.[0]).toBe(first);
	what("icon");
	expect(shown()).toEqual([1, []]);
	what("3");
	colour("#0000ff");
	expect(shown()).toEqual([0, ["3"]]);
	expect(host.all("RCTText")[0]?.[1].props.color).toBe(0xff0000ff | 0);
	what(null);
	expect(shown()).toEqual([0, []]);
});
