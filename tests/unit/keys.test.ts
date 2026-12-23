import { html, signal } from "@c9up/aurora/core";
import { describe, expect, it } from "vitest";
import { type KeyPress, mount, useHost } from "../../src/index.js";
import { FakeHost } from "./fakeHost.js";

class DesktopHost extends FakeHost {
	readonly semantics = true;
	/** The answers, and how many batches had been committed at each. */
	readonly answers: Array<[number, boolean, number]> = [];

	answerKey(id: number, prevented: boolean): void {
		this.answers.push([id, prevented, this.batches.length]);
	}

	key(tag: number, key: string, id = 0, more: object = {}): void {
		const data = JSON.stringify({ id, key, value: "", ...more });
		this.handler?.(tag, "topKeyDown", 0, 0, data);
	}
}

function show(template: Parameters<typeof mount>[0], errors: Error[] = []) {
	const host = new DesktopHost();
	useHost(host);
	mount(template, {
		viewport: { width: 400, height: 800 },
		onError: (error) => errors.push(error),
	});
	const named = (id: string) => {
		for (const [tag, { props }] of host.nodes) {
			const { semantics } = props;
			if (typeof semantics === "object" && semantics !== null)
				if (Reflect.get(semantics, "id") === id) return tag;
		}
		throw new Error(`no ${id}`);
	};
	return { host, named };
}

describe("@keydown", () => {
	it("hears a key from what has the keyboard up to the root", () => {
		const heard: string[] = [];
		const hear = (name: string) => (event: KeyPress) =>
			heard.push(`${name} ${event.type} ${event.key}`);
		const { host, named } = show(
			html`<div id="root" @keydown=${hear("root")}>
				<div id="list" @keydown=${hear("list")} @keyup=${hear("list")}><div id="row" tabindex="-1"></div></div>
			</div>`,
		);
		host.key(named("row"), "ArrowDown");
		// Nothing has the keyboard: the root hears it.
		host.key(named("root"), "a");
		host.handler?.(named("row"), "topKeyUp", 0, 0, '{"key":"ArrowDown"}');
		expect(heard).toEqual([
			"list keydown ArrowDown",
			"root keydown ArrowDown",
			"root keydown a",
			"list keyup ArrowDown",
		]);
		expect(host.answers).toEqual([]);
	});

	it("answers for a key that waits, once what it changed is committed", () => {
		const count = signal(0);
		const { host, named } = show(
			html`<div><div id="box" tabindex="0" @keydown=${(event: KeyPress) => {
				count((n) => n + 1);
				if (event.key === "Enter") event.preventDefault();
			}}><p>${count}</p></div></div>`,
		);
		const before = host.batches.length;
		host.key(named("box"), "Enter", 7);
		host.key(named("box"), "Tab", 8);
		expect(host.answers).toEqual([
			[7, true, before + 1],
			[8, false, before + 2],
		]);
	});

	it("stops where a handler says so, and survives one that throws", () => {
		const errors: Error[] = [];
		const heard: string[] = [];
		const { host, named } = show(
			html`<div @keydown=${() => heard.push("root")}>
				<div id="stops" tabindex="0" @keydown=${(e: KeyPress) => e.stopPropagation()}></div>
				<div id="throws" tabindex="0" @keydown=${() => {
					throw new Error("oops");
				}}></div>
			</div>`,
			errors,
		);
		host.key(named("stops"), "Enter", 1);
		expect(heard).toEqual([]);
		host.key(named("throws"), "Enter", 2);
		expect(heard).toEqual(["root"]);
		expect(errors.map((error) => error.message)).toEqual(["oops"]);
		expect(host.answers.map(([id, prevented]) => [id, prevented])).toEqual([
			[1, false],
			[2, false],
		]);
	});

	it("gives a field's text, and its modifiers", () => {
		let got: unknown;
		const { host, named } = show(
			html`<div><textarea id="chat" @keydown=${(e: KeyPress) => {
				got = [e.target.value, e.shiftKey, e.ctrlKey, e.repeat];
			}}></textarea></div>`,
		);
		host.key(named("chat"), "Enter", 1, { value: "hi", shiftKey: true });
		expect(got).toEqual(["hi", true, false, false]);
	});
});
