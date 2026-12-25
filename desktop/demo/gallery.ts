/** Images: how they fit, where they come from, a sprite sheet, a GIF. */
import { component, html, signal } from "@c9up/aurora/core";
import { data } from "../js/files.js";
import { run } from "../js/run.js";

const FITS = [
	["fill", "object-fill"],
	["contain", "object-contain"],
	["cover", "object-cover"],
	["none", "object-none"],
];

/** A 2 × 2 picture, drawn by hand: a bitmap needs no compression. */
const pixels = Uint8Array.from([
	...[66, 77, 70, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 0],
	...[40, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 1, 0, 24, 0],
	...[0, 0, 0, 0, 16, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
	...[235, 99, 37, 74, 163, 22, 0, 0, 38, 38, 220, 8, 179, 234, 0, 0],
]);

const Source = (name: string, image: unknown) =>
	html`<div class="flex flex-col items-center gap-1">
		${image}
		<p class="text-xs text-slate-500">${name}</p>
	</div>`;

const Gallery = component(() => {
	const saved = signal("");
	data.writeBytes("pixels.bmp", pixels).then(
		() => saved(data.uri("pixels.bmp")),
		(error: Error) => console.error(error.message),
	);
	return html`<div class="flex flex-col h-full p-4 gap-4 bg-white overflow-y-auto">
		<img class="w-full h-48 rounded-xl object-cover shadow-md" src="dusk.jpg" alt="Hills at dusk" />
		<div class="flex justify-between">${FITS.map(([name, fit]) =>
			Source(
				name ?? "",
				html`<img class=${`size-20 bg-slate-100 border border-slate-300 rounded-md ${fit}`} src="dusk.jpg" alt="" />`,
			),
		)}</div>
		<div class="flex justify-between">
			${Source("bytes", html`<img class="size-20 [image-rendering:pixelated]" src=${pixels} alt="" />`)}
			${Source("a file", html`<img class="size-20 rounded-full" src=${saved} alt="" />`)}
			${Source("https", html`<img class="size-20 rounded-full" src="https://avatars.githubusercontent.com/u/9919?s=160" alt="" />`)}
			${Source("missing", html`<img class="size-20 bg-slate-100" src="missing.png" alt="" />`)}
		</div>
		<div class="flex gap-4">
			<img class="size-20 [image-rendering:pixelated] [object-view-box:xywh(0_0_8px_8px)]" src="sprites.png" alt="" />
			<img class="size-20 [image-rendering:pixelated] [object-view-box:xywh(8px_0_8px_8px)]" src="sprites.png" alt="" />
			<img class="size-20" src="spinner.gif" alt="Loading" />
		</div>
	</div>`;
});

run(Gallery);
