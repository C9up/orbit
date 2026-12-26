import assert from "node:assert/strict";
import { createPublicKey, verify } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, test } from "node:test";
import { config } from "./config.mjs";
import { FEATURES, missing } from "./features.mjs";
import { icns, ico, read, resize, sizes, write } from "./icons.mjs";
import { control, entry, glibc, kinds } from "./linux.mjs";
import { bundle, plist } from "./mac.mjs";
import { manifest, newKey, readKey } from "./updates.mjs";
import { script } from "./windows.mjs";

const folder = mkdtempSync(join(tmpdir(), "orbit-package-"));
after(() => rmSync(folder, { recursive: true }));

/** Red on the left, clear on the right. */
function halves(size) {
	const rgba = Buffer.alloc(size * size * 4);
	for (let at = 0; at < rgba.length; at += 4)
		if ((at / 4) % size < size / 2) rgba.set([255, 0, 0, 255], at);
	return { size, rgba };
}

const KEY = `${"A".repeat(43)}=`;

const APP = {
	name: 'Café "$HOME" & co',
	id: "com.example.cafe",
	version: "1.2.3",
	description: "Orders",
	publisher: "Example",
	category: "Office",
	slug: "cafe",
	files: [
		{ name: "Text", type: "text/plain", extensions: ["txt", "text"] },
		{ name: "Menu & co", type: "application/x-cafe", extensions: ["cafe"] },
	],
};

test("an icon is read, resized and written", () => {
	const icon = read(write(halves(512)));
	assert.deepEqual(icon, halves(512));
	assert.deepEqual(resize(icon, 16), halves(16));
	// The middle column holds both: half as opaque, and as red.
	const odd = resize(icon, 3).rgba.subarray(4, 8);
	assert.deepEqual([...odd.subarray(0, 3)], [255, 0, 0]);
	assert.ok(Math.abs(odd[3] - 127.5) < 1);
	assert.deepEqual([...sizes(icon, [256, 1024]).keys()], [256]);
});

test("an icon that cannot do is refused", () => {
	assert.throws(() => read(Buffer.from("GIF89a")), /not a PNG/);
	assert.throws(() => read(write(halves(128))), /needs 256/);
	const wide = Buffer.from(write(halves(256)));
	wide.writeUInt32BE(300, 16);
	assert.throws(() => read(wide), /not a square/);
});

test("the icon files hold the PNGs where they say", () => {
	const icon = halves(256);
	const windows = ico(icon);
	assert.equal(windows.readUInt16LE(4), 7);
	const last = 6 + 16 * 6;
	const at = windows.readUInt32LE(last + 12);
	assert.equal(windows[last], 0);
	assert.equal(read(windows.subarray(at)).size, 256);
	const mac = icns(icon);
	assert.equal(mac.toString("latin1", 0, 4), "icns");
	assert.equal(mac.readUInt32BE(4), mac.length);
	assert.equal(mac.toString("latin1", 8, 12), "icp4");
});

test("desktop.json is checked", () => {
	const said = {
		...{ name: "Été à la mer", id: "com.example.sea", version: "1.0.0" },
		...{ publisher: "Example", entry: "a.ts", css: "a.css", icon: "a.png" },
	};
	for (const name of ["a.ts", "a.css", "a.png"])
		writeFileSync(join(folder, name), "");
	const path = join(folder, "desktop.json");
	const checked = (more) => {
		writeFileSync(path, JSON.stringify({ ...said, ...more }));
		return config(path);
	};
	const app = checked({});
	assert.equal(app.slug, "ete-a-la-mer");
	assert.equal(app.entry, join(folder, "a.ts"));
	assert.equal(app.description, said.name);
	assert.deepEqual(app.files, []);
	assert.deepEqual(app.features, []);
	assert.equal(app.frame, true);
	assert.equal(checked({ frame: false }).frame, false);
	const opens = { features: ["picker"], files: APP.files };
	assert.deepEqual(checked(opens).files, APP.files);
	const kind = (more) => ({ files: [{ ...APP.files[0], ...more }] });
	const updates = { features: ["updates"], updatesKey: KEY };
	assert.equal(checked({ name: "海" }).slug, "com.example.sea");
	for (const [wrong, why] of [
		[{ id: "../elsewhere" }, /id/],
		[{ version: "1.0" }, /version/],
		[{ name: "a/b" }, /name/],
		[{ publisher: "a\nDepends: b" }, /publisher/],
		[{ category: "Games" }, /category/],
		[{ icon: "none.png" }, /there is no/],
		[{ width: "420" }, /width/],
		[{ frame: "no" }, /frame/],
		[{ files: "txt" }, /a list/],
		[kind({ extensions: [".txt"] }), /read as txt/],
		[kind({ extensions: ["a", "a"] }), /twice/],
		[kind({ type: "text" }), /text\/plain/],
		[kind({ name: "a\nb" }), /line of text/],
		[kind({ role: "edit" }), /not known/],
		[{ colour: "red" }, /not known/],
		[{ entry: undefined }, /missing/],
		[{ background: "white" }, /background/],
		[{ updates: "https://example.com" }, /together/],
		[{ ...updates, updates: "http://example.com" }, /https/],
		[{ ...updates, updates: "https://example.com", updatesKey: "key" }, /updatesKey/],
		[{ updates: "https://example.com", updatesKey: KEY }, /needs “updates”/],
		[{ files: APP.files }, /needs “picker”/],
		[{ features: ["trays"] }, /a list of: atlas/],
		[{ features: "tray" }, /a list of/],
	])
		assert.throws(() => checked(wrong), why);
});

