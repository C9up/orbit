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
import { StandardFile } from "../../src/web/blob.js";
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
	info?: FileInfo | null;
}

type Content = { text: string } | { base64: string };

interface NativePicker {
	opened(): Chosen[];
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

/**
 * A `File` of the user's as the web has them, its bytes read only when asked:
 * what `pickFiles` gives and `@drop` has in `event.dataTransfer.files`. In a
 * `FormData` it is sent without crossing to JS, and
 * `URL.createObjectURL` gives its address for `<img src>`.
 */
export class UserFile extends StandardFile {
	readonly #file: PickedFile;
	readonly #size: number;
	readonly uri: string;

	constructor(chosen: Chosen) {
		super([], chosen.name, {
			type: typeOf(chosen.name),
			lastModified: chosen.info?.modified ?? 0,
		});
		this.#file = new PickedFile(chosen);
		this.#size = chosen.info?.size ?? 0;
		this.uri = this.#file.uri;
	}

	/** Where it is, to show the user. */
	get path(): string {
		return this.#file.path;
	}

	override get size(): number {
		return this.#size;
	}

	override async bytes(): Promise<Uint8Array> {
		return this.#file.readBytes();
	}

	override async arrayBuffer(): Promise<ArrayBuffer> {
		const { buffer, byteOffset, byteLength } = await this.bytes();
		return buffer.slice(byteOffset, byteOffset + byteLength) as ArrayBuffer;
	}

	override async text(): Promise<string> {
		return new StandardFile([await this.bytes()], this.name).text();
	}

	override slice(): never {
		throw new TypeError(
			"a file of the user is not in memory: slice its arrayBuffer()",
		);
	}
}

/** The types an `<input accept>` most often names, by extension. */
const TYPES: { readonly [extension: string]: string } = {
	avif: "image/avif",
	bmp: "image/bmp",
	gif: "image/gif",
	heic: "image/heic",
	ico: "image/x-icon",
	jpeg: "image/jpeg",
	jpg: "image/jpeg",
	png: "image/png",
	svg: "image/svg+xml",
	tif: "image/tiff",
	tiff: "image/tiff",
	webp: "image/webp",
	aac: "audio/aac",
	flac: "audio/flac",
	m4a: "audio/mp4",
	mp3: "audio/mpeg",
	oga: "audio/ogg",
	ogg: "audio/ogg",
	wav: "audio/wav",
	avi: "video/x-msvideo",
	mkv: "video/x-matroska",
	mov: "video/quicktime",
	mp4: "video/mp4",
	mpeg: "video/mpeg",
	webm: "video/webm",
	css: "text/css",
	csv: "text/csv",
	html: "text/html",
	js: "text/javascript",
	md: "text/markdown",
	txt: "text/plain",
	xml: "text/xml",
	doc: "application/msword",
	docx: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
	gz: "application/gzip",
	json: "application/json",
	pdf: "application/pdf",
	ppt: "application/vnd.ms-powerpoint",
	pptx: "application/vnd.openxmlformats-officedocument.presentationml.presentation",
	rtf: "application/rtf",
	xls: "application/vnd.ms-excel",
	xlsx: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
	zip: "application/zip",
};

function typeOf(name: string): string {
	const extension = /\.([^.]+)$/.exec(name)?.[1]?.toLowerCase() ?? "";
	return Object.hasOwn(TYPES, extension) ? (TYPES[extension] ?? "") : "";
}

/**
 * The extensions an `accept` list lets through; none when it names a type
 * whose extensions are not known: the dialog then shows every file.
 */
export function extensionsOf(accept: string): string[] {
	const found = new Set<string>();
	for (const part of accept.toLowerCase().split(",")) {
		const pattern = part.trim();
		if (pattern === "") continue;
		if (pattern.startsWith(".")) {
			found.add(pattern.slice(1));
			continue;
		}
		const known = Object.entries(TYPES).filter(([, type]) =>
			pattern.endsWith("/*")
				? type.startsWith(pattern.slice(0, -1))
				: type === pattern,
		);
		if (known.length === 0) return [];
		for (const [extension] of known) found.add(extension);
	}
	return [...found];
}

/** What `<input type="file">` does in a browser; none when the user cancels. */
export async function pickFiles(
	options: { accept?: string; multiple?: boolean; title?: string } = {},
): Promise<UserFile[]> {
	const extensions = extensionsOf(options.accept ?? "");
	const chosen = await native().open({
		title: options.title,
		multiple: options.multiple === true,
		filters:
			extensions.length > 0 ? [{ name: options.accept ?? "", extensions }] : [],
	});
	return chosen?.map((file) => new UserFile(file)) ?? [];
}

let onFiles: ((files: PickedFile[]) => void) | null = null;
let listening = false;

/**
 * The user opens files with the app: double-clicked, or given on its command
 * line. `heard` gets those it was started with at once, then each time the
 * others, in the app already open. One `heard` at a time: the last one given.
 * Which files the system offers it for is in `desktop.json`.
 */
export function onOpenFiles(heard: (files: PickedFile[]) => void): void {
	onFiles = heard;
	if (!listening) {
		listening = true;
		native().addListener("opened", handOpened);
	}
	// Once the caller is done: it may not be ready yet.
	queueMicrotask(handOpened);
}

function handOpened(): void {
	const files = native().opened();
	if (files.length > 0) onFiles?.(files.map((file) => new PickedFile(file)));
}

/** @internal The files dropped on the window, as src/picker.rs says them. */
export function droppedFiles(described: unknown): UserFile[] {
	return (described as Chosen[]).map((file) => new UserFile(file));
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
