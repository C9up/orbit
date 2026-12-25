import { signal } from "@c9up/aurora/core";
import { beforeEach, describe, expect, it, vi } from "vitest";

type Listener = (payload: unknown) => void;
const { bars, listeners } = vi.hoisted(() => ({
	bars: [] as { dark: boolean; menus: { items: unknown[] }[] }[],
	listeners: new Map<string, Listener>(),
}));
vi.mock("../../src/modules.js", () => ({
	nativeModule: () => ({
		menuBar: (bar: (typeof bars)[number]) => bars.push(bar),
		addListener: (event: string, listener: Listener) =>
			listeners.set(event, listener),
	}),
}));

import { menuBar } from "../../desktop/js/menubar.js";
import { colorScheme } from "../../src/index.js";

const idIn = (bar: number, item: number): unknown =>
	Object(bars.at(bar)?.menus[0]?.items[item]).id;

describe("the menu bar", () => {
	beforeEach(() => {
		bars.length = 0;
	});

	it("follows the signals it reads, and runs what is chosen", () => {
		const name = signal("Save");
		const ran: string[] = [];
		const end = menuBar(() => {
			const label = name();
			return [
				{
					label: "File",
					items: [
						{ label, shortcut: "Mod+S", run: () => ran.push(label) },
						"separator",
						{ role: "quit" },
						{
							label: "More",
							items: [{ label: "In", run: () => ran.push("in") }],
						},
					],
				},
			];
		});
		expect(bars).toMatchObject([
			{
				dark: false,
				menus: [
					{
						label: "File",
						items: [
							{ label: "Save", shortcut: "Mod+S" },
							"separator",
							{ role: "quit" },
							{ label: "More", items: [{ label: "In" }] },
						],
					},
				],
			},
		]);
		const before = idIn(0, 0);
		name("Save as");
		expect(bars).toHaveLength(2);
		// Chosen just before the bar changed.
		listeners.get("menu")?.(before);
		listeners.get("menu")?.(idIn(1, 0));
		listeners.get("menu")?.(-1);
		expect(ran).toEqual(["Save", "Save as"]);
		colorScheme("dark");
		expect(bars.at(-1)?.dark).toBe(true);
		colorScheme("light");
		end();
		end();
		expect(bars.at(-1)?.menus).toEqual([]);
		const shown = bars.length;
		name("Later");
		expect(bars).toHaveLength(shown);
	});

	it("shows the last one asked for", () => {
		const first = menuBar(() => [{ label: "A", items: [] }]);
		const second = menuBar(() => [{ label: "B", items: [] }]);
		const shown = bars.length;
		first();
		expect(bars).toHaveLength(shown);
		expect(bars.at(-1)?.menus).toMatchObject([{ label: "B" }]);
		second();
	});
});
