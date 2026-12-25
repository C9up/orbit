import { component, html, onUnmount } from "@c9up/aurora/core";
import { describe, expect, it, vi } from "vitest";
import {
	mount,
	overlay,
	useHost,
	useStyles,
	windowSize,
} from "../../src/index.js";
import { pageOpener } from "../../src/page.js";
import { FakeHost } from "./fakeHost.js";

class DesktopHost extends FakeHost {
	readonly semantics = true;
	readonly states = true;
}

const rule = (name: string, declarations: Array<[string, string]>) => ({
	class: name,
	specificity: 10,
	declarations,
});

function start() {
	useStyles({
		version: 1,
		properties: {},
		inert: [],
		rules: [
			rule("half", [["width", "50vw"]]),
			{ ...rule("wide", [["height", "7px"]]), media: { minWidth: 640 } },
			rule("app", [["height", "11px"]]),
			rule("box", [["height", "13px"]]),
		],
	});
	const host = new DesktopHost();
	useHost(host);
	const pressed = vi.fn();
	const root = mount(html`<div class="app" @click=${pressed}></div>`, {
		viewport: { width: 400, height: 600 },
	});
	const at = (height: number) =>
		[...host.nodes].find(([, node]) => node.props.height === height)?.[0] ?? -1;
	const windowsOf = () =>
		(host.nodes.get(host.root ?? -1)?.children ?? [])
			.map((tag) => host.nodes.get(tag))
			.filter((node) =>
				JSON.stringify(node?.props.semantics ?? {}).includes("window"),
			);
	const send = (tag: number, type: string, x = 0, y = 0) =>
		host.handler?.(tag, type, x, y, "");
	const open = (content: () => ReturnType<typeof html>) => {
		const opened = pageOpener()?.(1, content, { width: 800, height: 300 });
		if (!opened) throw new Error("not mounted");
		root.flush();
		return opened;
	};
	return { host, root, at, windowsOf, send, open };
}

describe("another window", () => {
	it("is laid out in its own size, until it closes", () => {
		const { root, windowsOf, open, send, at, host } = start();
		let ended = 0;
		const Content = component(() => {
			onUnmount(() => {
				ended += 1;
			});
			return html`<div class="wide half"></div>`;
		});
		const opened = open(() => html`${Content({})}`);
		expect(windowsOf()).toMatchObject([
			{ props: { width: 800, height: 300, semantics: { window: 1 } } },
		]);
		// `sm:` and `vw` are of its window, not of the app's.
		expect(host.nodes.get(at(7))?.props.width).toBe(400);
		send(opened.tag, "topViewport", 1000, 500);
		expect(windowsOf()[0]?.props).toMatchObject({ width: 1000, height: 500 });
		expect(host.nodes.get(at(7))?.props.width).toBe(500);
		expect(host.viewport).toEqual([400, 600]);
		send(opened.tag, "topViewport", 500, 500);
		expect(at(7)).toBe(-1);
		opened.close();
		opened.close();
		root.flush();
		expect(windowsOf()).toEqual([]);
		expect(ended).toBe(1);
	});

	it("reads its own size, wherever the user is", () => {
		const { root, open, send, host } = start();
		const opened = open(() => html`<p>${() => `w${windowSize().width}`}</p>`);
		const texts = () =>
			[...host.nodes.values()].map((node) => node.props.text).join();
		expect(texts()).toContain("w800");
		send(opened.tag, "topViewport", 700, 300);
		root.flush();
		expect(texts()).toContain("w700");
		expect(windowSize().width).toBe(400);
	});

	it("has the layers opened from it", () => {
		const { root, windowsOf, open, send, at, host } = start();
		const opened = open(() => html`<div class="box"></div>`);
		const layersIn = (tag: number) =>
			(host.nodes.get(tag)?.children ?? []).filter((child) => {
				const said = host.nodes.get(child)?.props.semantics;
				return JSON.stringify(said ?? {}).includes("layer");
			});
		// The user has not been there yet.
		expect(windowSize()).toEqual({ width: 400, height: 600 });
		send(at(13), "topDown");
		expect(windowSize()).toEqual({ width: 800, height: 300 });
		const close = overlay(() => html`<div></div>`);
		root.flush();
		expect(layersIn(opened.tag)).toHaveLength(1);
		close();
		send(at(11), "topDown");
		overlay(() => html`<div></div>`);
		root.flush();
		expect(layersIn(opened.tag)).toHaveLength(0);
		expect(layersIn(host.root ?? -1)).toHaveLength(1);
		send(opened.tag, "topWindow");
		expect(windowSize().width).toBe(800);
		opened.close();
		expect(windowSize().width).toBe(400);
		root.flush();
		expect(windowsOf()).toHaveLength(0);
	});
});
