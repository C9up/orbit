import { html, signal } from "@c9up/aurora/core";
import { describe, expect, it } from "vitest";
import { mount, type Root, useHost, useStyles } from "../../src/index.js";
import { FakeHost } from "./fakeHost.js";

const viewport = { width: 400, height: 800 };

class DesktopHost extends FakeHost {
	readonly semantics = true;
}

function show(
	template: Parameters<typeof mount>[0],
	host: FakeHost = new DesktopHost(),
): { said: () => unknown[]; root: Root } {
	useHost(host);
	const root = mount(template, { viewport });
	const said = () =>
		[...host.nodes.values()]
			.map((node) => node.props.semantics)
			.filter((semantics) => semantics !== undefined);
	return { said, root };
}

describe("semantics", () => {
	it("says what an element is by its tag, its role and its handler", () => {
		const { said } = show(html`<div>
			<h2>Title</h2>
			<button @click=${() => {}}><p>Go</p></button>
			<div @click=${() => {}}><p>Card</p></div>
			<div role="switch" @click=${() => {}}></div>
			<div role="presentation" @click=${() => {}}></div>
			<a href="/x" class="block"><div></div></a>
			<label for="name">Name</label>
			<input id="name" />
			<div data-window-drag><p>Moves the window</p></div>
			<div><p>nothing to say</p></div>
		</div>`);
		expect(said()).toHaveLength(9);
		expect(said()).toEqual(
			expect.arrayContaining([
				{ role: "presentation" },
				{ role: "heading", level: 2 },
				{ role: "button", press: true },
				{ press: true },
				{ role: "switch", press: true },
				{ role: "link" },
				{ for: "name" },
				{ id: "name" },
				{ drag: true },
			]),
		);
	});

	it("says what the mouse may select, and where the app has its own menu", () => {
		useStyles({
			version: 1,
			properties: {},
			inert: [],
			rules: ["none", "text", "auto"].map((value) => ({
				class: value,
				specificity: 10,
				declarations: [["user-select", value]],
			})),
		});
		const { said } = show(html`<div>
			<div class="none"><p>a</p></div>
			<div class="text"><p>b</p></div>
			<div class="auto"><p>c</p></div>
			<div @contextmenu=${() => {}}><p>d</p></div>
		</div>`);
		expect(said()).toHaveLength(3);
		expect(said()).toEqual(
			expect.arrayContaining([
				{ select: false },
				{ select: true },
				{ menu: true },
			]),
		);
	});

	it("follows the states a template binds", () => {
		const open = signal(false);
		const busy = signal(true);
		const { said, root } = show(
			html`<button aria-label="Menu" aria-expanded=${() => String(open())} ?disabled=${busy}></button>`,
		);
		expect(said()).toEqual([
			{ role: "button", label: "Menu", disabled: true, expanded: false },
		]);
		open(true);
		busy(false);
		root.flush();
		expect(said()).toEqual([{ role: "button", label: "Menu", expanded: true }]);
	});

	it("reads values, live regions and what is hidden", () => {
		const { said } = show(html`<div>
			<div role="progressbar" aria-valuenow="30"></div>
			<div role="alert"></div>
			<div aria-hidden="true"></div>
			<div role="tab" aria-selected="false" tabindex="-1"></div>
		</div>`);
		expect(said()).toEqual(
			expect.arrayContaining([
				{ role: "progressbar", value: [30, 0, 100] },
				{ role: "alert", live: "assertive" },
				{ hidden: true },
				{ role: "tab", selected: false, tabindex: -1 },
			]),
		);
	});

	it("sends nothing to a host that does not ask", () => {
		const { said } = show(
			html`<button aria-label="Go" @click=${() => {}}></button>`,
			new FakeHost(),
		);
		expect(said()).toEqual([]);
	});
});
