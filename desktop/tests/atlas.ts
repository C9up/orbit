/** @c9up/atlas and @c9up/chronos in the app, without Node. Launched twice. */
import "../../src/hermes.js";
import { openDatabase } from "@c9up/atlas/orbit";
import {
	BaseModel,
	BaseRepository,
	Column,
	column,
	Entity,
	HasMany,
	PrimaryKey,
} from "@c9up/atlas/orm";
import { BaseSchema } from "@c9up/atlas/schema";
import db from "@c9up/atlas/services/db";
import { DateTime } from "@c9up/chronos";
import { data } from "../js/files.js";

type Test = [name: string, run: () => Promise<void>];

function equal(actual: unknown, expected: unknown): void {
	const [is, wanted] = [JSON.stringify(actual), JSON.stringify(expected)];
	if (is !== wanted) throw new Error(`${is} is not ${wanted}`);
}

async function failure(work: Promise<unknown>): Promise<Error> {
	return work.then(
		() => new Error("it did not fail"),
		(error) => error,
	);
}

class Author extends BaseModel {
	@PrimaryKey() declare id: number;
	@Column() declare name: string;
	// The foreign key is inferred from this class's name: `author_id`.
	@HasMany(() => Post) declare posts: Post[];
}

@Entity("posts")
class Post extends BaseModel {
	@PrimaryKey() declare id: number;
	@Column() declare title: string;
	@Column() declare authorId: number;
	// SQLite has no boolean, and atlas gives its 1 or 0 as they are, on Node too.
	@column({ consume: Boolean }) declare draft: boolean;
	@Column() declare cover: Uint8Array | null;
	@Column({ type: "json" }) declare tags: string[];
	@column.dateTime() declare publishedAt: DateTime | null;
}

class CreateAuthors extends BaseSchema {
	up() {
		this.schema.createTable("authors", (t) => {
			t.increments("id");
			t.string("name").notNullable().unique();
		});
	}
	down() {
		this.schema.dropTable("authors");
	}
}

class CreatePosts extends BaseSchema {
	up() {
		this.schema.createTable("posts", (t) => {
			t.increments("id");
			t.string("title").notNullable();
			t.integer("author_id").notNullable().references("authors.id");
			t.boolean("draft").notNullable().defaultTo(true);
			t.binary("cover").nullable();
			t.json("tags").nullable();
			t.timestamp("published_at").nullable();
		});
	}
	down() {
		this.schema.dropTable("posts");
	}
}

class AddBio extends BaseSchema {
	up() {
		this.schema.alterTable("authors", (t) => {
			t.string("bio").nullable();
		});
	}
	down() {}
}

const MIGRATIONS = { "002_posts": CreatePosts, "001_authors": CreateAuthors };

