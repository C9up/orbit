/**
 * `requestAnimationFrame` and `cancelAnimationFrame` on orbit's Hermes host:
 * the callbacks run once per vsync (Android's Choreographer), in the order
 * they were asked, each given the frame's time in `performance.now()`'s
 * clock. A callback asked during a frame runs at the next one.
 */

interface FrameHost {
	__jshostRequestFrame(): void;
	__jshostFrame?: (time: number) => void;
}

const host = globalThis as unknown as FrameHost;
let next = 1;
let pending = new Map<number, (time: number) => void>();
let requested = false;

function runFrame(time: number): void {
	requested = false;
	const due = pending;
	pending = new Map();
	for (const callback of due.values()) {
		try {
			callback(time);
		} catch (error) {
			console.error("Uncaught", error);
		}
	}
}

export function requestAnimationFrame(
	callback: (time: number) => void,
): number {
	if (typeof callback !== "function") {
		throw new TypeError(
			"Failed to execute 'requestAnimationFrame' on 'Window': The callback provided as parameter 1 is not a function.",
		);
	}
	const id = next++;
	pending.set(id, callback);
	if (!requested) {
		requested = true;
		host.__jshostFrame = runFrame;
		host.__jshostRequestFrame();
	}
	return id;
}

export function cancelAnimationFrame(id: number): void {
	pending.delete(Number(id));
}
