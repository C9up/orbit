/**
 * `Event`, `CustomEvent` and `EventTarget`, which Hermes does not have, with
 * the event types the network APIs dispatch (`MessageEvent`, `CloseEvent`,
 * `ProgressEvent`). No DOM tree: an event reaches only its own target, so
 * `bubbles` and capture change nothing.
 */

type Callback = (event: StandardEvent) => void;
type Listener = Callback | { handleEvent(event: StandardEvent): void };

export interface EventInit {
	bubbles?: boolean;
	cancelable?: boolean;
	composed?: boolean;
}

const origin = Date.now();
const now = (): number => {
	const performance: unknown = Reflect.get(globalThis, "performance");
	if (typeof performance === "object" && performance !== null) {
		const read: unknown = Reflect.get(performance, "now");
		if (typeof read === "function") return Reflect.apply(read, performance, []);
	}
	return Date.now() - origin;
};

export class StandardEvent {
	static readonly NONE = 0;
	static readonly CAPTURING_PHASE = 1;
	static readonly AT_TARGET = 2;
	static readonly BUBBLING_PHASE = 3;

	readonly type: string;
	readonly bubbles: boolean;
	readonly cancelable: boolean;
	readonly composed: boolean;
	readonly timeStamp: number = now();
	readonly isTrusted = false;
	eventPhase = 0;
	target: StandardEventTarget | null = null;
	currentTarget: StandardEventTarget | null = null;
	#canceled = false;
	#stopped = false;
	#stoppedNow = false;
	#passive = false;

	constructor(...args: [type: string, init?: EventInit]) {
		const [type, init = {}] = args;
		if (args.length < 1) {
			throw new TypeError(
				"Failed to construct 'Event': 1 argument required, but only 0 present.",
			);
		}
		this.type = String(type);
		this.bubbles = Boolean(init.bubbles);
		this.cancelable = Boolean(init.cancelable);
		this.composed = Boolean(init.composed);
	}

	get defaultPrevented(): boolean {
		return this.#canceled;
	}

	get cancelBubble(): boolean {
		return this.#stopped;
	}

	set cancelBubble(value: boolean) {
		if (value) this.#stopped = true;
	}

	get returnValue(): boolean {
		return !this.#canceled;
	}

	set returnValue(value: boolean) {
		if (!value) this.preventDefault();
	}

	get srcElement(): StandardEventTarget | null {
		return this.target;
	}

	composedPath(): StandardEventTarget[] {
		return this.currentTarget === null ? [] : [this.currentTarget];
	}

	preventDefault(): void {
		if (this.cancelable && !this.#passive) this.#canceled = true;
	}

	stopPropagation(): void {
		this.#stopped = true;
	}

	stopImmediatePropagation(): void {
		this.#stopped = true;
		this.#stoppedNow = true;
	}

	/** @internal */
	static stoppedNow(event: StandardEvent): boolean {
		return event.#stoppedNow;
	}

	/** @internal */
	static setPassive(event: StandardEvent, passive: boolean): void {
		event.#passive = passive;
	}
}

export class StandardCustomEvent<T = unknown> extends StandardEvent {
	readonly detail: T | null;

	constructor(type: string, init: EventInit & { detail?: T } = {}) {
		super(type, init);
		this.detail = init.detail ?? null;
	}
}

export class StandardMessageEvent<T = unknown> extends StandardEvent {
	readonly data: T | null;
	readonly origin: string;
	readonly lastEventId: string;
	readonly source = null;
	readonly ports: readonly unknown[] = [];

	constructor(
		type: string,
		init: EventInit & { data?: T; origin?: string; lastEventId?: string } = {},
	) {
		super(type, init);
		this.data = init.data ?? null;
		this.origin = init.origin ?? "";
		this.lastEventId = init.lastEventId ?? "";
	}
}

export class StandardCloseEvent extends StandardEvent {
	readonly code: number;
	readonly reason: string;
	readonly wasClean: boolean;

	constructor(
		type: string,
		init: EventInit & {
			code?: number;
			reason?: string;
			wasClean?: boolean;
		} = {},
	) {
		super(type, init);
		this.code = init.code ?? 0;
		this.reason = init.reason ?? "";
		this.wasClean = init.wasClean ?? false;
	}
}

export class StandardProgressEvent extends StandardEvent {
	readonly lengthComputable: boolean;
	readonly loaded: number;
	readonly total: number;

