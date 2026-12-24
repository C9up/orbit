/**
 * What the app keeps encrypted, from the app's side: `@c9up/orbit-secure-store`'s
 * native module, and the cookies. Launched three times: with a keychain, with
 * it again, and without.
 */
import "../../src/hermes.js";
import { nativeModule } from "../../src/modules.js";

interface SecureStore {
	setItem(key: string, value: string, options?: object): Promise<void>;
	getItem(key: string, options?: object): Promise<string | null>;
	deleteItem(key: string): Promise<void>;
	biometricStatus(): Promise<{ hardware: boolean; enrolled: boolean }>;
}
const store = nativeModule<SecureStore>("OrbitSecureStore");

declare const SERVER: string;

type Test = [name: string, run: () => Promise<void>];

function equal(actual: unknown, expected: unknown): void {
	const [got, wanted] = [JSON.stringify(actual), JSON.stringify(expected)];
	if (got !== wanted) throw new Error(`${got} is not ${wanted}`);
}

const ends = (work: Promise<unknown>) =>
	work.then(
		(value) => value ?? null,
		(error: unknown) => Reflect.get(Object(error), "code"),
	);

/** The cookies the server is sent, in order. */
async function sent(path = "/"): Promise<string[]> {
	const answer = await fetch(`${SERVER}${path}`);
	const cookies = await answer.text();
	return cookies.split("; ").filter(Boolean).sort();
}

const first: Test[] = [
	[
		"a value is kept under its key",
		async () => {
			equal(await store.getItem("token"), null);
			const set = store.setItem("token", "s3cret é 😀");
			equal(await store.getItem("token"), "s3cret é 😀");
			await set;
			await store.setItem("Token", "another");
			await store.setItem("gone", "x");
			await store.deleteItem("gone");
			await store.deleteItem("gone");
			equal(await store.getItem("gone"), null);
			equal(await store.getItem("token"), "s3cret é 😀");
		},
	],
	[
		"what the Android module refuses",
		async () => {
			const invalid = "E_ORBIT_SECURE_STORE_INVALID_KEY";
			for (const key of ["", ".", "..", "a/b", "é", "a".repeat(129)])
				equal(await ends(store.setItem(key, "x")), invalid);
			const checked = store.setItem("bio", "x", {
				requireAuthentication: true,
			});
			equal(await ends(checked), "E_ORBIT_SECURE_STORE_NO_BIOMETRICS");
			const { hardware, enrolled } = await store.biometricStatus();
			equal([hardware, enrolled], [false, false]);
		},
	],
	[
		"cookies are set",
		async () => {
			equal(await sent("/set"), []);
			equal(await sent(), ["lasting=1", "session=2"]);
		},
	],
];

const second: Test[] = [
	[
		"the values are there at the next launch",
		async () => {
			equal(await store.getItem("token"), "s3cret é 😀");
			equal(await store.getItem("Token"), "another");
		},
	],
	[
		"so are the cookies that last, and no others",
		async () => {
			// Together: none leaves before the jar is read.
			equal(await Promise.all([sent(), sent()]), [
				["lasting=1"],
				["lasting=1"],
			]);
		},
	],
];

const without: Test[] = [
	[
		"without a keychain nothing is kept, and it says so",
		async () => {
			const failed = "E_ORBIT_SECURE_STORE_FAILED";
			equal(await ends(store.setItem("other", "x")), failed);
			equal(await ends(store.getItem("token")), failed);
			equal(await store.getItem("other"), null);
		},
	],
	[
		"cookies still work until the app closes",
		async () => {
			await sent("/set");
			equal(await sent(), ["lasting=1", "session=2"]);
		},
	],
];

declare const RUN: string;
const tests = { first, second, without }[RUN] ?? [];
void (async () => {
	const results = [];
	for (const [name, run] of tests) {
		try {
			await run();
			results.push({ name, ok: true });
		} catch (error) {
			results.push({ name, ok: false, error: String(error) });
		}
	}
	// Past the write that follows an answer.
	setTimeout(() => console.log(`RESULTS ${JSON.stringify(results)}`), 300);
})();