test("a feature that is used and not listed is named", () => {
	const imports = (...paths) => ({ imports: paths.map((path) => ({ path })) });
	const inputs = {
		"/orbit/js/run.ts": imports("/orbit/js/picker.ts", "/orbit/js/links.ts"),
		"/app/main.ts": imports("/orbit/js/run.ts", "/orbit/js/tray.ts"),
		"/app/db.ts": imports("/app/node_modules/@c9up/atlas/dist/orm.js"),
		"/app/node_modules/@c9up/atlas/dist/orm.js": imports(
			"/app/node_modules/@c9up/chronos/dist/index.js",
		),
	};
	const lacks = (...listed) => missing(listed, inputs, "/orbit");
	assert.deepEqual(lacks(), ["atlas", "chronos", "tray"]);
	assert.deepEqual(lacks("atlas"), ["tray"]);
	assert.deepEqual(lacks("atlas", "tray"), []);
});

test("the features are those of Cargo.toml", () => {
	const cargo = readFileSync(join(import.meta.dirname, "..", "..", "Cargo.toml"), "utf8");
	const full = cargo.match(/^full = (\[.*\])$/m);
	assert.deepEqual(JSON.parse(full[1]), Object.keys(FEATURES));
});

test("Linux is told what the app is", () => {
	assert.match(entry(APP), /^Exec=cafe %F$/m);
	assert.match(entry(APP), /^MimeType=text\/plain;application\/x-cafe;$/m);
	const plain = entry({ ...APP, files: [] });
	assert.match(plain, /^Exec=cafe$/m);
	assert.ok(!plain.includes("MimeType"));
	// The system knows what a text is.
	assert.ok(!kinds(APP).includes("text/plain"));
	assert.ok(kinds(APP).includes("<comment>Menu &amp; co</comment>"));
	assert.ok(kinds(APP).includes('<glob pattern="*.cafe"/>'));
	assert.equal(kinds({ ...APP, files: [] }), null);
	assert.match(entry(APP), /^StartupWMClass=com\.example\.cafe$/m);
	assert.match(entry({ ...APP, category: "Audio" }), /=Audio;AudioVideo;$/m);
	assert.equal(glibc(Buffer.from("GLIBC_2.9\0GLIBC_2.34\0GLIBC_2.4")), "2.34");
	const said = control(APP, "amd64", "2.34", 2048);
	assert.match(said, /^Depends: libc6 \(>= 2\.34\), /m);
	assert.match(said, /^Installed-Size: 2$/m);
});

test("NSIS reads the name as it is", () => {
	const said = script(APP, {
		...{ executable: "app.exe", icon: "app.ico", file: "setup.exe", size: 1 },
	});
	assert.ok(said.includes('Name "Café $\\"$$HOME$\\" && co"'));
	assert.ok(!/[^$]\$HOME/.test(said));
	assert.ok(!/RMDir \/r/i.test(said));
	assert.ok(said.includes('shell\\open\\command" "" \'"$INSTDIR\\Café'));
	assert.ok(said.includes('DeleteRegKey HKCU "Software\\Classes\\com.example.cafe.txt"'));
});

test("an update is signed with the app's key only", () => {
	const path = join(folder, "app.key");
	const app = { ...APP, updatesKey: newKey(path) };
	assert.throws(() => newKey(path), /EEXIST/);
	assert.throws(() => readKey(path, { ...app, updatesKey: KEY }), /not the key/);
	const file = join(folder, "cafe.exe");
	writeFileSync(file, "new");
	const key = readKey(path, app);
	const made = manifest({ app, format: "nsis", file, key, notes: "Été" });
	assert.match(made, /windows-(x86_64|aarch64)\.json$/);
	const { release, signature } = JSON.parse(readFileSync(made, "utf8"));
	const signed = Buffer.from(signature, "base64");
	const text = Buffer.from(release);
	assert.ok(verify(null, text, createPublicKey(key), signed));
	const { size, version, notes } = JSON.parse(release);
	assert.deepEqual([size, version, notes], [3, "1.2.3", "Été"]);
});

test("a Mac's app is a folder it knows", () => {
	assert.ok(plist(APP).includes('<string>Café "$HOME" &amp; co</string>'));
	assert.ok(plist(APP).includes("<string>Menu &amp; co</string>"));
	assert.ok(plist(APP).includes("<array><string>txt</string><string>text</string></array>"));
	const executable = join(folder, "program");
	writeFileSync(executable, "program");
	mkdirSync(join(folder, "work"));
	const app = { ...APP, name: "Cafe" };
	const made = bundle({
		...{ app, executable, icon: halves(256), work: join(folder, "work") },
	});
	const inside = (path) => readFileSync(join(made, "Contents", path));
	assert.equal(inside("MacOS/cafe").toString(), "program");
	assert.equal(inside("Resources/app.icns").toString("latin1", 0, 4), "icns");
});
