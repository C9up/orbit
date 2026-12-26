/** An app's `desktop.json`: what it is called, and what it is made of. */
import { existsSync, readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { FEATURES } from "./features.mjs";

const TEXTS = ["name", "id", "version", "publisher", "entry", "css", "icon"];
const OTHERS = ["description", "category", "homepage", "email", "assets", "background", "updates", "updatesKey"];
const NUMBERS = ["width", "height"];
/** freedesktop's main categories. */
const CATEGORIES =
	"AudioVideo Audio Video Development Education Game Graphics Network Office Science Settings System Utility".split(
		" ",
	);

/** As src/updates.rs has it: this machine is trusted without TLS. */
const isSafe = (address) => {
	const { protocol, hostname } = URL.parse(address) ?? {};
	const here = ["127.0.0.1", "localhost"].includes(hostname);
	return protocol === "https:" || (protocol === "http:" && here);
};

/** What the app opens: “files”, a list of kinds. */
function checkKinds(kinds, bad) {
	if (!Array.isArray(kinds) || kinds.length === 0)
		throw bad("“files” must be a list");
	const taken = new Set();
	for (const kind of kinds) {
		const { name, type, extensions, ...others } = kind ?? {};
		const [other] = Object.keys(others);
		if (other) throw bad(`“files”: “${other}” is not known`);
		if (!isLine(name)) throw bad("“files”: “name” must be a line of text");
		if (typeof type !== "string" || !/^[a-z]+\/[a-z0-9][a-z0-9.+-]{0,126}$/.test(type))
			throw bad("“files”: “type” must read as text/plain");
		if (!Array.isArray(extensions) || extensions.length === 0)
			throw bad("“files”: “extensions” must be a list");
		for (const extension of extensions) {
			if (typeof extension !== "string" || !/^[a-z0-9][a-z0-9_+-]{0,31}$/.test(extension))
				throw bad("“files”: an extension must read as txt");
			if (taken.has(extension)) throw bad(`“files”: “${extension}” is there twice`);
			taken.add(extension);
		}
	}
}

function checkFeatures(features, bad) {
	const known = Object.keys(FEATURES);
	const wrong = Array.isArray(features)
		? features.find((name) => !known.includes(name))
		: "";
	if (wrong !== undefined)
		throw bad(`“features” must be a list of: ${known.join(", ")}`);
}

/** They go in the systems' own files, a line each. */
const isLine = (value) =>
	typeof value === "string" &&
	value.trim() !== "" &&
	![...value].some((c) => c < " " || c === "\x7f");

/** Read and check it. Paths in it are from its folder. */
export function config(path) {
	const said = JSON.parse(readFileSync(path, "utf8"));
	const bad = (why) => new Error(`${path}: ${why}`);
	const known = [...TEXTS, ...OTHERS, ...NUMBERS, "files", "features", "frame"];
	for (const [key, value] of Object.entries(said)) {
		if (!known.includes(key)) throw bad(`“${key}” is not known`);
		if (key === "files") checkKinds(value, bad);
		else if (key === "frame") {
			if (typeof value !== "boolean") throw bad("“frame” must be true or false");
		} else if (key === "features") checkFeatures(value, bad);
		else if (NUMBERS.includes(key)) {
			if (!(Number.isInteger(value) && value > 0 && value < 10000))
				throw bad(`“${key}” must be a size in dp`);
		} else if (!isLine(value))
			throw bad(`“${key}” must be a line of text`);
	}
	for (const key of TEXTS) if (!said[key]) throw bad(`“${key}” is missing`);
	if (!/^[A-Za-z][\w-]*(\.[A-Za-z0-9][\w-]*)+$/.test(said.id) || said.id.length > 128)
		throw bad("“id” must read as com.example.app");
	if (!/^\d{1,5}\.\d{1,5}\.\d{1,5}$/.test(said.version))
		throw bad("“version” must read as 1.2.3");
	if (/[<>:"/\\|?*]|\.$/.test(said.name))
		throw bad("“name” holds what a file's name cannot");
	if (!said.updates !== !said.updatesKey)
		throw bad("“updates” and “updatesKey” go together");
	for (const [key, feature] of [["files", "picker"], ["updates", "updates"]])
		if (said[key] && !said.features?.includes(feature))
			throw bad(`“${key}” needs “${feature}” in “features”`);
	if (said.updates && !isSafe(said.updates))
		throw bad("“updates” must be an https:// address");
	if (said.updatesKey && !/^[A-Za-z0-9+/]{43}=$/.test(said.updatesKey))
		throw bad("“updatesKey” must be the key that package-key.mjs printed");
	if (said.background && !/^#[0-9a-f]{6}$/i.test(said.background))
		throw bad("“background” must read as #1a2b3c");
	const category = said.category ?? "Utility";
	if (!CATEGORIES.includes(category))
		throw bad(`“category” must be one of ${CATEGORIES.join(", ")}`);
	const from = (file) => resolve(dirname(path), file);
	const paths = Object.fromEntries(
		["entry", "css", "icon", "assets"]
			.filter((key) => said[key])
			.map((key) => [key, from(said[key])]),
	);
	for (const [key, file] of Object.entries(paths))
		if (!existsSync(file)) throw bad(`“${key}”: there is no ${file}`);
	const slug = said.name
		.normalize("NFD")
		.replace(/\p{M}/gu, "")
		.toLowerCase()
		.replace(/[^a-z0-9]+/g, "-")
		.replace(/^-+|-+$/g, "");
	return {
		background: "#ffffff",
		width: 420,
		height: 760,
		description: said.name,
		frame: true,
		files: [],
		features: [],
		...said,
		...paths,
		category,
		/** A name for files and commands. */
		slug: slug.length > 1 ? slug : said.id.toLowerCase().replaceAll("_", "-"),
	};
}
