import { afterAll, beforeAll, describe, expect, it } from "vitest";
import {
	type FakeModules,
	installFakeModules,
} from "../../src/modulesTesting.js";
import { standardCrypto } from "../../src/web/crypto.js";
import {
	cancelAnimationFrame,
	requestAnimationFrame,
} from "../../src/web/frames.js";
import { webApis } from "../../src/web/install.js";
import { useNativeWeb } from "../../src/web/native.js";
import { run, tests } from "./conformance.js";
import { fakeOrbitWeb } from "./fakeOrbitWeb.js";
// @ts-expect-error a plain JS module
import { startServer } from "./server.mjs";

// orbit's APIs in place of Node's own, as the Hermes host has them.
const replaced = new Map<string, PropertyDescriptor | undefined>();
function put(name: string, value: unknown): void {
	replaced.set(name, Object.getOwnPropertyDescriptor(globalThis, name));
	Object.defineProperty(globalThis, name, {
		value,
		writable: true,
		configurable: true,
	});
}

let server: { port: number; close(): Promise<void> };
let fake: FakeModules;

beforeAll(async () => {
	server = await startServer(0);
	fake = installFakeModules({ OrbitWeb: fakeOrbitWeb(() => fake) });
	useNativeWeb(undefined);
	for (const [name, value] of Object.entries(webApis)) {
		put(name, value);
	}
	put("crypto", { ...standardCrypto });
	put("__jshostRequestFrame", () =>
		setTimeout(
			() => Reflect.get(globalThis, "__jshostFrame")(performance.now()),
			16,
		),
	);
	put("requestAnimationFrame", requestAnimationFrame);
	put("cancelAnimationFrame", cancelAnimationFrame);
});

afterAll(async () => {
	for (const [name, descriptor] of replaced) {
		if (descriptor === undefined) Reflect.deleteProperty(globalThis, name);
		else Object.defineProperty(globalThis, name, descriptor);
	}
	fake.uninstall();
	await server.close();
});

describe("orbit's web APIs pass the conformance suite", () => {
	for (const [name] of tests("")) {
		it(name, async () => {
			const escaped = name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
			const [result] = await run(
				`http://127.0.0.1:${server.port}`,
				new RegExp(`^${escaped}$`),
			);
			expect(result?.error).toBeUndefined();
			expect(result?.skipped).toBeUndefined();
		}, 20000);
	}
});
