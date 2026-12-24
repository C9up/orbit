import { each, html, signal } from "@c9up/aurora/core";
import { Exception } from "@c9up/flare";
import { describe, expect, it } from "vitest";
import {
	colorScheme,
	colorToArgb,
	MotionValue,
	mount,
	unknownClasses,
	useHost,
	useStyles,
} from "../../src/index.js";
import { FakeHost } from "./fakeHost.js";

const viewport = { width: 400, height: 800 };

function setup(): FakeHost {
	const host = new FakeHost();
	useHost(host);
	return host;
}

function codeOf(fn: () => unknown): string {
	try {
		fn();
	} catch (error) {
		if (error instanceof Exception) return error.code ?? "no code";
		throw error;
	}
	return "none";
}

/** The props of the first host node of `viewName` whose props match `where`. */
function propsOf(
	host: FakeHost,
	viewName: string,
	where: (props: Record<string, unknown>) => boolean = () => true,
): Record<string, unknown> {
	const found = host.all(viewName).find(([, n]) => where(n.props));
	if (!found) throw new Error(`no ${viewName}`);
	return found[1].props;
}

describe("the app's style table", () => {
	it("reads box and text styles from the app's Tailwind build", () => {
		const host = setup();
		mount(
			html`<div class="p-4 px-2 mt-1 gap-3 w-16 h-2 rounded-lg font-semibold text-xl text-white bg-violet-500 border border-white/30 items-center justify-between self-start"><p>x</p></div>`,
			{ viewport },
		);
		expect(propsOf(host, "RCTView", (p) => p.width === 64)).toMatchObject({
			paddingVertical: 16,
			paddingHorizontal: 8,
			marginTop: 4,
			gap: 12,
			width: 64,
			height: 8,
			borderRadius: 10,
			backgroundColor: colorToArgb("#8e51ff"),
			borderWidth: 1,
			borderColor: colorToArgb("rgba(255, 255, 255, 0.302)"),
			alignItems: "center",
			justifyContent: "space-between",
			alignSelf: "flex-start",
		});
		// Text styles are inherited by the text inside, as CSS does.
		expect(propsOf(host, "RCTText")).toMatchObject({
			fontWeight: "600",
			fontSize: 20,
			color: colorToArgb("#ffffff"),
		});
	});

	it("reads shadows, backdrop blur, positions and translucent colours", () => {
		const host = setup();
		mount(
			html`<div><div class="shadow-lg backdrop-blur-xl absolute top-0 left-4 inset-x-0 bg-slate-900/40"><p class="text-white/80">x</p></div></div>`,
			{ viewport },
		);
		const box = propsOf(host, "RCTView", (p) => p.position === "absolute");
		expect(box).toMatchObject({
			shadowX: 0,
			shadowY: 10,
			shadowBlur: 15,
			shadowSpread: -3,
			shadowColor: colorToArgb("rgba(0, 0, 0, 0.102)"),
			backdropBlur: 24,
			top: 0,
			// left-4 comes after inset-x-0 in Tailwind's output: it wins, as in a browser.
			left: 16,
			right: 0,
			backgroundColor: colorToArgb("rgba(15, 23, 43, 0.4)"),
		});
		expect(propsOf(host, "RCTText").color).toBe(
			colorToArgb("rgba(255, 255, 255, 0.8)"),
		);
	});

	it("draws Tailwind's linear gradients, over the background colour", () => {
		const host = setup();
		mount(
			html`<div><div class="h-6 bg-white bg-linear-to-b from-red-500 to-blue-500"></div><div class="h-7 bg-linear-to-br from-white via-red-500 via-40% to-black"></div><div class="h-8 -bg-linear-45 from-red-500 from-10% to-blue-500"></div><div class="h-9 bg-linear-to-r from-red-500 bg-none"></div></div>`,
			{ viewport },
		);
		const gradient = (height: number) =>
			propsOf(host, "RCTView", (p) => p.height === height).backgroundGradient as
				| string
				| undefined;
		const down = propsOf(host, "RCTView", (p) => p.height === 24);
		expect(down.backgroundColor).toBe(colorToArgb("#ffffff"));
		const red = colorToArgb("#fb2c36") >>> 0;
		const blue = colorToArgb("#2b7fff") >>> 0;
		// `in oklab`: eight steps between the two stops.
		const stops = (gradient(24) ?? "").split(" ");
		expect(stops.slice(0, 5)).toEqual(["180", "0", "0", `${red}`, "0"]);
		expect(stops.slice(-2)).toEqual([`${blue}`, "1"]);
		expect(stops).toHaveLength(3 + 2 * 9);
		const corner = (gradient(28) ?? "").split(" ");
		expect(corner.slice(1, 3)).toEqual(["1", "1"]);
		expect(corner).toContain(`${colorToArgb("#fb2c36") >>> 0}`);
		expect(corner[corner.indexOf(`${red}`) + 1]).toBe("0.4");
		// calc(45deg * -1), and the from position.
		const tilted = (gradient(32) ?? "").split(" ");
		expect(tilted.slice(0, 5)).toEqual(["-45", "0", "0", `${red}`, "0.1"]);
		expect(gradient(36)).toBeUndefined();
	});

	it("redraws a gradient when a variant changes its stops", async () => {
		const host = setup();
		mount(
			html`<div><div class="h-10 bg-linear-to-b from-red-500 dark:from-black to-blue-500"></div></div>`,
			{ viewport },
		);
		const first = () =>
			String(
				propsOf(host, "RCTView", (p) => p.height === 40).backgroundGradient,
			).split(" ")[3];
		expect(first()).toBe(`${colorToArgb("#fb2c36") >>> 0}`);
		colorScheme("dark");
		await Promise.resolve();
		expect(first()).toBe(`${colorToArgb("#000000") >>> 0}`);
		colorScheme("light");
	});

	it("collects the classes the stylesheet does not have", () => {
		setup();
		mount(html`<div class="p-2 bg-nope-500 not-a-class"></div>`, { viewport });
		expect(unknownClasses.has("bg-nope-500")).toBe(true);
		expect(unknownClasses.has("not-a-class")).toBe(true);
		expect(unknownClasses.has("p-2")).toBe(false);
	});

	it("applies an attribute variant, and follows the attribute", async () => {
		const host = setup();
		const state = signal("unchecked");
		mount(
			html`<div><div data-state="${state}" class="h-4 bg-white data-[state=checked]:bg-primary"><span>x</span></div></div>`,
			{ viewport },
		);
		const view = () => propsOf(host, "RCTView", (p) => p.height === 16);
		expect(view().backgroundColor).toBe(colorToArgb("#ffffff"));
		state("checked");
		await Promise.resolve();
		expect(view().backgroundColor).toBe(colorToArgb("#171717"));
	});

	it("takes the dark scheme's values, and dark: variants", async () => {
		const host = setup();
		mount(html`<div><div class="h-5 bg-primary dark:border-2"></div></div>`, {
			viewport,
		});
		const view = () => propsOf(host, "RCTView", (p) => p.height === 20);
		expect(view()).toMatchObject({ backgroundColor: colorToArgb("#171717") });
		expect(view().borderWidth).toBeUndefined();
		colorScheme("dark");
		await Promise.resolve();
		expect(view()).toMatchObject({
			backgroundColor: colorToArgb("#e5e5e5"),
			borderWidth: 2,
		});
		colorScheme("light");
	});

	it("shares a style between elements alike, and keeps apart what tells them apart", async () => {
		const host = setup();
		const state = signal("unchecked");
		mount(
			html`<div><div class="h-4 bg-white data-[state=checked]:bg-primary"></div><div data-state="${state}" class="h-4 bg-white data-[state=checked]:bg-primary"></div><div class="text-green-600"><span class="text-sm">a</span></div><div class="text-slate-500"><span class="text-sm">b</span></div><div class="h-5 bg-primary dark:border-2"></div><div class="h-5 bg-primary dark:border-2"></div></div>`,
			{ viewport },
		);
		const backgrounds = () =>
			host
				.all("RCTView")
				.filter(([, n]) => n.props.height === 16)
				.map(([, n]) => n.props.backgroundColor);
		const colorOf = (shown: string) =>
			host.all("RCTText").find(([tag]) => host.text(tag) === shown)?.[1].props
				.color;
		const borders = () =>
			host
				.all("RCTView")
				.filter(([, n]) => n.props.height === 20)
				.map(([, n]) => n.props.borderWidth);
		const white = colorToArgb("#ffffff");
		expect(backgrounds()).toEqual([white, white]);
		// Same classes, another inherited colour.
		expect(colorOf("a")).toBe(colorToArgb("#00a63e"));
		expect(colorOf("b")).toBe(colorToArgb("#62748e"));

		// An attribute one of them has: only that one changes.
		state("checked");
		await Promise.resolve();
		expect(backgrounds()).toEqual([white, colorToArgb("#171717")]);

		// The scheme: every element alike follows it.
		colorScheme("dark");
		await Promise.resolve();
		expect(borders()).toEqual([2, 2]);
		colorScheme("light");
		await Promise.resolve();
		// Cleared on both.
		expect(borders()).toEqual([null, null]);
	});

	it("matches an ancestor (group-*), the children (*:) and descendants ([&_svg]:)", async () => {
		const host = setup();
		const open = signal("closed");
		mount(
			html`<div class="group *:min-h-6" data-open="${open}"><div class="h-7 group-data-[open=yes]:hidden"></div><div class="[&_svg]:size-4"><svg viewBox="0 0 1 1"><path d="M0 0h1" /></svg></div></div>`,
			{ viewport },
		);
		const hidden = () => propsOf(host, "RCTView", (p) => p.height === 28);
		expect(hidden().display).toBeUndefined();
		expect(hidden().minHeight).toBe(24);
		expect(propsOf(host, "OrbitVector")).toMatchObject({
			width: 16,
			height: 16,
		});
		open("yes");
		await Promise.resolve();
		expect(hidden().display).toBe("none");
	});

	it("hides what has the hidden attribute, a flex box too", () => {
		const hidden = signal(true);
		const host = new FakeHost();
		useHost(host);
		const root = mount(
			html`<div><div class="h-7 flex" ?hidden=${() => hidden()}></div></div>`,
			{ viewport },
		);
		const display = () =>
			propsOf(host, "RCTView", (p) => p.height === 28).display;
		expect(display()).toBe("none");
		hidden(false);
		root.flush();
		expect(display()).not.toBe("none");
	});

	it("matches a previous sibling (peer-*), and a viewport width (sm:)", () => {
		const host = setup();
		mount(
			html`<div><div class="peer" data-x="on"></div><div class="h-9 peer-data-[x=on]:w-10 sm:w-12"></div></div>`,
			{ viewport: { width: 400, height: 800 } },
		);
		expect(propsOf(host, "RCTView", (p) => p.height === 36).width).toBe(40);
		const wide = setup();
		mount(html`<div><div class="h-9 sm:w-12"></div></div>`, {
			viewport: { width: 700, height: 800 },
		});
		expect(propsOf(wide, "RCTView", (p) => p.height === 36).width).toBe(48);
	});

	it("matches what an element contains (has-*): children, descendants, and as they change", async () => {
		const host = setup();
		const footer = signal(false);
		const state = signal("closed");
		mount(
			html`<div><div class="h-11 has-[>svg]:gap-5"><svg viewBox="0 0 1 1"><path d="M0 0h1" /></svg></div><div class="h-12 has-[>svg]:gap-5"><div><svg viewBox="0 0 1 1"><path d="M0 0h1" /></svg></div></div><div class="h-13 pb-4 has-data-[slot=footer]:pb-0"><div>${() => (footer() ? html`<div data-slot="footer"></div>` : null)}</div></div><div class="h-14 has-data-[state=open]:w-10 has-[:focus-visible]:w-12"><div data-state="${state}"></div></div></div>`,
			{ viewport },
		);
		const box = (h: number) => propsOf(host, "RCTView", (p) => p.height === h);
		// `>`: a child, not a grandchild.
		expect(box(44).gap).toBe(20);
		expect(box(48).gap).toBeUndefined();
		// Any descendant, followed as it comes and goes.
		expect(box(52).paddingBottom).toBe(16);
		const before = host.batches.length;
		footer(true);
		await Promise.resolve();
		// The footer and the parent's new padding go to the host together.
		expect(host.batches.length).toBe(before + 1);
		// pb-0: back to the default, sent as null.
		expect(box(52).paddingBottom ?? 0).toBe(0);
		footer(false);
		await Promise.resolve();
		expect(box(52).paddingBottom).toBe(16);
		// A child's attribute, followed; a state orbit does not see never holds.
		expect(box(56).width).toBeUndefined();
		state("open");
		await Promise.resolve();
		expect(box(56).width).toBe(40);
	});

	it("matches empty content and updates text and child changes", async () => {
		const host = setup();
		const message = signal("");
		const child = signal(false);
		mount(
			html`<div class="flex gap-4"><div class="empty:hidden">${message}</div><div class="empty:hidden"></div><div class="empty:hidden"> </div><div class="empty:hidden">${() => (child() ? html`<span>message</span>` : null)}</div></div>`,
			{ viewport },
		);
		const emptyViews = () =>
			host.all("RCTView").filter(([, node]) => node.props.display === "none");
		expect(emptyViews()).toHaveLength(3);
		const beforeMessage = host.batches.length;
		message("message");
		await Promise.resolve();
		expect(host.batches.length).toBe(beforeMessage + 1);
		expect(emptyViews()).toHaveLength(2);
		const beforeChild = host.batches.length;
		child(true);
		await Promise.resolve();
		expect(host.batches.length).toBe(beforeChild + 1);
		expect(emptyViews()).toHaveLength(1);
	});

	it("matches a group or a peer by what it contains (group-has-*, peer-has-*)", () => {
		const host = setup();
		mount(
			html`<div><div class="group/field"><div data-slot="icon"></div><div class="h-11 group-has-[[data-slot=icon]]/field:w-10"></div></div><div class="group/field"><div class="h-12 group-has-[[data-slot=icon]]/field:w-10"></div></div><div class="peer"><div class="on"></div></div><div class="h-13 peer-has-[.on]:w-12"></div></div>`,
			{ viewport },
		);
		const box = (h: number) => propsOf(host, "RCTView", (p) => p.height === h);
		expect(box(44).width).toBe(40);
		expect(box(48).width).toBeUndefined();
		expect(box(52).width).toBe(48);
	});

	it("matches an element by its place among its siblings (first:, last:, odd:, nth-*), as a list changes", async () => {
		const host = setup();
		const rows = signal<readonly number[]>([1, 2, 3]);
		const heights = ["", "h-1", "h-2", "h-3"];
		mount(
			html`<div>
				<div><div class="h-9 first:w-1 last:w-2"></div><div class="h-10 first:w-1 last:w-2 nth-last-2:w-3"></div><p class="h-11 last:w-2 nth-[3]:pb-4 first-of-type:mt-1">x</p></div>
				<div>${each(
					rows,
					(n) => n,
					(n) =>
						html`<div class="${heights[n()]} first:w-1 last:w-2 odd:pb-4 nth-of-type-2:w-3"></div>`,
				)}</div>
			</div>`,
			{ viewport },
		);
		const view = (h: number) => propsOf(host, "RCTView", (p) => p.height === h);
		expect(view(36).width).toBe(4);
		expect(view(40).width).toBe(12);
		const text = propsOf(host, "RCTText", (p) => p.height === 44);
		expect(text).toMatchObject({ width: 8, paddingBottom: 16, marginTop: 4 });
		const row = (n: number) => {
			const p = view(n * 4);
			return [p.width ?? null, p.paddingBottom ?? 0];
		};
		expect([row(1), row(2), row(3)]).toEqual([
			[4, 16],
			[12, 0],
			[8, 16],
		]);
		// Moved: each row sees its new place.
		rows([3, 1, 2]);
		await Promise.resolve();
		expect([row(3), row(1), row(2)]).toEqual([
			[4, 16],
			[12, 0],
			[8, 16],
		]);
		// Alone: first and last at once, the later rule winning as in CSS.
		rows([2]);
		await Promise.resolve();
		expect(row(2)).toEqual([8, 16]);
	});

	it("reads the grid: tracks, placement and alignment (grid-*, col-*, row-*, place-*)", () => {
		const host = setup();
		mount(
			html`<div>
				<div class="h-11 grid grid-cols-[auto_1fr] gap-x-2 justify-items-center">
					<div class="h-1 row-span-2 justify-self-end"></div>
					<div class="h-2 col-start-2"></div>
				</div>
				<div class="h-12 inline-grid grid-cols-3 grid-rows-[auto_minmax(4rem,1fr)] auto-rows-min grid-flow-col-dense place-items-center">
					<div class="h-3 col-span-2 -col-end-1"></div>
					<div class="h-4 col-[1/-1] row-start-1 place-self-start"></div>
				</div>
				<div class="h-13 grid grid-cols-[repeat(auto-fill,minmax(8rem,1fr))] grid-rows-[fit-content(10rem)_12%] place-content-between"></div>
				<div class="h-14 grid grid-cols-[[full-start]_1fr] grid-rows-none"></div>
			</div>`,
			{ viewport },
		);
		const view = (h: number) => propsOf(host, "RCTView", (p) => p.height === h);
		const tracks = (v: unknown) => JSON.parse(String(v));
		const alert = view(44);
		expect(alert).toMatchObject({
			display: "grid",
			columnGap: 8,
			justifyItems: "center",
		});
		expect(tracks(alert.gridTemplateColumns)).toEqual(["auto", "1fr"]);
		expect(alert.flexDirection).toBeUndefined();
		expect(view(4)).toMatchObject({
			gridRowStart: "span 2",
			gridRowEnd: "span 2",
			justifySelf: "flex-end",
		});
		// A grid item does not shrink as a flex item does.
		expect(view(4).flexShrink).toBeUndefined();
		expect(view(8)).toMatchObject({ gridColumnStart: 2 });
		expect(view(8).gridColumnEnd).toBeUndefined();

		const three = view(48);
		expect(three).toMatchObject({
			display: "grid",
			gridAutoFlow: "column dense",
			alignItems: "center",
			justifyItems: "center",
		});
		expect(tracks(three.gridTemplateColumns)).toEqual([
			{ repeat: 3, tracks: [{ min: 0, max: "1fr" }] },
		]);
		expect(tracks(three.gridTemplateRows)).toEqual([
			"auto",
			{ min: 64, max: "1fr" },
		]);
		expect(tracks(three.gridAutoRows)).toEqual(["min-content"]);
		expect(view(12)).toMatchObject({
			gridColumnStart: "span 2",
			gridColumnEnd: -1,
		});
		expect(view(16)).toMatchObject({
			gridColumnStart: 1,
			gridColumnEnd: -1,
			gridRowStart: 1,
			alignSelf: "flex-start",
			justifySelf: "flex-start",
		});

		const fill = view(52);
		expect(tracks(fill.gridTemplateColumns)).toEqual([
			{ repeat: "auto-fill", tracks: [{ min: 128, max: "1fr" }] },
		]);
		expect(tracks(fill.gridTemplateRows)).toEqual([{ fit: 160 }, "12%"]);
		expect(fill).toMatchObject({
			alignContent: "space-between",
			justifyContent: "space-between",
		});
		// Named lines are not read: the box stays a grid, with implicit tracks.
		const named = view(56);
		expect(named.display).toBe("grid");
		expect(named.gridTemplateColumns).toBeUndefined();
		expect(named.gridTemplateRows).toBeUndefined();
	});

	it("lays a link, a label or a span out as a container when its class is flex (bug 043)", () => {
		const icon = () =>
			html`<svg viewBox="0 0 24 24" class="size-6"><path d="M0 0h24v24z"/></svg>`;
		for (const template of [
			html`<div><a href="/x" class="flex items-center font-semibold">${icon()}RADAR</a></div>`,
			html`<div><a class="flex items-center font-semibold">${icon()}RADAR</a></div>`,
			html`<div><label class="flex items-center font-semibold">${icon()}RADAR</label></div>`,
			html`<div><span class="inline-flex items-center font-semibold">${icon()}RADAR</span></div>`,
			html`<div>before <span class="flex items-center font-semibold">${icon()}RADAR</span></div>`,
		]) {
			const host = setup();
			mount(template, { viewport });
			expect(
				propsOf(host, "RCTView", (p) => p.alignItems === "center"),
			).toMatchObject({ flexDirection: "row" });
			expect(host.all("OrbitVector")).toHaveLength(1);
			// The text inside keeps the style of the element.
			expect(
				propsOf(host, "RCTText", (p) => p.fontWeight !== undefined),
			).toMatchObject({ fontWeight: "600" });
		}
	});

	it("composes the variables classes share: leading over text size, shrink in a flex row", () => {
		const host = setup();
		mount(
			html`<div class="flex"><p class="text-sm leading-tight">a</p><p class="text-sm">b</p><div class="h-1 hover:bg-primary"></div></div>`,
			{ viewport },
		);
		const [tight, plain] = host.all("RCTText").map(([, n]) => n.props);
		expect(tight).toMatchObject({ fontSize: 14, lineHeight: 14 * 1.25 });
		expect(plain?.lineHeight).toBeCloseTo(20, 1);
		// A flex item shrinks, as in CSS; nothing is hovered on a touch screen.
		const bar = propsOf(host, "RCTView", (p) => p.height === 4);
		expect(bar).toMatchObject({ flexShrink: 1 });
		expect(bar.backgroundColor).toBeUndefined();
	});

	it("reads the flex, size, border, text and fit properties orbit draws", () => {
		const host = setup();
		mount(
			html`<div class="flex flex-col flex-wrap items-start content-center justify-end">
				<div class="h-11 flex-1 basis-1/2 shrink-0 grow self-end relative overflow-hidden aspect-video min-w-0 max-w-sm mx-auto border-t-2 border-dashed rounded-t-md opacity-50"></div>
				<div class="h-12 flex-none fixed inset-0 border-none border-4"></div>
				<div class="h-13 flex-auto w-screen max-h-dvh my-2 ps-3 pe-1 py-0.5 gap-x-2 gap-y-4"></div>
				<p class="italic font-mono tracking-tight text-center leading-6 text-start">t</p>
				<img class="h-14 object-cover" src="https://cdn.example.com/a.jpg" />
				<input class="h-15 placeholder:text-muted-foreground field-sizing-content" />
			</div>`,
			{ viewport },
		);
		const view = (h: number) => propsOf(host, "RCTView", (p) => p.height === h);
		expect(
			propsOf(host, "RCTView", (p) => p.flexWrap === "wrap"),
		).toMatchObject({
			flexDirection: "column",
			alignItems: "flex-start",
			alignContent: "center",
			justifyContent: "flex-end",
		});
		expect(view(44)).toMatchObject({
			flexGrow: 1,
			flexShrink: 0,
			flexBasis: "50%",
			alignSelf: "flex-end",
			position: "relative",
			overflow: "hidden",
			aspectRatio: 16 / 9,
			minWidth: 0,
			maxWidth: 384,
			marginHorizontal: "auto",
			borderTopWidth: 2,
			opacity: 0.5,
		});
		expect(view(48)).toMatchObject({
			flexGrow: 0,
			flexShrink: 0,
			position: "absolute",
			top: 0,
			left: 0,
			borderWidth: 0,
		});
		expect(view(52)).toMatchObject({
			flexGrow: 1,
			width: 400,
			maxHeight: 800,
			marginVertical: 8,
			paddingLeft: 12,
			paddingRight: 4,
			paddingVertical: 2,
			rowGap: 16,
			columnGap: 8,
		});
		expect(propsOf(host, "RCTText")).toMatchObject({
			fontStyle: "italic",
			fontFamily: "monospace",
			letterSpacing: -0.4,
			textAlign: "left",
			lineHeight: 24,
		});
		expect(propsOf(host, "OrbitImage")).toMatchObject({ objectFit: "cover" });
		expect(propsOf(host, "OrbitTextInput")).toMatchObject({
			placeholderColor: colorToArgb("#737373"),
			fieldSizing: "content",
		});
	});

	it("draws no side of a border that has no style", () => {
		const host = setup();
		mount(html`<div class="h-3 border-none border-t-2"></div>`, { viewport });
		const view = propsOf(host, "RCTView", (p) => p.height === 12);
		expect(view.borderWidth).toBe(0);
		expect(view.borderTopWidth).toBeUndefined();
	});

	it("applies the base layer: the border token, and the page's background and text on the root", () => {
		const host = setup();
		mount(html`<div class="h-3 border"></div><p>x</p>`, { viewport });
		expect(propsOf(host, "RCTView", (p) => p.height === 12)).toMatchObject({
			borderWidth: 1,
			borderColor: colorToArgb("#e5e5e5"),
		});
		expect(propsOf(host, "RCTView", (p) => p.flex === 1).backgroundColor).toBe(
			colorToArgb("#ffffff"),
		);
		expect(propsOf(host, "RCTText").color).toBe(colorToArgb("#0a0a0a"));
	});

	it("makes no box of the white space between slots in a flex container", () => {
		const host = setup();
		mount(
			html`<div class="flex gap-2">
				${html`<p>a</p>`}
				${html`<p>b</p>`}
			</div>`,
			{ viewport },
		);
		expect(host.all("RCTText").map(([tag]) => host.text(tag))).toEqual([
			"a",
			"b",
		]);
	});

	it("refuses a table it cannot read", () => {
		expect(codeOf(() => useStyles({ version: 2 }))).toBe("E_ORBIT_STYLE_TABLE");
	});
});

