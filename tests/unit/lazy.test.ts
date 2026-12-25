import { each, html, signal } from "@c9up/aurora/core";
import { describe, expect, it } from "vitest";
import {
	boxOf,
	boxOfEach,
	mount,
	reveal,
	type Scroll,
	scrollOf,
	scrollTo,
	useHost,
	watchScroll,
} from "../../src/index.js";
import { FakeHost } from "./fakeHost.js";

// The fake lays out a column: the scroll view is the viewport's 800 tall.
const viewport = { width: 400, height: 800 };

type Row = { id: number; tall: boolean };

const rows = (count: number, tall = false): Row[] =>
	Array.from({ length: count }, (_, id) => ({ id, tall }));

/** Let commits, the list's measures and the fake's scroll reports settle. */
async function settle(): Promise<void> {
	for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 0));
}

let lists = 0;

function setup(
	items: () => readonly Row[],
	options: { estimate?: number; from?: "start" | "end" } = {},
) {
	const host = new FakeHost();
	useHost(host);
	// The lists of the tests before are still mounted.
	const id = `list-${++lists}`;
	const root = mount(
		html`<div id="${id}" class="flex-1 overflow-y-auto">${each(
			items,
			(row) => row.id,
			(row, index) =>
				html`<div class=${() => (row().tall ? "h-25" : "h-10")}><p>${() => `#${index()}`}</p></div>`,
			{
				lazy: {
					estimate: options.estimate ?? 40,
					overscan: 200,
					from: options.from,
				},
			},
		)}</div>`,
		{ viewport },
	);
	const [scrollTag] = host.all("RCTScrollView")[0] ?? [];
	if (scrollTag === undefined) throw new Error("no scroll view");
	return { host, id, root, scrollTag };
}

/** The rows the host shows, as the index each one prints. */
function shown(host: FakeHost): number[] {
	return host
		.all("RCTText")
		.map(([tag]) => host.text(tag))
		.filter((text) => text.startsWith("#"))
		.map((text) => Number(text.slice(1)))
		.sort((a, b) => a - b);
}

/** The row under the viewport's top edge, and how far below the edge it starts. */
function topRow(
	host: FakeHost,
	scrollTag: number,
): { index: number; offset: number } {
	const offset = host.offsets.get(scrollTag) ?? 0;
	const texts = host
		.all("RCTText")
		.filter(([tag]) => host.text(tag).startsWith("#"));
	const frames: unknown = JSON.parse(
		host.layout(
			JSON.stringify(
				texts.map(([tag]) => {
					for (const [parent, node] of host.nodes)
						if (node.children.includes(tag)) return parent;
					return -1;
				}),
			),
		),
	);
	const list = Array.isArray(frames) ? frames : [];
	let best: { index: number; offset: number } | null = null;
	texts.forEach(([tag], i) => {
		const frame: unknown = list[i];
		if (!Array.isArray(frame)) return;
		const [, y, , h] = frame;
		if (typeof y !== "number" || typeof h !== "number") return;
		if (y + h > offset && (best === null || y - offset < best.offset))
			best = { index: Number(host.text(tag).slice(1)), offset: y - offset };
	});
	if (best === null) throw new Error("no row in view");
	return best;
}

