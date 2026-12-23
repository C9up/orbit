/**
 * The app's local databases, on the native module OrbitSqlite (src/sqlite.rs):
 *
 *     import { openDatabase } from "../js/sqlite.js";
 *     const db = await openDatabase("app.db", {
 *       migrations: ["CREATE TABLE notes (id INTEGER PRIMARY KEY, text TEXT)"],
 *     });
 *     await db.execute("INSERT INTO notes (text) VALUES (?)", ["…"]);
 *     const notes = await db.query<{ id: number; text: string }>("SELECT * FROM notes");
 *
 * The connection has the shape of atlas's, so that atlas can run on it one
 * day. Statements run on the database's own thread, in the order they are
 * made. A failure is an `Error` with a `code`: `E_ORBIT_SQLITE_CONSTRAINT`,
 * `_BUSY`, `_CORRUPT`, `_NEWER`, `_CLOSED` or `_FAILED`.
 */
import { nativeModule } from "../../src/modules.js";
import { base64ToBytes, bytesToBase64 } from "../../src/web/base64.js";

/** `true` and `false` are kept as 1 and 0. */
export type SqlParam = null | boolean | number | bigint | string | Uint8Array;
/** A `bigint` is an integer that a number cannot hold exactly. */
export type SqlValue = null | number | bigint | string | Uint8Array;
export type Row = Record<string, SqlValue>;

export interface Executed {
	rowsAffected: number;
	lastInsertId: number;
}

export interface Statement {
	sql: string;
	params?: readonly SqlParam[];
}

export interface OpenOptions {
	/**
	 * SQL scripts, only ever added to: the database runs those it has not run
	 * yet, all or none. Their count is kept in its `user_version`.
	 */
	migrations?: readonly string[];
}

type Cell =
	| null
	| boolean
	| number
	| string
	| { int: string }
	| { real: string }
	| { base64: string };

interface NativeSqlite {
	open(name: string, migrations: readonly string[]): Promise<number>;
	query(
		id: number,
		sql: string,
		params: Cell[],
	): Promise<{ columns: string[]; rows: Cell[][] }>;
	execute(id: number, sql: string, params: Cell[]): Promise<Executed>;
	batch(
		id: number,
		statements: Array<{ sql: string; params: Cell[] }>,
	): Promise<number>;
	close(id: number): Promise<void>;
}

const native = () => nativeModule<NativeSqlite>("OrbitSqlite");

function toCell(value: unknown): Cell {
	if (value === null || typeof value === "boolean" || typeof value === "string")
		return value;
	if (typeof value === "bigint") return { int: String(value) };
	if (value instanceof Uint8Array) return { base64: bytesToBase64(value) };
	if (typeof value === "number" && !Number.isNaN(value))
		return Number.isFinite(value) ? value : { real: String(value) };
	throw new TypeError(
		`a parameter SQLite has no type for: ${Object.prototype.toString.call(value)}`,
	);
}

function fromCell(cell: Cell): SqlValue {
	if (typeof cell === "boolean") return Number(cell);
	if (cell === null || typeof cell !== "object") return cell;
	if ("int" in cell) return BigInt(cell.int);
	if ("real" in cell) return Number(cell.real);
	return base64ToBytes(cell.base64) ?? new Uint8Array();
}

const cells = (params: readonly SqlParam[] = []) => Array.from(params, toCell);

/** What runs statements: a database, or a transaction in it. */
export interface Queries {
	/** The rows, each an object by column name. One statement. */
	query<T = Row>(sql: string, params?: readonly SqlParam[]): Promise<T[]>;
	/** Run one statement. */
	execute(sql: string, params?: readonly SqlParam[]): Promise<Executed>;
}

function queries(id: number, usable: () => void): Queries {
	return {
		async query<T>(sql: string, params?: readonly SqlParam[]): Promise<T[]> {
			usable();
			const found = await native().query(id, sql, cells(params));
			return found.rows.map((row) => {
				const entries = row.map((cell, at): [string, SqlValue] => [
					found.columns[at] ?? "",
					fromCell(cell),
				]);
				return Object.fromEntries(entries) as T;
			});
		},
		async execute(sql, params) {
			usable();
			return native().execute(id, sql, cells(params));
		},
	};
}

export class Database implements Queries {
	readonly dialect = "sqlite";
	readonly #id: number;
	readonly #queries: Queries;
	/** Settles when the last transaction asked for is over. */
	#turn: Promise<unknown> = Promise.resolve();
	#transactions = 0;

	/** `openDatabase` makes them. */
	constructor(id: number) {
		this.#id = id;
		this.#queries = queries(id, () => {});
	}

	/** After the transactions asked before it: it must not run inside one. */
	async #after<T>(run: () => Promise<T>): Promise<T> {
		if (this.#transactions > 0) await this.#turn;
		return run();
	}

	async query<T = Row>(
		sql: string,
		params?: readonly SqlParam[],
	): Promise<T[]> {
		return this.#after(() => this.#queries.query<T>(sql, params));
	}

	async execute(sql: string, params?: readonly SqlParam[]): Promise<Executed> {
		return this.#after(() => this.#queries.execute(sql, params));
	}

	/** Every statement, or none if one fails. Returns the rows affected. */
	async runInTransaction(batch: readonly Statement[]): Promise<number> {
		const statements = batch.map(({ sql, params }) => ({
			sql,
			params: cells(params),
		}));
		return this.#after(() => native().batch(this.#id, statements));
	}

	/**
	 * `work`'s statements on `trx` are kept if it resolves, undone if it
	 * throws. Meanwhile the database's own calls wait for the transaction to
	 * end: inside `work`, use `trx` alone, or it waits for itself.
	 */
	async transaction<T>(work: (trx: Queries) => Promise<T> | T): Promise<T> {
		const run = async (): Promise<T> => {
			let over = false;
			const trx = queries(this.#id, () => {
				if (over) throw new Error("the transaction is over");
			});
			await this.#queries.execute("BEGIN IMMEDIATE");
			try {
				const result = await work(trx);
				over = true;
				await this.#queries.execute("COMMIT");
				return result;
			} catch (error) {
				over = true;
				// SQLite ends it by itself on some failures (a full disk).
				await this.#queries.execute("ROLLBACK").catch(() => {});
				throw error;
			}
		};
		this.#transactions++;
		const turn = this.#turn.then(run);
		this.#turn = turn.catch(() => {}).then(() => this.#transactions--);
		return turn;
	}

	/** After what was asked before. Every later call fails. */
	async close(): Promise<void> {
		await this.#after(() => native().close(this.#id));
	}
}

/**
 * Open the database `name` in the app's data folder, made if need be;
 * `:memory:` is one that goes with the app. Foreign keys are enforced.
 */
export async function openDatabase(
	name: string,
	options: OpenOptions = {},
): Promise<Database> {
	return new Database(await native().open(name, options.migrations ?? []));
}