describe("template mapping", () => {
	it("restyles a view when a reactive class changes, and clears what left", async () => {
		const host = setup();
		const on = signal(true);
		mount(
			html`<div class="${() => (on() ? "p-4 bg-white" : "p-2")}"><p>x</p></div>`,
			{ viewport },
		);
		const view = host.all("RCTView").find(([, v]) => v.props.padding === 16);
		expect(view).toBeDefined();

		on(false);
		await Promise.resolve();

		const patch = host.batches.at(-1)?.find((op) => op[0] === "u");
		expect(patch?.[2]).toEqual({ padding: 8, backgroundColor: null });
	});

	it("restyles a text when its reactive class changes", async () => {
		const host = setup();
		const done = signal(false);
		mount(
			html`<p class="${() => (done() ? "text-green-600" : "text-slate-400")}">fait</p>`,
			{ viewport },
		);

		done(true);
		await Promise.resolve();

		const patch = host.batches.at(-1)?.find((op) => op[0] === "u");
		expect(patch?.[2]).toMatchObject({ color: colorToArgb("#00a63e") });
	});

	it("swaps a reactive template inside text, and plain arrays of values", async () => {
		const host = setup();
		const strong = signal(true);
		mount(
			html`<p>${() => (strong() ? html`<strong>a</strong>` : "b")} ${["x", 1]}</p>`,
			{ viewport },
		);
		const tag = host.all("RCTText")[0]?.[0] ?? 0;
		expect(host.text(tag)).toBe("a x1");

		strong(false);
		await Promise.resolve();

		const after = host.all("RCTText")[0]?.[0] ?? 0;
		expect(host.text(after)).toBe("b x1");
	});

	it("makes one raw text of static text and plain values, apart from a reactive slot", async () => {
		const host = setup();
		const n = signal(1);
		mount(
			html`<div><p>Ligne ${3} · série ${"b"}</p><p>Vu ${2} fois, ${() => n()} de plus</p></div>`,
			{ viewport },
		);
		const raws = () =>
			host.all("RCTRawText").map(([, node]) => String(node.props.text));
		expect(raws()).toEqual([
			"Ligne 3 · série b",
			"Vu 2 fois, ",
			"1",
			" de plus",
		]);
		n(5);
		await Promise.resolve();
		expect(raws()).toEqual([
			"Ligne 3 · série b",
			"Vu 2 fois, ",
			"5",
			" de plus",
		]);
	});

	it("decodes entities, skips comments, reads unquoted attributes and void elements", () => {
		const host = setup();
		mount(
			html`<div class=p-2><!-- note --><p>a &amp; b&nbsp;c</p><br><hr/></div>`,
			{ viewport },
		);
		const texts = host.all("RCTText").map(([tag]) => host.text(tag));
		// &nbsp; is a no-break space, as on the web.
		expect(texts).toContain("a & b\u00a0c");
		expect(host.all("RCTView").some(([, v]) => v.props.padding === 8)).toBe(
			true,
		);
	});

	it("renders nothing for null, false and empty values", () => {
		const host = setup();
		mount(html`<div>${null}${false}${""}<p>ok</p></div>`, { viewport });
		expect(host.all("RCTText").map(([tag]) => host.text(tag))).toEqual(["ok"]);
	});

	it("refuses a block element inside text, and a scroll binding that is not a motion value", () => {
		setup();
		expect(codeOf(() => mount(html`<p><div>no</div></p>`, { viewport }))).toBe(
			"E_ORBIT_BLOCK_IN_TEXT",
		);
		expect(
			codeOf(() =>
				mount(html`<div class="overflow-y-auto" scroll-y=${1}></div>`, {
					viewport,
				}),
			),
		).toBe("E_ORBIT_INVALID_SCROLL_BINDING");
		expect(
			codeOf(() => mount(html`<div motion=${1}></div>`, { viewport })),
		).toBe("E_ORBIT_INVALID_MOTION");
	});

	it("refuses a slot where aurora's scanner refuses it", () => {
		setup();
		expect(() => mount(html`<script>${"x"}</script>`, { viewport })).toThrow();
	});
});

