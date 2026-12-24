/** Run `Intl`'s suite in the built executable. It opens a window. */
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { bytecode } from "./bytecode.mjs";
import { suite } from "./suite.mjs";

const root = join(import.meta.dirname, "..");
const dist = join(root, "tests", "dist");
mkdirSync(dist, { recursive: true });
const app = await bytecode({
	entryPoints: [join(root, "tests", "intl.ts")],
	outfile: join(dist, "intl.js"),
});
process.exit((await suite([app])) ? 0 : 1);
