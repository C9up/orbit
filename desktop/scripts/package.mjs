/**
 * Build an app and what installs it, from its `desktop.json`:
 *
 *     node scripts/package.mjs path/to/desktop.json [--out=DIR]
 *
 * On Linux a .deb and an AppImage, on Windows an installer, on a Mac a .dmg.
 * `--formats=deb,appimage,nsis,dmg` says which; `--exe=FILE` packages an
 * executable built elsewhere, as Windows' installer can be made on Linux.
 */
import { mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { app as compile, executable as build, root, styles } from "./app.mjs";
import { config } from "./package/config.mjs";
import { ico, read, sizes } from "./package/icons.mjs";
import { appImage, deb } from "./package/linux.mjs";
import { dmg } from "./package/mac.mjs";
import { installer } from "./package/windows.mjs";

const FORMATS = { deb, appimage: appImage, nsis: installer, dmg };
const USUAL = { linux: "deb,appimage", win32: "nsis", darwin: "dmg" };

async function executableOf(app, icon, work) {
	const table = styles(app.css, work);
	const bytecode = await compile(app.entry, join(work, "app.js"), table);
	const [png] = [...sizes(icon, [256]).values()];
	const [shown, shell] = [join(work, "icon.png"), join(work, "icon.ico")];
	writeFileSync(shown, png);
	writeFileSync(shell, ico(icon));
	return build({
		ORBIT_APP: bytecode,
		ORBIT_ASSETS: app.assets ?? "",
		ORBIT_APP_ID: app.id,
		ORBIT_APP_NAME: app.name,
		ORBIT_APP_VERSION: app.version,
		ORBIT_APP_PUBLISHER: app.publisher,
		ORBIT_APP_WIDTH: String(app.width),
		ORBIT_APP_HEIGHT: String(app.height),
		ORBIT_APP_ICON: shown,
		ORBIT_APP_ICO: shell,
		// Another Linux has another ICU.
		ORBIT_STATIC_ICU: "1",
	});
}

const { values, positionals } = parseArgs({
	allowPositionals: true,
	options: {
		out: { type: "string", default: join(root, "dist") },
		formats: { type: "string", default: USUAL[process.platform] ?? "" },
		exe: { type: "string" },
	},
});
if (positionals.length !== 1)
	throw new Error("usage: package.mjs path/to/desktop.json [--out=DIR]");
const app = config(resolve(positionals[0]));
const formats = values.formats.split(",").filter(Boolean);
const unknown = formats.find((name) => !Object.hasOwn(FORMATS, name));
if (unknown || !formats.length)
	throw new Error(`formats: ${Object.keys(FORMATS).join(", ")}`);
const icon = read(readFileSync(app.icon));
// Made anew each time, under target/.
const work = join(root, "target", "package", app.id);
rmSync(work, { recursive: true, force: true });
mkdirSync(work, { recursive: true });
const out = resolve(values.out);
mkdirSync(out, { recursive: true });

const executable = values.exe
	? resolve(values.exe)
	: await executableOf(app, icon, work);
const { size } = statSync(executable);
const cache = join(root, "target", "package-cache");
for (const name of formats) {
	const given = { app, executable, icon, size, work, out, cache };
	const file = await FORMATS[name](given);
	const mb = (statSync(file).size / 1e6).toFixed(1);
	console.log(`${basename(file)}  ${mb} MB`);
}
console.log(`in ${out}`);
