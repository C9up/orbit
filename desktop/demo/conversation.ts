/**
 * The prototype's demo: a conversation of 10,000 messages of varying length,
 * a counter, and an animation that keeps moving while JS is blocked. orbit
 * (app.ts) and the webview it is compared with (../webview) run this very file.
 */
import { component, each, html, MotionValue, signal } from "@c9up/aurora/core";

interface Message {
	id: number;
	mine: boolean;
	text: string;
}

const WORDS =
	"orbit draws the same aurora component in a desktop window with one Rust host laid out by taffy".split(
		" ",
	);

const messages: Message[] = Array.from({ length: 10_000 }, (_, id) => ({
	id,
	mine: id % 3 === 0,
	text: `#${id} ${Array.from(
		{ length: 3 + ((id * 7) % 38) },
		(_, i) => WORDS[(id + i * 5) % WORDS.length],
	).join(" ")}`,
}));

const Bubble = (message: () => Message) =>
	html`<div class=${() => `flex px-4 py-1 ${message().mine ? "justify-end" : "justify-start"}`}>
		<div class=${() => `max-w-72 px-3 py-2 rounded-xl ${message().mine ? "bg-blue-600" : "bg-slate-100"}`}>
			<p class=${() => `text-sm ${message().mine ? "text-white" : "text-slate-800"}`}>${() => message().text}</p>
		</div>
	</div>`;

export const App = component(() => {
	const count = signal(0);
	const shuttle = new MotionValue(0);
	shuttle.timing(96, { duration: 900, loop: true, yoyo: true });
	const block = () => {
		const until = Date.now() + 2000;
		while (Date.now() < until);
	};
	return html`<div class="flex flex-col h-full bg-white">
		<div class="flex flex-col p-4 gap-3 bg-white shadow-md">
			<div class="flex items-center justify-between">
				<div class="flex items-center gap-2">
					<svg class="size-6 text-blue-600" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round">
						<circle cx="12" cy="12" r="3"></circle>
						<path d="M3 12a9 9 0 0 1 15.3-6.4M21 12a9 9 0 0 1-15.3 6.4"></path>
					</svg>
					<p class="text-lg font-semibold">orbit <span class="font-normal text-slate-500">desktop</span></p>
				</div>
				<div class="px-4 py-2 bg-blue-600 hover:bg-blue-700 rounded-md" @click=${() => count((n) => n + 1)}>
					<p class="text-sm font-medium text-white">Clicks: ${count}</p>
				</div>
			</div>
			<div class="flex items-center justify-between">
				<div class="w-32 h-2 rounded-full bg-slate-200">
					<div class="w-8 h-2 rounded-full bg-blue-600" motion=${{ translateX: shuttle }}></div>
				</div>
				<div class="px-3 py-1 border border-slate-300 hover:bg-slate-100 rounded-md" @click=${block}>
					<p class="text-sm">Block JS for 2 s</p>
				</div>
			</div>
		</div>
		<div class="flex-1 min-h-0 overflow-y-auto py-2">${each(
			messages,
			(message) => message.id,
			Bubble,
			{ lazy: { estimate: 60, overscan: 400 } },
		)}</div>
	</div>`;
});
