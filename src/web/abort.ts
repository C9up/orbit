/** `AbortController` and `AbortSignal`, which Hermes does not have. */

import { domException } from "./domException.js";
import { StandardEvent, StandardEventTarget } from "./events.js";

const constructing = Symbol("AbortSignal");
const ABORT = Symbol("abort");

export class StandardAbortSignal extends StandardEventTarget {
	onabort: ((event: StandardEvent) => void) | null = null;
	#aborted = false;
	#reason: unknown = undefined;

	constructor(key?: symbol) {
		super();
		if (key !== constructing) throw new TypeError("Illegal constructor");
	}

	get aborted(): boolean {
		return this.#aborted;
	}

	get reason(): unknown {
		return this.#reason;
	}

	throwIfAborted(): void {
		if (this.#aborted) throw this.#reason;
	}

	/** @internal */
	static signal(): StandardAbortSignal {
		return new StandardAbortSignal(constructing);
	}

	/** @internal Aborts `signal` with `reason`, once. */
	static [ABORT](signal: StandardAbortSignal, reason: unknown): void {
		if (signal.#aborted) return;
		signal.#aborted = true;
		signal.#reason =
			reason === undefined
				? domException("signal is aborted without reason", "AbortError")
				: reason;
		signal.dispatchEvent(new StandardEvent("abort"));
	}

	static abort(reason?: unknown): StandardAbortSignal {
		const signal = StandardAbortSignal.signal();
		abortSignal(signal, reason);
		return signal;
	}

	static timeout(ms: number): StandardAbortSignal {
		const signal = StandardAbortSignal.signal();
		setTimeout(
			() =>
				abortSignal(signal, domException("signal timed out", "TimeoutError")),
			Number(ms),
		);
		return signal;
	}

	static any(signals: Iterable<StandardAbortSignal>): StandardAbortSignal {
		const signal = StandardAbortSignal.signal();
		const list = [...signals];
		const done = list.find((s) => s.aborted);
		if (done !== undefined) {
			abortSignal(signal, done.reason);
			return signal;
		}
		for (const source of list) {
			source.addEventListener("abort", () =>
				abortSignal(signal, source.reason),
			);
		}
		return signal;
	}
}

export class StandardAbortController {
	readonly signal = StandardAbortSignal.signal();

	abort(reason?: unknown): void {
		abortSignal(this.signal, reason);
	}
}

/** Aborts `signal` with `reason` (an `AbortError` when undefined), once. */
export function abortSignal(
	signal: StandardAbortSignal,
	reason: unknown,
): void {
	StandardAbortSignal[ABORT](signal, reason);
}
