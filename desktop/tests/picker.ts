/** The user's files, from the app's side. scripts/test-picker.mjs answers the
 * dialogs, by the name of their filter. */
import "../../src/hermes.js";
import { clipboard, installClipboard } from "../js/clipboard.js";
import {
	onOpenFiles,
	openFile,
	openFiles,
	type PickedFile,
	pickFiles,
	saveFile,
} from "../js/picker.js";

type Test = [name: string, run: () => Promise<void>];

function equal(actual: unknown, expected: unknown): void {
	if (JSON.stringify(actual) !== JSON.stringify(expected))
		throw new Error(
			`${JSON.stringify(actual)} is not ${JSON.stringify(expected)}`,
		);
}

async function fails(work: Promise<unknown>, code: string): Promise<void> {
	const failure = await work.then(
		() => "nothing",
		(error: unknown) =>
			Reflect.get(Object(error), "code") ?? `no code: ${error}`,
	);
	equal(failure, code);
}

const asked = (name: string) => ({ filters: [{ name, extensions: ["txt"] }] });

const tests: Test[] = [
	[
		"opened with the app: files, once",
		async () => {
			const files = await new Promise<PickedFile[]>(onOpenFiles);
			equal(
				files.map((file) => file.name),
				["été 1.txt", "b.bin"],
			);
			equal(await files[0]?.readText(), "un");
			let again = false;
			onOpenFiles(() => {
				again = true;
			});
			await new Promise((done) => setTimeout(done, 50));
			equal(again, false);
		},
	],
	[
		"open: one file, read and written back",
		async () => {
			const file = await openFile(asked("one"));
			equal(file?.name, "été 1.txt");
			equal(file?.uri.endsWith("/%C3%A9t%C3%A9%201.txt"), true);
			equal(await file?.readText(), "un");
			await file?.writeText("deux 😀");
			equal(await file?.readText(), "deux 😀");
			equal((await file?.info())?.size, 9);
		},
	],
	[
		"open: several files",
		async () => {
			const files = await openFiles(asked("many"));
			equal(
				files?.map((file) => file.name),
				["été 1.txt", "b.bin"],
			);
			equal(Array.from((await files?.[1]?.readBytes()) ?? []), [0, 255]);
			await fails(
				files?.[1]?.readText() ?? Promise.resolve(),
				"E_ORBIT_FILES_FAILED",
			);
		},
	],
	[
		"open: cancelled, one or several",
		async () => {
			equal(await openFile(asked("cancel")), null);
			equal(await openFiles(asked("cancel")), null);
			equal(await saveFile(asked("cancel")), null);
		},
	],
	[
		"save: a new file, with its extension",
		async () => {
			const file = await saveFile({ name: "new", ...asked("new") });
			equal(file?.name, "new.txt");
			equal(await file?.info(), null);
			await fails(
				file?.readText() ?? Promise.resolve(),
				"E_ORBIT_FILES_NOT_FOUND",
			);
			await file?.writeBytes(Uint8Array.from([104, 105]));
			equal(await file?.readText(), "hi");
		},
	],
	[
		"one dialog at a time, the app running meanwhile",
		async () => {
			let ticks = 0;
			const timer = setInterval(() => ticks++, 20);
			const slow = openFile(asked("slow"));
			await fails(saveFile(), "E_ORBIT_PICKER_BUSY");
			equal((await slow)?.name, "b.bin");
			clearInterval(timer);
			equal(ticks > 5, true);
		},
	],
	[
		"pickFiles: web files, whose bytes are read when asked",
		async () => {
			const files = await pickFiles({
				accept: "image/*, .many",
				multiple: true,
			});
			equal(
				files.map((file) => [file.name, file.size, file.type]),
				[
					["été 1.txt", 9, "text/plain"],
					["b.bin", 2, ""],
				],
			);
			equal(files[0] instanceof File, true);
			equal(await files[0]?.text(), "deux 😀");
			equal(
				[...new Uint8Array((await files[1]?.arrayBuffer()) ?? [])],
				[0, 255],
			);
			equal(await pickFiles({ accept: ".nil" }), []);
		},
	],
	[
		"the clipboard: written, then read back",
		async () => {
			installClipboard();
			const { navigator } = globalThis as unknown as {
				navigator: { clipboard: typeof clipboard };
			};
			await navigator.clipboard.writeText("copié 😀");
			equal(await clipboard.readText(), "copié 😀");
		},
	],
	[
		"a system without dialogs says so",
		async () => {
			equal(await openFile(asked("last")), null);
			await fails(openFile(), "E_ORBIT_PICKER_UNAVAILABLE");
			await fails(saveFile(), "E_ORBIT_PICKER_UNAVAILABLE");
		},
	],
];

async function main() {
	const results = [];
	for (const [name, run] of tests) {
		try {
			await run();
			results.push({ name, ok: true });
		} catch (error) {
			results.push({ name, ok: false, error: String(error) });
		}
	}
	console.log(`RESULTS ${JSON.stringify(results)}`);
}
main().catch((error) => console.error(error));
