import { html, signal } from "@c9up/aurora/core";
import { describe, expect, it } from "vitest";
import { colorScheme, errors, NATIVE_MODULE_NAME } from "../../src/index.js";
import { APP_NAME, run } from "../../src/react-native/index.js";
import { FakeHost } from "./fakeHost.js";
import {
	backHandlers,
	installing,
	modules,
	registered,
	setScheme,
} from "./reactNative.js";

describe("run", () => {
	it("registers the app the generated activity starts, and mounts it with the launch props", () => {
		const host = new FakeHost();
		modules.set(NATIVE_MODULE_NAME, installing(host));
		run(
			(props) => html`<div class="p-4"><p>${String(props.greeting)}</p></div>`,
		);
		const start = registered.get(APP_NAME);
		expect(start).toBeTypeOf("function");
		start?.({ initialProps: { greeting: "salut" } });
		expect(host.viewport).toEqual([360, 640]);
		const texts = host.all("RCTText").map(([tag]) => host.text(tag));
		expect(texts).toEqual(["salut"]);
	});

	it("shows the same app again in a recreated activity, which stopped its surface first", async () => {
		const host = new FakeHost();
		modules.set(NATIVE_MODULE_NAME, installing(host));
		const count = signal(1);
		run(() => html`<p>${() => `n=${count()}`}</p>`);
		const start = registered.get(APP_NAME);
		start?.({});
		count(2);
		await new Promise((done) => setTimeout(done, 0));
		const handlers = backHandlers.length;
		const batches = host.batches.length;
		// React Native stops the old activity's surface through this global,
		// which only React's renderer installs: it must not throw.
		const stop = Reflect.get(globalThis, "RN$stopSurface");
		expect(stop).toBeTypeOf("function");
		expect(() => stop(1)).not.toThrow();
		start?.({});
		// One batch asking the host to mount every view again; the tree, its
		// state and the back listener are the ones the app already had.
		expect(host.batches.slice(batches)).toEqual([[["m", host.root]]]);
		expect(backHandlers.length).toBe(handlers);
		const texts = host.all("RCTText").map(([tag]) => host.text(tag));
		expect(texts).toEqual(["n=2"]);
	});

	it("refuses a module that is not orbit's host", () => {
		modules.set(NATIVE_MODULE_NAME, installing({ commit() {} }));
		run(() => html`<div></div>`);
		expect(() => registered.get(APP_NAME)?.({})).toThrow(
			errors.E_ORBIT_NO_HOST,
		);
	});

	it("follows the phone's light / dark setting until the app chooses", () => {
		setScheme("dark");
		modules.set(NATIVE_MODULE_NAME, installing(new FakeHost()));
		run(() => html`<p>x</p>`);
		registered.get(APP_NAME)?.({});
		expect(colorScheme()).toBe("dark");
		setScheme("light");
		expect(colorScheme()).toBe("light");
		// The app's own choice wins from then on.
		colorScheme("dark");
		setScheme("light");
		expect(colorScheme()).toBe("dark");
	});

	it("keeps the scheme run() was given, whatever the phone says", () => {
		setScheme("dark");
		modules.set(NATIVE_MODULE_NAME, installing(new FakeHost()));
		run(() => html`<p>x</p>`, { colorScheme: "light" });
		registered.get(APP_NAME)?.({});
		expect(colorScheme()).toBe("light");
		setScheme("dark");
		expect(colorScheme()).toBe("light");
		setScheme("light");
	});
});
