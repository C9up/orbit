/**
 * Run tests/secure.ts in the built executable against a keychain of its own:
 * GNOME Keyring on a private D-Bus. Linux, with `gnome-keyring-daemon` and
 * `dbus-run-session`. It opens a window.
 */
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { bytecode } from "./bytecode.mjs";
import { suite } from "./suite.mjs";

const HOME = "ORBIT_TEST_HOME";
if (process.platform !== "linux") {
	console.error("only Linux lets a test have a keychain of its own");
	process.exit(1);
}
if (!process.env[HOME]) {
	// Again, on a D-Bus where the only keychain is the one started here.
	const home = mkdtempSync(join(tmpdir(), "orbit-secure-"));
	const start =
		'printf test | gnome-keyring-daemon --unlock --components=secrets >/dev/null && exec "$@"';
	const { status, error } = spawnSync(
		"dbus-run-session",
		["--", "sh", "-c", start, "sh", process.execPath, import.meta.filename],
		{
			stdio: "inherit",
			env: {
				...process.env,
				[HOME]: home,
				HOME: home,
				XDG_RUNTIME_DIR: home,
				XDG_DATA_HOME: join(home, "data"),
				XDG_CACHE_HOME: join(home, "cache"),
			},
		},
	);
	rmSync(home, { recursive: true });
	if (error) console.error(error.message);
	process.exit(status ?? 1);
}

const root = join(import.meta.dirname, "..");
const dist = join(root, "tests", "dist");
mkdirSync(dist, { recursive: true });
const server = createServer((request, response) => {
	if (request.url === "/set") {
		response.setHeader("Set-Cookie", [
			"lasting=1; Max-Age=600; Path=/; HttpOnly",
			"session=2; Path=/",
		]);
	}
	response.end(request.headers.cookie ?? "");
});
await new Promise((listening) => server.listen(0, "127.0.0.1", listening));
const apps = {};
for (const run of ["first", "second", "without"]) {
	apps[run] = await bytecode({
		entryPoints: [join(root, "tests", "secure.ts")],
		outfile: join(dist, `secure-${run}.js`),
		define: {
			RUN: JSON.stringify(run),
			SERVER: JSON.stringify(`http://127.0.0.1:${server.address().port}`),
		},
	});
}
const launch = (run, env) =>
	suite([apps[run], "--id=com.c9up.orbit.test"], env);

let passed = (await launch("first")) && (await launch("second"));

const folder = join(process.env.XDG_DATA_HOME, "com.c9up.orbit.test", "secure");
const files = readdirSync(folder);
const clear = files.filter((file) =>
	/s3cret|another|lasting/.test(readFileSync(join(folder, file), "latin1")),
);
const kept = files.length === 3 && clear.length === 0;
console.log(`${kept ? "ok  " : "FAIL"} three files on the disk, none readable`);
passed = kept && passed;

const none = { DBUS_SESSION_BUS_ADDRESS: "unix:path=/nonexistent" };
passed = (await launch("without", none)) && passed;
server.close();
process.exit(passed ? 0 : 1);
