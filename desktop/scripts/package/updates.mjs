/**
 * What an app reads to update itself (src/updates.rs): for each file made, a
 * manifest signed with the app's private key, to put beside it on the server.
 */
import {
	createHash,
	createPrivateKey,
	createPublicKey,
	generateKeyPairSync,
	sign,
} from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";

/** The formats, as src/updates.rs names them. */
const KINDS = { deb: "deb", appimage: "appimage", nsis: "windows", dmg: "mac" };
const ARCHITECTURES = { x64: "x86_64", arm64: "aarch64" };

const publicOf = (key) =>
	createPublicKey(key)
		.export({ format: "der", type: "spki" })
		// The key itself, after what says it is an Ed25519 one.
		.subarray(-32)
		.toString("base64");

/** Write a new private key at `path`, never over another; its public half. */
export function newKey(path) {
	const { privateKey } = generateKeyPairSync("ed25519");
	writeFileSync(path, privateKey.export({ format: "pem", type: "pkcs8" }), {
		flag: "wx",
		mode: 0o600,
	});
	return publicOf(privateKey);
}

/** Read the private key that `app.updatesKey` is the public half of. */
export function readKey(path, app) {
	const key = createPrivateKey(readFileSync(path));
	if (key.asymmetricKeyType !== "ed25519" || publicOf(key) !== app.updatesKey)
		throw new Error(`${path} is not the key of “updatesKey” (${app.name})`);
	return key;
}

/** Sign `file`, made in `format`; returns the manifest's path. */
export function manifest({ app, format, file, key, notes }) {
	const content = readFileSync(file);
	const kind = KINDS[format];
	const release = JSON.stringify({
		id: app.id,
		kind,
		version: app.version,
		notes,
		file: basename(file),
		size: content.length,
		sha256: createHash("sha256").update(content).digest("hex"),
	});
	const signature = sign(null, Buffer.from(release), key).toString("base64");
	const name = `${kind}-${ARCHITECTURES[process.arch]}.json`;
	const path = join(dirname(file), name);
	writeFileSync(path, `${JSON.stringify({ release, signature }, null, "\t")}\n`);
	return path;
}
