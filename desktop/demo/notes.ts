/** Notes kept in a local database by atlas, exported to a file and imported
 * from one the user chooses: closed and opened again, the app finds them. Its
 * icon by the clock has it opened at login. */
import { openDatabase } from "@c9up/atlas/orbit";
import { BaseModel, Column, PrimaryKey } from "@c9up/atlas/orm";
import { BaseSchema } from "@c9up/atlas/schema";
import { component, each, html, signal } from "@c9up/aurora/core";
import { openAtLogin, opensAtLogin } from "../js/login.js";
import {
	onOpenFiles,
	openFile,
	type PickedFile,
	saveFile,
} from "../js/picker.js";
import { run } from "../js/run.js";
import { tray } from "../js/tray.js";
import { checkForUpdate, type Update } from "../js/updates.js";

const TEXT = [{ name: "Text", extensions: ["txt"] }];
const BUTTON = "px-3 py-1 border border-slate-300 rounded-md";

class Note extends BaseModel {
	@PrimaryKey() declare id: number;
	@Column() declare text: string;
}

class CreateNotes extends BaseSchema {
	up() {
		// Those of the demo before it used atlas are there already.
		this.schema.createTableIfNotExists("notes", (table) => {
			table.increments("id");
			table.text("text").notNullable();
		});
	}
	down() {
		this.schema.dropTable("notes");
	}
}

const database = openDatabase("notes.db", {
	migrations: { "001_notes": CreateNotes },
});

const Notes = component(() => {
	const notes = signal<Note[]>([]);
	const draft = signal("");
	const status = signal("Opening…");
	const update = signal<Update | null>(null);
	const atLogin = signal(opensAtLogin());

	const attempt = (work: () => Promise<string>) =>
		work().then(
			(done) => status(done),
			(error: Error) => status(error.message),
		);
	const load = async () => {
		await database;
		notes(await Note.query().orderBy("id", "desc").exec());
		return `${notes().length} notes`;
	};
	const add = async () => {
		const text = draft().trim();
		if (text === "") return "Type a note, then Enter";
		draft("");
		await database;
		await Note.create({ text });
		return load();
	};
	const remove = async (note: Note) => {
		await note.delete();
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
		return file === null ? "Import cancelled" : importOne(file);
	};
	const importOne = async (file: PickedFile) => {
		const lines = (await file.readText()).split(/\r?\n/);
		const texts = lines
			.map((line) => line.trim())
			.filter((line) => line !== "");
		await database;
		await Note.createMany(texts.map((text) => ({ text })));
		await load();
		return `Imported ${texts.length} notes from ${file.name}`;
	};
	const renew = async (found: Update) => {
		if (!found.installs) {
			await found.open();
			return "The new version is in your browser";
		}
		status("Downloading…");
		await found.download((received, total) =>
			status(`Downloading… ${Math.floor((received / total) * 100)} %`),
		);
		found.restart();
		return "Restarting…";
	};
	const toggleLogin = async () => {
		openAtLogin(!atLogin(), { hidden: true });
		atLogin(opensAtLogin());
		return atLogin() ? "Opens at login, by the clock" : "Opens when asked to";
	};
	tray(() => ({
		title: `${notes().length} notes`,
		items: [
			{ role: "show" },
			{
				label: "Open at login",
				checked: atLogin(),
				run: () => attempt(toggleLogin),
			},
			"separator",
			{ role: "quit" },
		],
	}));
	attempt(load);
	// Opened with the app: a text file double-clicked.
	onOpenFiles((files) =>
		attempt(async () => {
			let done = "";
			for (const file of files) done = await importOne(file);
			return done;
		}),
	);
	// Packaged without updates, or offline: there is none to offer.
	checkForUpdate().then(update, () => {});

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
		${() => {
			const found = update();
			return found
				? html`<button class="px-3 py-2 rounded-md bg-blue-600"
					@click=${() => attempt(() => renew(found))}>
					<p class="text-sm text-white">Update to ${found.version}</p>
				</button>`
				: "";
		}}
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
					<div class="px-2 py-1" @click=${() => attempt(() => remove(note()))}>
						<p class="text-sm text-blue-600">Delete</p>
					</div>
				</div>`,
		)}</div>
	</div>`;
});

run(Notes);
