/**
 * What an app has beyond its window and the elements in it, for it to choose:
 * “features” in its `desktop.json`, those of ../../Cargo.toml. What it does not
 * list is not in its executable.
 */
import { relative } from "node:path";

/** Each with the file in js/ that an app imports to use it, if it does. */
export const FEATURES = {
	atlas: "@c9up/atlas",
	chronos: "@c9up/chronos",
	files: "files.ts",
	login: "login.ts",
	/** `fetch`, `WebSocket`, images in https. */
	network: null,
	notifications: "notifications.ts",
	picker: "picker.ts",
	/** The module OrbitSecureStore, which an app names itself. */
	"secure-store": null,
	"single-instance": null,
	spellcheck: null,
	sqlite: "sqlite.ts",
	tray: "tray.ts",
	updates: "updates.ts",
};

/** What has another with it. */
const BRINGS = { atlas: ["chronos"], updates: ["network"] };

/**
 * Those that the app uses and does not list, from what esbuild says it bundled:
 * better said now than by the app, once it runs.
 */
export function missing(listed, inputs, root) {
	const has = new Set(listed.flatMap((name) => [name, ...(BRINGS[name] ?? [])]));
	const from = (path) => relative(root, path).replaceAll("\\", "/");
	const used = new Set();
	for (const [importer, { imports }] of Object.entries(inputs)) {
		// These share code, and run.ts brings some to every app.
		if (from(importer).startsWith("js/")) continue;
		for (const { path } of imports) used.add(from(path));
	}
	const uses = (file) =>
		file.startsWith("@")
			? [...used].some((path) => path.includes(`node_modules/${file}/`))
			: used.has(`js/${file}`);
	return Object.keys(FEATURES).filter(
		(name) => FEATURES[name] && !has.has(name) && uses(FEATURES[name]),
	);
}
