/**
 * Run tests/picker.ts in the built executable. Linux: without a session bus
 * the dialogs are zenity's, and the one on the PATH here is a script that
 * answers at once. It opens a window.
 */
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { bytecode } from "./bytecode.mjs";
import { suite } from "./suite.mjs";

if (process.platform !== "linux") {
	console.error("only Linux lets a test stand in for the dialogs");
	process.exit(1);
}
const root = join(import.meta.dirname, "..");
const dist = join(root, "tests", "dist");
mkdirSync(dist, { recursive: true });
const app = await bytecode({
	entryPoints: [join(root, "tests", "picker.ts")],
	outfile: join(dist, "picker.js"),
});

const home = mkdtempSync(join(tmpdir(), "orbit-picker-"));
const bin = join(home, "bin");
mkdirSync(bin);
writeFileSync(join(home, "été 1.txt"), "un");
writeFileSync(join(home, "b.bin"), Uint8Array.from([0, 255]));
writeFileSync(
	join(bin, "zenity"),
	`#!/bin/sh
case "$*" in
*"one |"*) echo "${home}/été 1.txt" ;;
*"many |"*|*".many |"*) printf '%s\\n' "${home}/été 1.txt" "${home}/b.bin" ;;
*"new |"*--save*) echo "${home}/new" ;;
*"slow |"*) /bin/sleep 0.5; echo "${home}/b.bin" ;;
*"last |"*) /bin/rm "$0"; exit 1 ;;
*) exit 1 ;;
esac
`,
	{ mode: 0o755 },
);
// A folder is no file, and one that is gone neither.
const given = ["été 1.txt", "bin", "gone.txt", "b.bin"].map((name) =>
	join(home, name),
);
const passed = await suite([app, "--id=com.c9up.orbit.test", ...given], {
	PATH: bin,
	DBUS_SESSION_BUS_ADDRESS: `unix:path=${join(home, "no-bus")}`,
});
rmSync(home, { recursive: true });
process.exit(passed ? 0 : 1);