	constructor(
		type: string,
		init: EventInit & {
			lengthComputable?: boolean;
			loaded?: number;
			total?: number;
		} = {},
	) {
		super(type, init);
		this.lengthComputable = init.lengthComputable ?? false;
		this.loaded = init.loaded ?? 0;
		this.total = init.total ?? 0;
	}
}

interface Entry {
	listener: Listener;
	capture: boolean;
	once: boolean;
	passive: boolean;
	removed: boolean;
}

export interface AddEventListenerOptions {
	capture?: boolean;
	once?: boolean;
	passive?: boolean;
	signal?: {
		aborted: boolean;
		addEventListener(type: "abort", fn: () => void): void;
	};
}

const captureOf = (options: boolean | { capture?: boolean } | undefined) =>
	typeof options === "boolean" ? options : Boolean(options?.capture);

export class StandardEventTarget {
	#listeners = new Map<string, Entry[]>();

	addEventListener(
		type: string,
		listener: Listener | null,
		options?: boolean | AddEventListenerOptions,
	): void {
		if (listener === null || listener === undefined) return;
		const opts = typeof options === "object" && options !== null ? options : {};
		const capture = captureOf(options);
		const signal = opts.signal;
		if (signal?.aborted) return;
		const list = this.#listeners.get(type) ?? [];
		if (list.some((e) => e.listener === listener && e.capture === capture))
			return;
		const entry: Entry = {
			listener,
			capture,
			once: Boolean(opts.once),
			passive: Boolean(opts.passive),
			removed: false,
		};
		list.push(entry);
		this.#listeners.set(type, list);
		signal?.addEventListener("abort", () =>
			this.removeEventListener(type, listener, { capture }),
		);
	}

	removeEventListener(
		type: string,
		listener: Listener | null,
		options?: boolean | { capture?: boolean },
	): void {
		const list = this.#listeners.get(type);
		if (list === undefined || listener === null) return;
		const capture = captureOf(options);
		const index = list.findIndex(
			(e) => e.listener === listener && e.capture === capture,
		);
		if (index < 0) return;
		const [entry] = list.splice(index, 1);
		if (entry !== undefined) entry.removed = true;
	}

	dispatchEvent(event: StandardEvent): boolean {
		if (!(event instanceof StandardEvent)) {
			throw new TypeError(
				"Failed to execute 'dispatchEvent' on 'EventTarget': parameter 1 is not of type 'Event'.",
			);
		}
		event.target = this;
		event.currentTarget = this;
		event.eventPhase = StandardEvent.AT_TARGET;
		const handler: unknown = Reflect.get(this, `on${event.type}`);
		const list = [...(this.#listeners.get(event.type) ?? [])];
		// The `on<type>` attribute runs in the order it was set, among the
		// listeners; set as an own property here, it runs first.
		if (typeof handler === "function")
			invoke(this, handler as (event: StandardEvent) => unknown, event);
		for (const entry of list) {
			if (StandardEvent.stoppedNow(event)) break;
			if (entry.removed) continue;
			if (entry.once)
				this.removeEventListener(event.type, entry.listener, entry);
			StandardEvent.setPassive(event, entry.passive);
			const { listener } = entry;
			if (typeof listener === "function") invoke(this, listener, event);
			else if (typeof listener?.handleEvent === "function")
				invoke(listener, listener.handleEvent, event);
			StandardEvent.setPassive(event, false);
		}
		event.currentTarget = null;
		event.eventPhase = StandardEvent.NONE;
		return !event.defaultPrevented;
	}
}

/** A listener's exception is reported, not thrown at the dispatcher: as a browser does. */
function invoke(
	self: unknown,
	fn: (event: StandardEvent) => unknown,
	event: StandardEvent,
): void {
	try {
		Reflect.apply(fn, self, [event]);
	} catch (error) {
		reportError(error);
	}
}

/** `reportError`: the error goes to the console, the code that dispatched goes on. */
export function reportError(error: unknown): void {
	const report: unknown = Reflect.get(globalThis, "reportError");
	if (typeof report === "function" && report !== reportError) {
		Reflect.apply(report, undefined, [error]);
		return;
	}
	console.error("Uncaught", error);
}
