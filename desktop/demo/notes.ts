/** Notes kept in a local database, exported to a file and imported from one
 * the user chooses: closed and opened
 * again, the app finds them. */
import { component, each, html, signal } from "@c9up/aurora/core";
import { openFile, saveFile } from "../js/picker.js";
import { run } from "../js/run.js";
import { openDatabase } from "../js/sqlite.js";

const TEXT = [{ name: "Text", extensions: ["txt"] }];
const BUTTON = "px-3 py-1 border border-slate-300 rounded-md";

interface Note {
	id: number;
	text: string;
}

const database = openDatabase("notes.db", {
	migrations: [
		"CREATE TABLE notes (id INTEGER PRIMARY KEY, text TEXT NOT NULL)",
	],
});

const Notes = component(() => {
	const notes = signal<Note[]>([]);
	const draft = signal("");
	const status = signal("Opening…");

	const attempt = (work: () => Promise<string>) =>
		work().then(
			(done) => status(done),
			(error: Error) => status(error.message),
		);
	const load = async () => {
		const db = await database;
		notes(await db.query<Note>("SELECT id, text FROM notes ORDER BY id DESC"));
		return `${notes().length} notes`;
	};
	const add = async () => {
		const text = draft().trim();
		if (text === "") return "Type a note, then Enter";
		draft("");
		const db = await database;
		await db.execute("INSERT INTO notes (text) VALUES (?)", [text]);
		return load();
	};
	const remove = async (id: number) => {
		const db = await database;
		await db.execute("DELETE FROM notes WHERE id = ?", [id]);
		return load();
	};
	const save = async () => {
		const file = await saveFile({ name: "notes.txt", filters: TEXT });
		if (file === null) return "Export cancelled";
		const text = notes().map((note) => `${note.text}\n`);
		await file.writeText(text.join(""));
		return `Exported ${notes().length} notes to ${file.name}`;
	};
	const importFrom = async () => {
		const file = await openFile({ filters: TEXT });
		if (file === null) return "Import cancelled";
		const lines = (await file.readText()).split(/\r?\n/);
		const texts = lines
			.map((line) => line.trim())
			.filter((line) => line !== "");
		const db = await database;
		await db.runInTransaction(
			texts.map((text) => ({
				sql: "INSERT INTO notes (text) VALUES (?)",
				params: [text],
			})),
		);
		await load();
		return `Imported ${texts.length} notes from ${file.name}`;
	};
	attempt(load);

	return html`<div class="flex flex-col h-full p-4 gap-3 bg-slate-50">
		<div class="flex items-center justify-between">
			<p class="text-lg font-semibold">Notes</p>
			<div class="flex gap-2">
				<button class=${BUTTON} @click=${() => attempt(importFrom)}>
					<p class="text-sm">Import…</p>
				</button>
				<button class=${BUTTON} @click=${() => attempt(save)}>
					<p class="text-sm">Export…</p>
				</button>
			</div>
		</div>
		<input class="px-3 py-2 text-sm text-slate-900 bg-white border border-slate-300 rounded-md"
			placeholder="A note, then Enter" .value=${draft}
			@input=${(e: { target: { value: string } }) => draft(e.target.value)}
			@keydown=${(e: { key?: string }) => e.key === "Enter" && attempt(add)} />
		<p class="text-sm text-slate-500">${status}</p>
		<div class="flex-1 min-h-0 overflow-y-auto">${each(
			notes,
			(note: Note) => note.id,
			(note: () => Note) =>
				html`<div class="flex items-center justify-between py-2 gap-3">
					<p class="flex-1 text-sm">${() => note().text}</p>
					<div class="px-2 py-1" @click=${() => attempt(() => remove(note().id))}>
						<p class="text-sm text-blue-600">Delete</p>
					</div>
				</div>`,
		)}</div>
	</div>`;
});

run(Notes);
