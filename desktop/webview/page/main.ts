/** The demo in a webview, and the same benchmark as orbit's window runs. */
import { render } from "@c9up/aurora";
import { App } from "../../demo/conversation.js";

declare global {
	interface Window {
		__TAURI__: {
			core: {
				invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
			};
		};
	}
}
const { invoke } = window.__TAURI__.core;
const nextFrame = () =>
	new Promise<number>((resolve) => requestAnimationFrame(resolve));

const root = document.getElementById("app");
if (!root) throw new Error("no #app");
render(App({}), root);
// The second callback runs once the first frame is out.
await nextFrame();
await nextFrame();
await invoke("first_frame");

const frames = await invoke<number>("bench_frames");
if (frames > 0) {
	await new Promise((resolve) => setTimeout(resolve, 1000));
	const scroller = root.querySelector(".overflow-y-auto");
	if (!scroller) throw new Error("no scroll view");
	const intervals: number[] = [];
	let last = await nextFrame();
	let by = 30;
	for (let i = 0; i < frames; i++) {
		const end = scroller.scrollHeight - scroller.clientHeight;
		if (scroller.scrollTop <= 0) by = 30;
		else if (scroller.scrollTop >= end) by = -30;
		scroller.scrollTop += by;
		const now = await nextFrame();
		intervals.push(now - last);
		last = now;
	}
	intervals.sort((a, b) => a - b);
	const at = (q: number) =>
		Number((intervals[Math.floor(q * (frames - 1))] ?? 0).toFixed(2));
	await invoke("report", {
		frames,
		frameMs: { p50: at(0.5), p95: at(0.95), p99: at(0.99), max: at(1) },
	});
}