const first: Test[] = [
	[
		"migrations given by name, once, all windows together",
		async () => {
			const open = () => openDatabase("atlas.db", { migrations: MIGRATIONS });
			const all = await Promise.all([open(), open(), open()]);
			equal(
				await all[0]?.query("SELECT name FROM ream_migrations ORDER BY id"),
				[{ name: "001_authors" }, { name: "002_posts" }],
			);
			for (const opened of all) await opened.close();
			const closed = await failure(db.query().from("authors").exec());
			equal(Reflect.get(closed, "code"), "E_ATLAS_CONNECTION_FAILED");
			await open();
		},
	],
	[
		"create, find, save, delete",
		async () => {
			const ada = await Author.create({ name: "Ada" });
			equal(ada.id, 1);
			ada.name = "Ada L.";
			await ada.save();
			equal((await Author.find(1))?.name, "Ada L.");
			const bob = await Author.create({ name: "Bob" });
			await bob.delete();
			equal((await Author.all()).length, 1);
		},
	],
	[
		"every type comes back as it went",
		async () => {
			const at = DateTime.fromISO("2026-03-29T10:30:00.000Z");
			const cover = Uint8Array.from({ length: 300 }, (_, i) => i % 256);
			const { id } = await Post.create({
				title: "é😀",
				authorId: 1,
				draft: false,
				cover,
				tags: ["a", "b"],
				publishedAt: at,
			});
			const post = await Post.find(id);
			equal([post?.title, post?.draft, post?.tags], ["é😀", false, ["a", "b"]]);
			equal(Array.from(post?.cover ?? []), Array.from(cover));
			equal(
				[post?.publishedAt instanceof DateTime, post?.publishedAt?.toMillis()],
				[true, at.toMillis()],
			);
			await Post.create({ title: "Draft", authorId: 1 });
			equal((await Post.query().where("draft", true).exec()).length, 1);
		},
	],
	[
		"relations, whose keys come from class names",
		async () => {
			const [ada] = await Author.query().preload("posts").exec();
			equal(ada?.posts.map((post) => post.title).sort(), ["Draft", "é😀"]);
			const found = await Author.query()
				.whereHas("posts", (q) => q.where("title", "Draft"))
				.exec();
			equal(found.length, 1);
		},
	],
	[
		"pages, by number and by cursor",
		async () => {
			await Author.createMany(
				Array.from({ length: 8 }, (_, n) => ({ name: `é ${n}` })),
			);
			const page = await Author.query().orderBy("id").paginate(2, 4);
			equal([page.total, page.all().length], [9, 4]);
			let cursor: string | undefined;
			const sizes: number[] = [];
			const names = new Set<string>();
			do {
				const next = await Author.query().cursorPaginate({
					cursor,
					limit: 4,
					orderBy: "name",
				});
				sizes.push(next.items.length);
				for (const { name } of next.items) names.add(name);
				cursor = next.nextCursor ?? undefined;
			} while (cursor !== undefined);
			equal([sizes, names.size], [[4, 4, 1], 9]);
		},
	],
	[
		"an error says what SQLite refused",
		async () => {
			const refused = await failure(Author.create({ name: "Ada L." }));
			equal(
				[Reflect.get(refused, "code"), Reflect.get(refused, "databaseCode")],
				["E_ATLAS_QUERY_FAILED", "2067"],
			);
			const orphan = await failure(Post.create({ title: "x", authorId: 99 }));
			equal(Reflect.get(orphan, "databaseCode"), "787");
		},
	],
	[
		"transactions: undone, nested, and many at once",
		async () => {
			const count = async () => (await Author.all()).length;
			const before = await count();
			const undone = await failure(
				db.transaction(async (trx) => {
					await new BaseRepository(Author, trx).create({ name: "Lost" });
					equal(await count(), before);
					throw new Error("on purpose");
				}),
			);
			equal([undone.message, await count()], ["on purpose", before]);
			await db.transaction(async (trx) => {
				await new BaseRepository(Author, trx).create({ name: "Kept" });
				await failure(
					trx.transaction(async (inner) => {
						await new BaseRepository(Author, inner).create({ name: "Lost" });
						throw new Error("only this one");
					}),
				);
			});
			equal(await count(), before + 1);
			await Promise.all(
				Array.from({ length: 30 }, (_, n) =>
					db.transaction(async (trx) => {
						const authors = new BaseRepository(Author, trx);
						const all = await authors.all();
						await authors.create({ name: `trx ${n} after ${all.length}` });
					}),
				),
			);
			equal(await count(), before + 31);
		},
	],
	[
		"chronos: zones, recurrence, formats",
		async () => {
			const zurich = DateTime.fromISO("2026-03-28T12:00:00.000Z").setZone(
				"Europe/Zurich",
			);
			equal(
				zurich.plus({ days: 1 }).toUTC().toISO(),
				"2026-03-29T11:00:00.000Z",
			);
			const refused = await failure(
				(async () => DateTime.fromISO("nonsense"))(),
			);
			equal(Reflect.get(refused, "code"), "E_CHRONOS_INVALID_DATE");
		},
	],
	[
		"the first launch keeps",
		async () => {
			await data.writeText("launched", "");
		},
	],
];

const second: Test[] = [
	[
		"the second launch finds the first's, and runs what is new alone",
		async () => {
			const opened = await openDatabase("atlas.db", {
				migrations: { ...MIGRATIONS, "003_bio": AddBio },
			});
			equal(
				await opened.query("SELECT batch FROM ream_migrations ORDER BY id"),
				[{ batch: 1 }, { batch: 1 }, { batch: 2 }],
			);
			equal((await Author.find(1))?.name, "Ada L.");
			equal(await opened.query("SELECT bio FROM authors LIMIT 1"), [
				{ bio: null },
			]);
			await opened.close();
		},
	],
];

async function main() {
	const results = [];
	const launched = await data.info("launched");
	for (const [name, run] of launched === null ? first : second) {
		try {
			await run();
			results.push({ name, ok: true });
		} catch (error) {
			const stack = error instanceof Error ? error.stack : "";
			results.push({ name, ok: false, error: `${error}\n${stack}` });
		}
	}
	console.log(`RESULTS ${JSON.stringify(results)}`);
}
main().catch((error) => console.error(error));
