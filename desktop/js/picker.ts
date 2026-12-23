/**
 * The system's Open and Save As dialogs, and the user's files chosen in them,
 * on the native module OrbitPicker (src/picker.rs):
 *
 *     const file = await openFile({
 *       filters: [{ name: "Text", extensions: ["txt"] }],
 *     });
 *     if (file !== null) show(await file.readText());
 *
 * `null` when the user cancels. A file can be used until the app closes. A
 * failure is an `Error` with a `code`: those of files.ts,
 * `E_ORBIT_FILES_TOO_LARGE`, `E_ORBIT_PICKER_BUSY` when a dialog is already
 * open, `E_ORBIT_PICKER_UNAVAILABLE` when the system has none.
 */
import { nativeModule } from "../../src/modules.js";
import { base64ToBytes, bytesToBase64 } from "../../src/web/base64.js";
import { type FileInfo, fileUri } from "./files.js";

/** A kind of file the user can keep to, as `{ name: "Text", extensions: ["txt"] }`. */
export interface FileFilter {
	name: string;
	extensions: string[];
}

export interface OpenOptions {
	title?: string;
	filters?: FileFilter[];
}

export interface SaveOptions extends OpenOptions {
	/** The name proposed. */
	name?: string;
}

interface Chosen {
	id: number;
	name: string;
	path: string;
}

type Content = { text: string } | { base64: string };

interface NativePicker {
	open(options: OpenOptions & { multiple: boolean }): Promise<Chosen[] | null>;
	save(options: SaveOptions): Promise<Chosen[] | null>;
	readText(id: number): Promise<string>;
	readBytes(id: number): Promise<string>;
	write(id: number, content: Content): Promise<void>;
	info(id: number): Promise<FileInfo | null>;
}

const native = () => nativeModule<NativePicker>("OrbitPicker");

export class PickedFile {
	readonly #id: number;
	readonly name: string;
	/** Where it is, to show the user. */
	readonly path: string;

	constructor(chosen: Chosen) {
		this.#id = chosen.id;
		this.name = chosen.name;
		this.path = chosen.path;
	}

	/** The file's address, for `<img src>`. */
	get uri(): string {
		return fileUri(this.path);
	}

	/** The file's text, which must be UTF-8. */
	async readText(): Promise<string> {
		return native().readText(this.#id);
	}

	async readBytes(): Promise<Uint8Array> {
		const base64 = await native().readBytes(this.#id);
		return base64ToBytes(base64) ?? new Uint8Array();
	}

	/** Replace the file, or make it. */
	async writeText(text: string): Promise<void> {
		await native().write(this.#id, { text });
	}

	async writeBytes(bytes: Uint8Array): Promise<void> {
		await native().write(this.#id, { base64: bytesToBase64(bytes) });
	}

	/** `null` when it is not there: not saved yet, or gone. */
	async info(): Promise<FileInfo | null> {
		return (await native().info(this.#id)) ?? null;
	}
}

export async function openFile(
	options: OpenOptions = {},
): Promise<PickedFile | null> {
	const chosen = await native().open({ ...options, multiple: false });
	return chosen?.[0] ? new PickedFile(chosen[0]) : null;
}

export async function openFiles(
	options: OpenOptions = {},
): Promise<PickedFile[] | null> {
	const chosen = await native().open({ ...options, multiple: true });
	return chosen?.map((file) => new PickedFile(file)) ?? null;
}

/**
 * Ask where to save. Nothing is written yet: that is `writeText` or
 * `writeBytes`. The user has agreed to replace a file that is there.
 */
export async function saveFile(
	options: SaveOptions = {},
): Promise<PickedFile | null> {
	const [chosen] = (await native().save(options)) ?? [];
	return chosen ? new PickedFile(chosen) : null;
}