describe("lazy each", () => {
	it("mounts only the rows in view out of 10 000", async () => {
		const items = signal(rows(10_000));
		const { host } = setup(items);
		await settle();
		// 800 of viewport and 200 of overscan below, rows of 40: 25 rows.
		expect(shown(host)).toHaveLength(25);
		expect(shown(host)[0]).toBe(0);
		// Created views: the window's rows, never the 10 000.
		expect(host.all("RCTView").length).toBeLessThan(40);
	});

	it("follows the scroll offset, with spacers standing for the rest", async () => {
		const items = signal(rows(10_000));
		const { host, scrollTag } = setup(items);
		await settle();
		host.swipeTo(scrollTag, 200_000);
		await settle();
		const ids = shown(host);
		expect(ids).toContain(5000);
		expect(ids.length).toBeLessThanOrEqual(31);
		expect(topRow(host, scrollTag)).toEqual({ index: 5000, offset: 0 });
	});

	it("keeps the row on screen in place when measures correct the estimate", async () => {
		// Rows of 100 estimated 40: every row measured moves the ones below it.
		const items = signal(rows(2000, true));
		const { host, scrollTag } = setup(items, { estimate: 40 });
		await settle();
		host.swipeTo(scrollTag, 30_000);
		await settle();
		const before = topRow(host, scrollTag);
		// Scrolling up through rows never measured: corrections above the viewport.
		for (let i = 0; i < 5; i++) {
			host.swipeTo(scrollTag, (host.offsets.get(scrollTag) ?? 0) - 300);
			await settle();
		}
		const after = topRow(host, scrollTag);
		expect(before.index - after.index).toBeGreaterThanOrEqual(14);
		expect(before.index - after.index).toBeLessThanOrEqual(16);
		expect(host.scrolls.some(([, by, toEnd]) => !toEnd && by !== 0)).toBe(true);
	});

	it("starts a conversation at its end and stays there as messages arrive", async () => {
		const items = signal(rows(5000));
		const { host, scrollTag } = setup(items, { from: "end" });
		await settle();
		expect(shown(host)).toContain(4999);
		expect(host.scrolls.some(([, , toEnd]) => toEnd)).toBe(true);
		const atEnd = () => {
			const { index, offset } = topRow(host, scrollTag);
			return { index, offset };
		};
		const first = atEnd();
		items((all) => [...all, { id: 5000, tall: false }]);
		await settle();
		expect(shown(host)).toContain(5000);
		// One more row of 40 at the end: the view moved down by one row.
		expect(atEnd().index).toBe(first.index + 1);
	});

	it("lets the user leave the end, whatever is committed as they do", async () => {
		const items = signal(rows(1000));
		const { host, scrollTag } = setup(items, { from: "end" });
		await settle();
		const end = host.offsets.get(scrollTag) ?? 0;
		// Their first step up, and a message in the same frame.
		host.swipeTo(scrollTag, end - 30);
		items(rows(1001));
		await settle();
		expect(host.offsets.get(scrollTag)).toBe(end - 30);
	});

	it("asks only the rows added at the end for their key", async () => {
		const items = signal<readonly number[]>([1, 2, 3]);
		const asked: number[] = [];
		useHost(new FakeHost());
		mount(
			html`<div class="overflow-y-auto">${each(
				items,
				(item) => {
					asked.push(item);
					return item;
				},
				(item) => html`<p>${() => `${item()}`}</p>`,
				{ lazy: { estimate: 40, overscan: 0 } },
			)}</div>`,
			{ viewport: { width: 400, height: 0 } },
		);
		await settle();
		const keysAsked = () => asked.splice(0).filter((item) => item > 3);
		keysAsked();
		items([1, 2, 3, 4]);
		await settle();
		expect(keysAsked()).toEqual([4]);
		items([9, 1, 2, 3, 4]);
		await settle();
		expect(keysAsked()).toContain(9);
	});

	it("says how far it is scrolled, by whom, and goes where it is asked", async () => {
		const { host, id, scrollTag } = setup(() => rows(100));
		await settle();
		expect(scrollOf(id)).toEqual({ top: 0, height: 800, content: 4000 });
		expect(scrollOf("nothing")).toBeNull();
		const seen: Array<[Scroll, boolean]> = [];
		const stop = watchScroll(id, (scroll, byUser) =>
			seen.push([scroll, byUser]),
		);
		host.swipeTo(scrollTag, 120);
		expect(seen).toEqual([[{ top: 120, height: 800, content: 4000 }, true]]);
		stop();
		// No further than the end.
		scrollTo(id, 9999);
		await settle();
		expect(scrollOf(id)?.top).toBe(3200);
		expect(seen).toHaveLength(1);
		expect(boxOfEach([id, "nothing"])).toEqual([boxOf(id), null]);
	});

	it("shows a row it has not built, whole, whatever its estimate was", async () => {
		const { host, id, root, scrollTag } = setup(() => rows(1000), {
			estimate: 30,
		});
		await settle();
		expect(shown(host)).not.toContain(700);
		reveal(id, 700);
		root.flush();
		await settle();
		const text = host.all("RCTText").find(([tag]) => host.text(tag) === "#700");
		expect(text).toBeDefined();
		const { index, offset } = topRow(host, scrollTag);
		// Rows of 40 in 800: the 700th is the last of the twenty that show.
		expect(index + (offset < 0 ? 1 : 0)).toBe(681);
		expect(shown(host).length).toBeLessThan(60);
		// Up by one more than shows, then to what shows already.
		reveal(id, 681);
		await settle();
		expect(topRow(host, scrollTag)).toEqual({ index: 681, offset: 0 });
		const scrolls = host.scrolls.length;
		reveal(id, 690);
		reveal(id, 5000);
		await settle();
		expect(host.scrolls).toHaveLength(scrolls);
	});

	it("a list stays where it is when a box above it grows", async () => {
		const host = new FakeHost();
		useHost(host);
		const tall = signal(false);
		mount(
			html`<div class="flex h-full flex-col"><div class=${() => (tall() ? "h-25" : "h-10")}></div><div class="flex-1 overflow-y-auto">${each(
				() => rows(100),
				(row) => row.id,
				(_, index) =>
					html`<div class="h-10"><p>${() => `#${index()}`}</p></div>`,
				{ lazy: { estimate: 40 } },
			)}</div></div>`,
			{ viewport },
		);
		await settle();
		host.scrolls.length = 0;
		tall(true);
		await settle();
		// The lists of the tests before follow their own end, on this host too.
		const [mine] = host.all("RCTScrollView")[0] ?? [];
		expect(host.scrolls.filter(([tag]) => tag === mine)).toEqual([]);
	});
});
