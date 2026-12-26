/** Notes in windows of their own, a menu bar, and an icon by the clock. */
import { component, each, html, signal } from "@c9up/aurora/core";
import { colorScheme, overlay, windowSize } from "../../src/index.js";
import { focus } from "../js/keyboard.js";
import { menuBar } from "../js/menubar.js";
import { notify } from "../js/notifications.js";
import { run } from "../js/run.js";
import { tray } from "../js/tray.js";
import { type AppWindow, mainWindow, openWindow } from "../js/window.js";

interface Note {
	id: number;
	text: ReturnType<typeof signal<string>>;
	window: AppWindow | null;
}

const BUTTON =
	"rounded bg-indigo-600 px-3 py-1.5 text-sm font-medium text-white hover:bg-indigo-500";

let last = 0;
const notes = signal<Note[]>([]);
const said = signal("Nothing yet");
const wrap = signal(true);
const keep = signal(false);
const stay = signal(true);

const nameOf = (note: Note) => note.text().split("\n")[0] || `Note ${note.id}`;

const CONTROL =
	"size-8 items-center justify-center rounded text-slate-600 hover:bg-black/10";

/** What the system's title bar does, for a window without it. */
const TitleBar = component(
	({ note, window }: { note: Note; window: AppWindow }) => {
		const pinned = signal(false);
		return html`
		<div data-window-drag class="flex h-9 items-center gap-1 bg-amber-200 px-2">
			<span class="flex-1 text-sm font-medium">${() => nameOf(note)}</span>
			<button class=${CONTROL} aria-label="Keep on top" aria-pressed=${pinned} @click=${() => {
				pinned(!pinned());
				window.setAlwaysOnTop(pinned());
			}}>${() => (pinned() ? "●" : "○")}</button>
			<button class=${CONTROL} aria-label="Minimize" @click=${() => window.minimize()}>–</button>
			<button class=${CONTROL} aria-label="Maximize" @click=${() => window.toggleMaximize()}>
				<div class=${() => (window.maximized() ? "size-2.5 border-2 border-slate-600" : "size-3 border border-slate-600")}></div>
			</button>
			<button class=${CONTROL} aria-label="Close" @click=${() => {
				if (!keep() || !note.text()) window.close();
			}}>×</button>
		</div>
	`;
	},
);

const Editor = component(({ note }: { note: Note }) => {
	const ask = () => {
		const close = overlay(
			() => html`
				<div class="flex h-full items-center justify-center bg-black/40">
					<div role="dialog" aria-modal="true" class="gap-3 rounded-lg bg-white p-4">
						<p class="text-slate-900">Empty this note?</p>
						<button class=${BUTTON} @click=${() => {
							note.text("");
							close();
						}}>Empty it</button>
						<button class="text-sm text-slate-600" @click=${() => close()}>Keep it</button>
					</div>
				</div>
			`,
		);
	};
	return html`
		<div class="flex-1 gap-3 p-4 sm:bg-amber-50">
			<textarea
				id=${`note-${note.id}`}
				class="flex-1 rounded border border-slate-300 p-2 focus:border-indigo-500"
				placeholder="Write here"
				.value=${note.text}
				@input=${(event: { target: { value: string } }) =>
					note.text(event.target.value)}
			></textarea>
			<div class="flex-row items-center justify-between">
				<button class=${BUTTON} @click=${ask}>Empty…</button>
				<span class="text-xs text-slate-500">
					${() => `${windowSize().width} × ${windowSize().height}`}
				</span>
			</div>
		</div>
	`;
});

function show(note: Note): void {
	if (note.window && !note.window.closed) {
		note.window.focus();
		return;
	}
	note.window = openWindow(
		(window) => html`${TitleBar({ note, window })}${Editor({ note })}`,
		{
			title: `Note ${note.id}`,
			frame: false,
			width: 360,
			height: 300,
			minWidth: 240,
			minHeight: 180,
			remember: "note",
			// An empty one has nothing to lose; a written one can be kept open.
			onClose: () => !keep() || !note.text(),
		},
	);
	focus(`note-${note.id}`);
}