describe("motion values", () => {
	it("sends set, stop, spring and interpolation to the host", () => {
		const host = setup();
		const v = new MotionValue(1);
		v.set(0.8);
		v.spring(1, { stiffness: 260, damping: 7 });
		v.stop();
		v.timing(10);
		const fade = v.interpolate([0, 200], [1, 0.2]);
		expect(host.motion.map((call) => call[0])).toEqual([
			"value",
			"set",
			"spring",
			"stop",
			"frames",
			"interpolate",
		]);
		expect(host.motion.at(-1)).toEqual([
			"interpolate",
			fade.tag,
			v.tag,
			[0, 200],
			[1, 0.2],
		]);
	});
});

describe("colours", () => {
	it("reads 4- and 8-digit hex and percentages, and refuses what it cannot read", () => {
		expect(colorToArgb("#fff8")).toBe((0x88 << 24) | 0xffffff);
		expect(colorToArgb("#00000080")).toBe(0x80 << 24);
		expect(colorToArgb("rgb(100%, 0%, 0%)")).toBe(-65536);
		expect(colorToArgb("rgba(0, 0, 0, 50%)")).toBe(128 << 24);
		expect(codeOf(() => colorToArgb("#12"))).toBe("E_ORBIT_INVALID_COLOR");
		expect(codeOf(() => colorToArgb("#zzz"))).toBe("E_ORBIT_INVALID_COLOR");
		expect(codeOf(() => colorToArgb("rgb(1, 2)"))).toBe(
			"E_ORBIT_INVALID_COLOR",
		);
		expect(codeOf(() => colorToArgb("rgb(a, b, c)"))).toBe(
			"E_ORBIT_INVALID_COLOR",
		);
	});
});

