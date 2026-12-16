import { afterAll, beforeAll, describe, expect, it } from "vitest";
import {
	type FakeModules,
	installFakeModules,
} from "../../src/modulesTesting.js";
import { ServerEventStream } from "../../src/server.js";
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
	// orbit installs no EventSource global: its stand-in is the server's
	// event stream, which the suite checks against the browser's EventSource.
	put("EventSource", ServerEventStream);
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

/** A GET through orbit's XMLHttpRequest, `withCredentials` as given; its text. */
function xhrText(url: string, withCredentials: boolean): Promise<string> {
	return new Promise((resolve, reject) => {
		const request = new XMLHttpRequest();
		request.onload = () => resolve(request.responseText);
		request.onerror = () => reject(new Error(`GET ${url} failed`));
		request.open("GET", url);
		request.withCredentials = withCredentials;
		request.send();
	});
}

// An app has no origin: every request is cross-origin, where a browser
// sends cookies with an XMLHttpRequest only when `withCredentials` is set.
describe("orbit's XMLHttpRequest", () => {
	it("takes the cookie jar along only with withCredentials", async () => {
		const base = `http://127.0.0.1:${server.port}`;
		await fetch(`${base}/set-cookie`, { credentials: "include" });
		expect(await xhrText(`${base}/cookie`, true)).toBe("orbit=1");
		expect(await xhrText(`${base}/cookie`, false)).toBe("");
	});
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