/** In five seconds: time to look at something else. */
function remind(): void {
	said("In five seconds…");
	setTimeout(() => {
		notify({
			title: "Your notes",
			body: `${notes().length} notes & counting`,
			tag: "reminder",
			actions: [{ id: "later", label: "Later" }],
			onClick: (action) =>
				action === "later" ? remind() : said("Back from the notification"),
			onClose: () => said("The notification was dismissed"),
		}).then(
			() => said("Shown"),
			(error: Error) => said(error.message),
		);
	}, 5000);
}

function add(): void {
	last += 1;
	const note: Note = { id: last, text: signal(""), window: null };
	notes([...notes(), note]);
	show(note);
}

/** The app goes on without its window. */
function byTheClock(): void {
	tray(() => ({
		title: `${notes().length} notes`,
		items: [
			{ role: "show" },
			{ label: "New note", run: add },
			{ label: "Show texts", checked: wrap(), run: () => wrap(!wrap()) },
			{
				label: "Notes",
				items: notes().map((note) => ({
					label: nameOf(note),
					run: () => show(note),
				})),
			},
			{ label: "Remind me", run: remind },
			"separator",
			{ role: "quit" },
		],
		keepRunning: stay(),
	}));
}

const App = component(() => {
	menuBar(() => [
		{
			label: "File",
			items: [
				{ label: "New note", shortcut: "Mod+N", run: add },
				{
					label: "Open",
					items: notes().map((note) => ({
						label: nameOf(note),
						run: () => show(note),
					})),
				},
				"separator",
				{ role: "close" },
				{ role: "quit" },
			],
		},
		{
			label: "Edit",
			items: [
				{ role: "undo" },
				{ role: "redo" },
				"separator",
				{ role: "cut" },
				{ role: "copy" },
				{ role: "paste" },
				{ role: "selectAll" },
			],
		},
		{
			label: "View",
			items: [
				{ label: "Show texts", checked: wrap(), run: () => wrap(!wrap()) },
				{
					label: "Keep written notes open",
					checked: keep(),
					run: () => keep(!keep()),
				},
				{
					label: "Stay by the clock",
					checked: stay(),
					run: () => stay(!stay()),
				},
				{
					label: "Busy for 3 s",
					run: () => {
						const until = Date.now() + 3000;
						while (Date.now() < until);
						said("Busy no more");
					},
				},
				{
					label: "Rename the window",
					run: () => mainWindow.setTitle("Renamed"),
				},
				{
					label: "Dark menus",
					checked: colorScheme() === "dark",
					run: () => colorScheme(colorScheme() === "dark" ? "light" : "dark"),
				},
			],
		},
	]);
	return html`
		<div class="flex-1 gap-4 p-6">
			<h1 class="text-2xl font-bold">Notes</h1>
			<button class=${BUTTON} @click=${add}>New note</button>
			<button class=${BUTTON} @click=${remind}>Remind me</button>
			<input class="rounded border border-slate-300 p-2" placeholder="Search" />
			<div class="gap-2">
				${each(
					notes,
					(note) => note.id,
					(item) => {
						const note = item();
						return html`
						<button class="items-start rounded border border-slate-200 p-3 hover:bg-slate-50" @click=${() => show(note)}>
							<span class="font-medium">${() => nameOf(note)}</span>
							${() => (wrap() ? html`<span class="text-sm text-slate-500">${note.text}</span>` : "")}
						</button>
					`;
					},
				)}
			</div>
			<p class="text-sm text-slate-500">${said}</p>
			<p class="text-sm">Made with <a class="text-indigo-600 underline" href="https://github.com/C9up/orbit">orbit</a>.</p>
		</div>
	`;
});

run(() => html`${App({})}`);
byTheClock();
mainWindow.setMinSize(300, 360);
