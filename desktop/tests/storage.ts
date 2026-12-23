/** The app's files and databases, from the app's side. Launched twice. */
import "../../src/hermes.js";
import { cache, data } from "../js/files.js";
import { openDatabase } from "../js/sqlite.js";

type Test = [name: string, run: () => Promise<void>];

function equal(actual: unknown, expected: unknown): void {
	const show = (value: unknown) =>
		JSON.stringify(value, (_, v) => (typeof v === "bigint" ? `${v}n` : v));
	if (show(actual) !== show(expected))
		throw new Error(`${show(actual)} is not ${show(expected)}`);
}

async function fails(work: Promise<unknown>, code: string): Promise<void> {
	const failure = await work.then(
		() => "nothing",
		(error: unknown) =>
			Reflect.get(Object(error), "code") ?? `no code: ${error}`,
	);
	equal(failure, code);
}

const bytes = Uint8Array.from({ length: 70_000 }, (_, i) => (i * 7) % 256);

const MIGRATIONS = [
	"CREATE TABLE launches (id INTEGER PRIMARY KEY)",
	"CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE)",
	"CREATE TABLE pets (owner INTEGER NOT NULL REFERENCES people (id))",
];

const first: Test[] = [
	[
		"files: text, bytes, append, list, info",
		async () => {
			await data.writeText("notes/été.txt", "un 😀");
			await data.appendText("notes/été.txt", "\ndeux");
			equal(await data.readText("notes/été.txt"), "un 😀\ndeux");
			await cache.writeBytes("raw", bytes);
			const read = await cache.readBytes("raw");
			equal(
				[read.length, read.every((b, i) => b === bytes[i])],
				[70_000, true],
			);
			equal((await data.info("notes"))?.kind, "directory");
			equal(await data.info("nothing"), null);
			const [entry] = await data.list("notes");
			equal([entry?.name, entry?.size], ["été.txt", 12]);
			const age = Date.now() - (entry?.modified ?? 0);
			equal(age > -1000 && age < 60_000, true);
		},
	],
	[
		"files: calls made together run in order",
		async () => {
			const writes = Array.from({ length: 20 }, (_, i) =>
				data.writeText("last", String(i)),
			);
			equal(await data.readText("last"), "19");
			await Promise.all(writes);
			await data.rename("last", "moved/last");
			await data.remove("moved", { recursive: true });
			equal(await data.info("moved"), null);
		},
	],
	[
		"files: failures have a code",
		async () => {
			await fails(data.readText("nothing"), "E_ORBIT_FILES_NOT_FOUND");
			await fails(
				data.readText("../databases/kept.db"),
				"E_ORBIT_FILES_INVALID_PATH",
			);
			await fails(cache.readText("raw"), "E_ORBIT_FILES_FAILED");
		},
	],
	[
		"sqlite: every type comes back",
		async () => {
			const db = await openDatabase(":memory:");
			const [row] = await db.query("SELECT ? a, ? b, ? c, ? d, ? e, ? f, ? g", [
				null,
				true,
				1.5,
				"é😀",
				2n ** 62n,
				Number.POSITIVE_INFINITY,
				bytes.subarray(0, 3),
			]);
			equal(
				[row?.a, row?.b, row?.c, row?.d, row?.e],
				[null, 1, 1.5, "é😀", 2n ** 62n],
			);
			equal(row?.f === Number.POSITIVE_INFINITY, true);
			equal(Array.from(row?.g as Uint8Array), [0, 7, 14]);
			const bad = db.query("SELECT ?", [Number.NaN]).then(
				() => "kept",
				(error: unknown) => error instanceof TypeError,
			);
			equal(await bad, true);
			await db.close();
			await fails(db.query("SELECT 1"), "E_ORBIT_SQLITE_CLOSED");
		},
	],
	[
		"sqlite: constraints and foreign keys",
		async () => {
			const db = await openDatabase(":memory:", { migrations: MIGRATIONS });
			const add = "INSERT INTO people (name) VALUES (?)";
			const added = await db.execute(add, ["Ada"]);
			equal([added.rowsAffected, added.lastInsertId], [1, 1]);
			await fails(db.execute(add, ["Ada"]), "E_ORBIT_SQLITE_CONSTRAINT");
			await fails(
				db.execute("INSERT INTO pets VALUES (9)"),
				"E_ORBIT_SQLITE_CONSTRAINT",
			);
			await fails(db.query("nonsense"), "E_ORBIT_SQLITE_FAILED");
			await fails(
				db.runInTransaction([
					{ sql: add, params: ["Bob"] },
					{ sql: add, params: ["Ada"] },
				]),
				"E_ORBIT_SQLITE_CONSTRAINT",
			);
			equal(await db.query("SELECT name FROM people"), [{ name: "Ada" }]);
		},
	],
	[
		"sqlite: transactions are undone, take turns, keep others out",
		async () => {
			const db = await openDatabase(":memory:", { migrations: MIGRATIONS });
			const add = "INSERT INTO people (name) VALUES (?)";
			const count = "SELECT count(*) n FROM people";
			const undone = db.transaction(async (trx) => {
				await trx.execute(add, ["Ada"]);
				await new Promise((resolve) => setTimeout(resolve, 20));
				throw new Error("changed my mind");
			});
			// Asked while the transaction is open: not part of it.
			const kept = db.execute(add, ["Bob"]);
			const increments = Array.from({ length: 5 }, () =>
				db.transaction(async (trx) => {
					const [row] = await trx.query<{ n: number }>(count);
					await trx.execute(add, [`person ${row?.n}`]);
					return row?.n;
				}),
			);
			equal(
				await undone.catch((error: Error) => error.message),
				"changed my mind",
			);
			await kept;
			equal(await Promise.all(increments), [1, 2, 3, 4, 5]);
			equal(await db.query(count), [{ n: 6 }]);
			let leaked: { query(sql: string): Promise<unknown> } = db;
			await db.transaction((trx) => {
				leaked = trx;
			});
			const late = await leaked
				.query("SELECT 1")
				.catch((e: Error) => e.message);
			equal(late, "the transaction is over");
		},
	],
	[
		"sqlite: two connections to one file",
		async () => {
			const open = () => openDatabase("shared.db", { migrations: MIGRATIONS });
			const [one, two] = await Promise.all([open(), open()]);
			const add = "INSERT INTO people (name) VALUES (?)";
			await Promise.all(
				Array.from({ length: 40 }, (_, i) =>
					(i % 2 ? one : two).execute(add, [`person ${i}`]),
				),
			);
			equal(await one.query("SELECT count(*) n FROM people"), [{ n: 40 }]);
		},
	],
	[
		"the JS thread stays free during a long query",
		async () => {
			const db = await openDatabase(":memory:");
			let ticks = 0;
			const timer = setInterval(() => ticks++, 5);
			await db.query(
				"WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < 3000000) SELECT sum(n) FROM c",
			);
			clearInterval(timer);
			equal(ticks > 5, true);
		},
	],
	[
		"the first launch keeps",
		async () => {
			const db = await openDatabase("kept.db", { migrations: MIGRATIONS });
			await db.execute("INSERT INTO launches DEFAULT VALUES");
			await data.writeText("kept.txt", "from the first launch");
		},
	],
];

const second: Test[] = [
	[
		"the second launch finds what the first kept",
		async () => {
			equal(await data.readText("kept.txt"), "from the first launch");
			const db = await openDatabase("kept.db", {
				migrations: [...MIGRATIONS, "ALTER TABLE launches ADD COLUMN note"],
			});
			equal(await db.query("SELECT * FROM launches"), [{ id: 1, note: null }]);
			await db.close();
			await fails(
				openDatabase("kept.db", { migrations: MIGRATIONS }),
				"E_ORBIT_SQLITE_NEWER",
			);
		},
	],
];

async function main() {
	const results = [];
	const kept = await data.info("kept.txt");
	for (const [name, run] of kept === null ? first : second) {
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
