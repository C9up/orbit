/**
 * The keyboard, on a host that has one: `topKeyDown` and `topKeyUp` for the
 * view with the keyboard, and what `@keydown` and `@keyup` handlers receive,
 * from that view up to the root as in a browser.
 */
import type { NativeNode } from "./node.js";
import { report } from "./report.js";

/** What a DOM handler reads of a `KeyboardEvent`. */
export class KeyPress {
	readonly type: "keydown" | "keyup";
	/** `"a"`, `"Enter"`, `"ArrowDown"`…, as a browser names it. */
	readonly key: string;
	/** The key's place on the keyboard, whatever it types: `"KeyA"`. */
	readonly code: string;
	readonly ctrlKey: boolean;
	readonly shiftKey: boolean;
	readonly altKey: boolean;
	readonly metaKey: boolean;
	/** It is held down. */
	readonly repeat: boolean;
	/** The host waits to hear whether to do what the key does. */
	readonly cancelable: boolean;
	/** The field's text before the key; empty when no field has the keyboard. */
	readonly target: { readonly value: string };
	readonly currentTarget: { readonly value: string };
	defaultPrevented = false;
	stopped = false;

	constructor(
		type: "keydown" | "keyup",
		data: { [key: string]: unknown },
		cancelable: boolean,
	) {
		const text = (name: string) => {
			const value = data[name];
			return typeof value === "string" ? value : "";
		};
		this.type = type;
		this.key = text("key");
		this.code = text("code");
		this.ctrlKey = data.ctrlKey === true;
		this.shiftKey = data.shiftKey === true;
		this.altKey = data.altKey === true;
		this.metaKey = data.metaKey === true;
		this.repeat = data.repeat === true;
		this.cancelable = cancelable;
		this.target = { value: text("value") };
		this.currentTarget = this.target;
	}

	preventDefault(): void {
		if (this.cancelable) this.defaultPrevented = true;
	}
	stopPropagation(): void {
		this.stopped = true;
	}
}

export type KeyHandler = (event: KeyPress) => void;

/** `@keydown` and `@keyup`: an element's handlers. */
export interface KeyHandlers {
	keydown?: KeyHandler;
	keyup?: KeyHandler;
}

/**
 * Tell the handlers from `node` up. Returns the number the host waits on (0
 * for none) and whether one of them prevented what the key does.
 */
export function dispatchKey(
	node: NativeNode | null,
	type: "keydown" | "keyup",
	json: string,
): { id: number; prevented: boolean } {
	const data: { [key: string]: unknown } = JSON.parse(json);
	const id = typeof data.id === "number" ? data.id : 0;
	const event = new KeyPress(type, data, id !== 0);
	for (let at = node; at && !event.stopped; at = at.parent) {
		try {
			at.keys?.[type]?.(event);
		} catch (error) {
			// The key still does what it does, and the others hear of it.
			report(error instanceof Error ? error : new Error(String(error)));
		}
	}
	return { id, prevented: event.defaultPrevented };
}
