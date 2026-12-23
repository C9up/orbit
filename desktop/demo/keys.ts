/** The keyboard: tabs and a floating menu the arrows move in, and shortcuts. */
import { component, html, signal } from "@c9up/aurora/core";
import {
	type KeyPress,
	onPressOutside,
	overlay,
	type Place,
	watchBox,
} from "../../src/index.js";
import { focus, shortcut } from "../js/keyboard.js";
import { run } from "../js/run.js";

const TABS = ["Messages", "Files", "Settings"];
const ACTIONS = ["Rename", "Duplicate", "Delete"];

/** Where an arrow, Home or End goes from `at`, round the ends; null for others. */
function step(
	key: string,
	at: number,
	count: number,
	[back, on]: [string, string],
): number | null {
	if (key === back) return (at + count - 1) % count;
	if (key === on) return (at + 1) % count;
	if (key === "Home") return 0;
	return key === "End" ? count - 1 : null;
}

const App = component(() => {
	const tab = signal(0);
	const open = signal(false);
	const said = signal("Nothing yet");
	const chat = signal("");

	shortcut("Mod+S", () => said("Saved"));
	shortcut("Mod+K", () => focus("chat"));
	for (const [index] of TABS.entries())
		shortcut(`Mod+${index + 1}`, () => tab(index));

	const onTabs = (event: KeyPress) => {
		const next = step(event.key, tab(), TABS.length, [
			"ArrowLeft",
			"ArrowRight",
		]);
		if (next === null) return;
		event.preventDefault();
		tab(next);
		focus(`tab-${next}`);
	};

	let row = 0;
	// The menu floats under its button, above what follows, and stays there
	// when the window changes; a press anywhere else closes it.
	const show = () => {
		row = 0;
		const at = signal<Place | null>(null);
		const stops = [
			watchBox("more", (box) =>
				at(box && { x: box.x, y: box.y + box.height + 4, width: box.width }),
			),
			overlay(menu, { at }),
			onPressOutside(["more", "menu"], () => close(false)),
		];
		hide = () => {
			for (const stop of stops) stop();
		};
		open(true);
		focus("action-0");
	};
	let hide = () => {};
	const close = (back = true) => {
		hide();
		open(false);
		if (back) focus("more");
	};
	const menu = () =>
		html`<div id="menu" role="menu" class="flex flex-col p-1 bg-white border border-slate-300 rounded-md" @keydown=${onMenu}>${ACTIONS.map(
			(
				name,
				index,
			) => html`<div role="menuitem" tabindex="-1" id=${`action-${index}`}
				class="px-3 py-2 rounded-sm hover:bg-slate-100 focus:bg-blue-100" @click=${() => {
					said(name);
					close();
				}}><p class="text-sm">${name}</p></div>`,
		)}</div>`;
	const onMenu = (event: KeyPress) => {
		if (event.key === "Escape") return close();
		if (event.key === "Tab") event.preventDefault();
		const next = step(event.key, row, ACTIONS.length, ["ArrowUp", "ArrowDown"]);
		if (next === null) return;
		event.preventDefault();
		row = next;
		focus(`action-${next}`);
	};
	const onChat = (event: KeyPress) => {
		if (event.key !== "Enter" || event.shiftKey) return;
		event.preventDefault();
		said(`Sent: ${event.target.value}`);
		chat("");
	};

	return html`<div class="flex flex-col h-full p-4 gap-4 bg-slate-50">
		<div role="tablist" class="flex gap-1" @keydown=${onTabs}>${TABS.map(
			(name, index) => html`<div role="tab" id=${`tab-${index}`}
				aria-selected=${() => String(tab() === index)} tabindex=${() => (tab() === index ? "0" : "-1")}
				class=${() => `px-3 py-2 rounded-md ${tab() === index ? "bg-blue-600 text-white" : "bg-slate-200 hover:bg-slate-300"}`}
				@click=${() => tab(index)}><p class="text-sm">${name}</p></div>`,
		)}</div>
		<p class="text-sm">Showing: ${() => TABS[tab()]}</p>
		<button id="more" aria-expanded=${() => String(open())} class="px-4 py-2 bg-slate-200 hover:bg-slate-300 rounded-md"
			@click=${() => (open() ? close() : show())}><p class="text-sm">Actions</p></button>
		<label for="chat" class="text-sm font-medium">Message: Enter sends, Shift+Enter breaks the line</label>
		<textarea id="chat" rows="3" class="px-3 py-2 text-sm bg-white border border-slate-300 rounded-md"
			.value=${chat} @input=${(e: { target: { value: string } }) => chat(e.target.value)} @keydown=${onChat}></textarea>
		<div aria-live="polite"><p class="text-sm text-slate-500">${said}</p></div>
	</div>`;
});

run(App);
