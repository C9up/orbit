import { html, signal } from "@c9up/aurora/core";
import { afterEach, describe, expect, it } from "vitest";
import { useDroppedFiles } from "../../src/commit.js";
import { mount, revealEnd, useHost } from "../../src/index.js";
import { StandardURL } from "../../src/url.js";
import { StandardFormData } from "../../src/web/formData.js";
import { FakeHost } from "./fakeHost.js";

class DesktopHost extends FakeHost {
	readonly semantics = true;
	readonly states = true;
}

function show(template: Parameters<typeof mount>[0]) {
	const host = new DesktopHost();
	useHost(host);
	const root = mount(template, { viewport: { width: 400, height: 800 } });
	const at = (id: string) =>
		[...host.nodes].find(
			([, { props }]) => (props.semantics as { id?: string })?.id === id,
		)?.[0] ?? -1;
	const send = (id: string | null, type: string, data = "", x = 0, y = 0) =>
		host.handler?.(id === null ? 0 : at(id), type, x, y, data);
	return { host, root, at, send };
}

afterEach(() => useDroppedFiles(() => []));

describe("files dragged over the window", () => {
	it("enter and leave an element once, whatever is under them in it", () => {
		const said: string[] = [];
		const on = (name: string) => (event: { type: string }) =>
			void said.push(`${name} ${event.type}`);
		const { send } = show(
			html`<div id="out" @dragenter=${on("out")} @dragleave=${on("out")}>
				<div id="in" @dragenter=${on("in")} @dragleave=${on("in")}></div>
			</div>`,
		);
		send("in", "topDrag");
		send("in", "topDrag");
		send("out", "topDrag");
		send(null, "topDrag");
		expect(said.splice(0)).toEqual([
			"out dragenter",
			"in dragenter",
			"in dragleave",
			"out dragleave",
		]);
	});

	it("are given to what they are dropped on, then to what holds it", () => {
		useDroppedFiles((names) =>
			(names as string[]).map((name) => new File([], name)),
		);
		const said: unknown[] = [];
		const { send } = show(
			html`<div @drop=${() => said.push("above")}>
				<div id="zone" @dragleave=${() => said.push("left")} @drop=${(
					event: DragEvent,
				) => {
					event.preventDefault();
					event.stopPropagation();
					const files = [...(event.dataTransfer?.files ?? [])];
					said.push(
						files.map((file) => file.name),
						event.clientX,
					);
				}}></div><div id="plain"></div>
			</div>`,
		);
		send("zone", "topDrag");
		send("zone", "topDrop", '["a.txt","b.txt"]', 12, 5);
		expect(said.splice(0)).toEqual(["left", ["a.txt", "b.txt"], 12]);
		send("plain", "topDrop", "[]");
		expect(said).toEqual(["above"]);
	});
});

it("files pasted in a field are the app's, when it asks for them", () => {
	useDroppedFiles((names) =>
		(names as string[]).map((name) => new File([], name)),
	);
	const said: string[] = [];
	const { send, host } = show(
		html`<div><input id="takes" @paste=${(event: ClipboardEvent) => {
			for (const item of event.clipboardData?.items ?? [])
				said.push(`${item.kind} ${item.getAsFile()?.name}`);
		}}><input id="not"></div>`,
	);
	send("takes", "topPaste", '["image.png"]');
	expect(said).toEqual(["file image.png"]);
	const fields = [...host.nodes.values()].filter(
		({ viewName }) => viewName === "OrbitTextInput",
	);
	expect(fields.map(({ props }) => props.takesFiles)).toEqual([
		true,
		undefined,
	]);
});

describe("a file of the user", () => {
	const file = Object.assign(new File([], "a.png", { type: "image/png" }), {
		uri: "file:///home/me/a.png",
	});

	it("shows by its own address, and is sent from there", () => {
		expect(StandardURL.createObjectURL(file)).toBe(file.uri);
		const form = new StandardFormData();
		form.append("one", file as never);
		form.append("two", file as never, "b.png");
		expect(form.get("one")).toBe(file);
		expect(form.get("two")).toEqual({
			uri: file.uri,
			name: "b.png",
			type: "image/png",
		});
	});
});

it("a wheel with Ctrl says where the pointer is", () => {
	const said: unknown[] = [];
	const { send } = show(
		html`<div @wheel=${(event: WheelEvent) => said.push([event.deltaY, event.ctrlKey, event.metaKey, event.pageX])}><div id="in"></div></div>`,
	);
	send("in", "topWheel", '{"pageX":7,"pageY":8,"ctrlKey":true}', 0, -40);
	expect(said).toEqual([[-40, true, false, 7]]);
});

it("a sideways wheel goes to the nearest element that listens", () => {
	const said: unknown[] = [];
	const { send } = show(
		html`<div @wheel=${() => said.push("above")}>
			<div @wheel=${(event: WheelEvent) => said.push([event.deltaX, event.deltaY])}><div id="in"></div></div>
		</div>`,
	);
	send("in", "topWheel", "", 30, 2);
	expect(said).toEqual([[30, 2]]);
});

it("revealEnd scrolls what scrolls in an element, once laid out", async () => {
	const log = signal("a");
	const { host } = show(
		html`<div id="log"><div class="overflow-y-auto"><p>${log}</p></div></div>`,
	);
	const [scroller] = host.all("RCTScrollView")[0] ?? [];
	revealEnd("log");
	revealEnd("nothing");
	expect(host.scrolls).toEqual([]);
	log("a b");
	await new Promise((done) => setTimeout(done, 0));
	expect(host.scrolls).toEqual([[scroller, 0, true]]);
});
