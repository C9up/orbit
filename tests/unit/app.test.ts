import { html, signal } from "@c9up/aurora/core";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FakeModules } from "../../src/modulesTesting.js";
import { FakeHost } from "./fakeHost.js";

// The module registry and orbit's state live in module scope: every test
// gets fresh ones, as a new JS runtime would.
let run: typeof import("../../src/app.js").run;
let onLaunch: typeof import("../../src/app.js").onLaunch;
let colorScheme: typeof import("../../src/index.js").colorScheme;
let errors: typeof import("../../src/index.js").errors;
let installFakeModules: typeof import("../../src/modulesTesting.js").installFakeModules;

beforeEach(async () => {
	vi.resetModules();
	({ run, onLaunch } = await import("../../src/app.js"));
	({ colorScheme, errors } = await import("../../src/index.js"));
	({ installFakeModules } = await import("../../src/modulesTesting.js"));
});

let fake: FakeModules | null = null;

let launched: unknown = null;

function host(scheme: "light" | "dark" = "light"): FakeHost {
	const created = new FakeHost();
	Reflect.set(globalThis, "__orbitHost", created);
	Reflect.set(globalThis, "__orbitViewport", { width: 390, height: 844 });
	fake = installFakeModules({
		OrbitApp: {
			colorScheme: () => scheme,
			launch: () => launched,
			exit: () => {},
		},
	});
	return created;
}

afterEach(() => {
	launched = null;
	fake?.uninstall();
	fake = null;
	Reflect.deleteProperty(globalThis, "__orbitHost");
	Reflect.deleteProperty(globalThis, "__orbitViewport");
});

describe("run on orbit's own host", () => {
	it("mounts the app in the host's viewport", () => {
		const created = host("light");
		run(() => html`<div class="p-4"><p>salut</p></div>`);
		expect(created.viewport).toEqual([390, 844]);
		const texts = created.all("RCTText").map(([tag]) => created.text(tag));
		expect(texts).toEqual(["salut"]);
	});

	it("shows the same tree again when a new activity asks", async () => {
		const created = host();
		const count = signal(1);
		run(() => html`<p>${() => `n=${count()}`}</p>`);
		count(2);
		await new Promise((done) => setTimeout(done, 0));
		const batches = created.batches.length;
		fake?.emit("OrbitApp", "remount");
		await new Promise((done) => setTimeout(done, 0));
		expect(created.batches.slice(batches)).toEqual([[["m", created.root]]]);
	});

	it("goes back as Android does when no stack is shown", () => {
		host();
		run(() => html`<p>x</p>`);
		fake?.emit("OrbitApp", "back");
		expect(fake?.calls.filter(([, method]) => method === "exit")).toHaveLength(
			1,
		);
	});

	it("follows the phone's light / dark setting until the app chooses", () => {
		host("dark");
		run(() => html`<p>x</p>`);
		expect(colorScheme()).toBe("dark");
		fake?.emit("OrbitApp", "colorScheme", "light");
		expect(colorScheme()).toBe("light");
		colorScheme("dark");
		fake?.emit("OrbitApp", "colorScheme", "light");
		expect(colorScheme()).toBe("dark");
	});

	it("keeps the scheme run() was given", () => {
		host("dark");
		run(() => html`<p>x</p>`, { colorScheme: "light" });
		fake?.emit("OrbitApp", "colorScheme", "dark");
		expect(colorScheme()).toBe("light");
	});

	it("refuses to run without orbit's host", () => {
		host();
		Reflect.deleteProperty(globalThis, "__orbitHost");
		expect(() => run(() => html`<p>x</p>`)).toThrow(errors.E_ORBIT_NO_HOST);
	});

	it("hears how the app was opened, each intent once", () => {
		host();
		const heard: unknown[] = [];
		// The JS started before the activity: nothing yet.
		onLaunch((launch) => heard.push(launch));
		expect(heard).toEqual([]);
		fake?.emit("OrbitApp", "launch", {
			id: 1,
			url: null,
			extras: { mode: "camera", n: 3 },
		});
		// A late listener gets the current launch at once, and not twice.
		launched = { id: 1, url: null, extras: { mode: "camera" } };
		const late: unknown[] = [];
		onLaunch((launch) => late.push(launch));
		fake?.emit("OrbitApp", "launch", launched);
		fake?.emit("OrbitApp", "launch", {
			id: 2,
			url: "tessel://item/4",
			extras: {},
		});
		expect(heard).toEqual([
			{ url: null, extras: { mode: "camera" } },
			{ url: "tessel://item/4", extras: {} },
		]);
		expect(late).toEqual(heard);
	});
});
