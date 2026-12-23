/**
 * The app's own files, on the native module OrbitFiles (src/files.rs):
 *
 *     import { cache, data } from "../js/files.js";
 *     await data.writeText("notes/first.txt", "…");
 *     const text = await data.readText("notes/first.txt");
 *
 * `data` is kept until the app removes it; the system may empty `cache`.
 * Paths are names joined by `/`, relative to the folder, and cannot leave it.
 * Calls run in the order they are made. A failure is an `Error` with a `code`:
 * `E_ORBIT_FILES_NOT_FOUND`, `_INVALID_PATH` or `_FAILED`.
 */
import { nativeModule } from "../../src/modules.js";
import { base64ToBytes, bytesToBase64 } from "../../src/web/base64.js";

export interface FileInfo {
	kind: "file" | "directory";
	/** In bytes; 0 for a directory. */
	size: number;
	/** Milliseconds, as `Date.now()`. */
	modified: number;
}

export interface FileEntry extends FileInfo {
	name: string;
}

type Content = { text: string } | { base64: string };

interface NativeFiles {
	path(root: string, path: string): string;
	readText(root: string, path: string): Promise<string>;
	readBytes(root: string, path: string): Promise<string>;
	write(root: string, path: string, content: Content): Promise<void>;
	append(root: string, path: string, content: Content): Promise<void>;
	list(root: string, path: string): Promise<FileEntry[]>;
	info(root: string, path: string): Promise<FileInfo | null>;
	remove(root: string, path: string, recursive: boolean): Promise<void>;
	rename(root: string, from: string, to: string): Promise<void>;
	makeDirectory(root: string, path: string): Promise<void>;
}

const native = () => nativeModule<NativeFiles>("OrbitFiles");

/** The address of the file at `path` on the disk. */
export function fileUri(path: string): string {
	const parts = path.split(/[\\/]/);
	// C:\a is /C:/a in an address.
	if (parts[0] !== "") parts.unshift("");
	return `file://${parts.map(encodeURIComponent).join("/")}`;
}

export class Folder {
	readonly #root: "data" | "cache";

	constructor(root: "data" | "cache") {
		this.#root = root;
	}

	/**
	 * The file's address, for `<img src>`. An image is kept by its address:
	 * show a new one under a new name.
	 */
	uri(path: string): string {
		return fileUri(native().path(this.#root, path));
	}

	/** The file's text, which must be UTF-8. */
	async readText(path: string): Promise<string> {
		return native().readText(this.#root, path);
	}

	async readBytes(path: string): Promise<Uint8Array> {
		const base64 = await native().readBytes(this.#root, path);
		return base64ToBytes(base64) ?? new Uint8Array();
	}

	/**
	 * Replace the file, or make it with the folders it is in. A crash midway
	 * leaves the old one whole.
	 */
	async writeText(path: string, text: string): Promise<void> {
		await native().write(this.#root, path, { text });
	}

	async writeBytes(path: string, bytes: Uint8Array): Promise<void> {
		await native().write(this.#root, path, { base64: bytesToBase64(bytes) });
	}

	async appendText(path: string, text: string): Promise<void> {
		await native().append(this.#root, path, { text });
	}

	/** What a directory holds, by name; the folder itself without `path`. */
	async list(path = ""): Promise<FileEntry[]> {
		return native().list(this.#root, path);
	}

	/** `null` when there is nothing at `path`. */
	async info(path: string): Promise<FileInfo | null> {
		return (await native().info(this.#root, path)) ?? null;
	}

	/**
	 * Nothing happens when there is nothing at `path`. A directory that is not
	 * empty goes with `recursive` only.
	 */
	async remove(
		path: string,
		options: { recursive?: boolean } = {},
	): Promise<void> {
		await native().remove(this.#root, path, options.recursive === true);
	}

	/** Move within the folder, over the file already at `to` if any. */
	async rename(from: string, to: string): Promise<void> {
		await native().rename(this.#root, from, to);
	}

	/** With the directories it is in. Nothing happens when it exists. */
	async makeDirectory(path: string): Promise<void> {
		await native().makeDirectory(this.#root, path);
	}
}

export const data = new Folder("data");
export const cache = new Folder("cache");