describe("styles and colours from data", () => {
	it("reads a long rgb( colour in linear time", () => {
		expect(colorToArgb("rgb(  1, 2, 3  )")).toBe(colorToArgb("rgb(1,2,3)"));
		const start = performance.now();
		expect(() => colorToArgb(`rgb(${" ".repeat(60000)}x`)).toThrow();
		expect(performance.now() - start).toBeLessThan(50);
	});

	it("keeps apart elements whose attribute values could spell each other's key", () => {
		useStyles({
			version: 1,
			properties: {},
			inert: [],
			rules: [
				{ class: "box", specificity: 10, declarations: [["display", "flex"]] },
				{
					class: "box",
					when: [{ attribute: "data-a", equals: "x|=y" }],
					specificity: 20,
					declarations: [["display", "none"]],
				},
				{
					class: "box",
					when: [{ attribute: "data-b", equals: "zzz" }],
					specificity: 20,
					declarations: [["opacity", "0.5"]],
				},
			],
		} as never);
		const host = setup();
		mount(
			html`<div><div class="box" data-a="x|=y"></div><div class="box" data-a="x" data-b=${"y|\u0000"}></div></div>`,
			{ viewport },
		);
		const boxes = (host.batches[0] as unknown[][])
			.filter((op) => op[0] === "c" && op[2] === "RCTView")
			.map((op) => op[3] as { display?: string });
		expect(boxes.at(-2)?.display).toBe("none");
		expect(boxes.at(-1)?.display).not.toBe("none");
	});

	it("draws a font-family in the app's own family first, else a generic one", () => {
		useStyles({
			version: 1,
			properties: {},
			inert: [],
			fonts: [
				{
					family: "Atkinson Next",
					weight: [200, 800],
					italic: false,
					src: "orbit-fonts/a.ttf",
				},
			],
			rules: [
				{
					element: "html",
					specificity: 1,
					declarations: [
						["font-family", '"Atkinson Next", system-ui, sans-serif'],
					],
				},
				...(
					[
						["font-mono", "ui-monospace, SFMono-Regular, Menlo, monospace"],
						["font-serif", "ui-serif, Georgia, serif"],
						["font-elsewhere", '"Segoe UI", Roboto'],
						["font-case", "atkinson next, serif"],
						["font-inherit", "inherit"],
					] as const
				).map(([cls, value]) => ({
					class: cls,
					specificity: 10,
					declarations: [["font-family", value]],
				})),
			],
		} as never);
		const host = setup();
		mount(
			html`<div><p>a</p><p class="font-mono">b</p><p class="font-serif">c</p><p class="font-elsewhere">d</p><p class="font-case">e</p><p class="font-inherit">f</p></div>`,
			{ viewport },
		);
		const families = host.all("RCTText").map(([, n]) => n.props.fontFamily);
		expect(families).toEqual([
			// The root's html rule, inherited.
			"Atkinson Next",
			"monospace",
			"serif",
			// Fonts the phone does not have: its default, as a browser falls back.
			"sans-serif",
			// Family names match whatever their case.
			"Atkinson Next",
			"Atkinson Next",
		]);
		expect(
			codeOf(() =>
				useStyles({
					version: 1,
					properties: {},
					inert: [],
					rules: [],
					fonts: [{}],
				}),
			),
		).toBe("E_ORBIT_STYLE_TABLE");
	});

	it("bounds what it keeps per commit and per unknown class", () => {
		useStyles({ version: 1, properties: {}, inert: [], rules: [] } as never);
		setup();
		const cls = signal("a");
		const root = mount(html`<div class=${() => cls()}></div>`, { viewport });
		for (let i = 0; i < 3000; i++) {
			cls(`u${i} v${i}`);
			root.flush();
		}
		expect(unknownClasses.size).toBeLessThanOrEqual(1024);
		expect(root.reports.length).toBeLessThanOrEqual(64);
	});
});
