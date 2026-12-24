import { html, signal } from "@c9up/aurora/core";
import { describe, expect, it } from "vitest";
import { mount, useHost } from "../../src/index.js";
import { FakeHost } from "./fakeHost.js";

class DesktopHost extends FakeHost {
	readonly semantics = true;
	// 100 along, once the thumb's 16 are taken off.
	override layout(): string {
		return JSON.stringify([[10, 0, 116, 16]]);
	}
}

function show(template: Parameters<typeof mount>[0]) {
	const host = new DesktopHost();
	useHost(host);
	const root = mount(template, { viewport: { width: 400, height: 800 } });
	const said = (node: { props: { [key: string]: unknown } }) =>
		Object(node.props.semantics) as { role?: string; value?: number[] };
	const [tag, node] =
		[...host.nodes].find(([, n]) => said(n).role === "slider") ?? [];
	if (tag === undefined || node === undefined) throw new Error("no slider");
	const send = (type: string, data: object) => {
		host.handler?.(tag, type, 0, 0, JSON.stringify(data));
		root.flush();
	};
	return {
		root,
		value: () => said(host.nodes.get(tag) ?? node).value,
		press: (pageX: number) => send("topPress", { pageX, pageY: 8 }),
		pan: (phase: string, pageX: number) =>
			send("topPan", { phase, pageX, pageY: 8 }),
		key: (key: string) => send("topKeyDown", { key }),
	};
}

type Moved = { type: string; target: { value: string } };

describe("a range", () => {
	it("goes where it is pressed, on a step, and says so", () => {
		const heard: string[] = [];
		const hear = (e: Moved) => heard.push(`${e.type} ${e.target.value}`);
		const { press, value } = show(
			html`<div><input type="range" min="0" max="1" step="0.1" value="0.5" @input=${hear} @change=${hear} /></div>`,
		);
		expect(value()).toEqual([0.5, 0, 1]);
		press(18 + 31);
		expect(value()).toEqual([0.3, 0, 1]);
		press(18 + 29);
		press(-50);
		expect(heard).toEqual(["input 0.3", "change 0.3", "input 0", "change 0"]);
	});

	it("follows a drag and tells its end once", () => {
		const heard: string[] = [];
		const hear = (e: Moved) => heard.push(`${e.type} ${e.target.value}`);
		const { pan } = show(
			html`<div><input type="range" value="50" @input=${hear} @change=${hear} /></div>`,
		);
		pan("start", 68);
		pan("move", 78);
		pan("move", 500);
		pan("end", 500);
		expect(heard).toEqual(["input 60", "input 100", "change 100"]);
	});

	it("moves by the keys, and by what it is bound to", () => {
		const bound = signal(20);
		const { key, value, root } = show(
			html`<div><input type="range" max="95" step="10" .value=${() => bound()} /></div>`,
		);
		key("ArrowRight");
		expect(value()?.[0]).toBe(30);
		key("PageUp");
		expect(value()?.[0]).toBe(40);
		key("End");
		expect(value()?.[0]).toBe(90);
		key("Home");
		expect(value()?.[0]).toBe(0);
		bound(50);
		root.flush();
		expect(value()?.[0]).toBe(50);
	});

	it("does not move when disabled", () => {
		const { key, press, value } = show(
			html`<div><input type="range" value="50" disabled /></div>`,
		);
		key("End");
		press(20);
		expect(value()?.[0]).toBe(50);
	});
});
