/**
 * A window's content: its tree, its size, the layers above it. An app has one,
 * made by `mount`; on a desktop each other window has its own, in the same
 * tree (desktop/js/window.ts).
 */

import { effect as auroraEffect, type Signal, signal } from "@c9up/aurora/core";
import type { TemplateResult } from "@c9up/aurora/renderer";
import type { NativeNode } from "./node.js";
import type { OpenLayer } from "./overlay.js";

export interface Size {
	width: number;
	height: number;
}

/** That of the app's own, for `sm:` / `md:` and `vw` / `vh` (set by `mount`). */
export const viewportSize: Signal<Size> = signal({ width: 0, height: 0 });

export interface Page {
	size: Signal<Size>;
	open: OpenLayer;
}

/** @internal A window's page, opened. */
export interface OpenedPage {
	/** What the host calls the window's root. */
	readonly tag: number;
	close(): void;
}

export type OpenPage = (
	/** The window's, above 0: the app's own is 0. */
	id: number,
	content: () => TemplateResult,
	size: Size,
) => OpenedPage;

/** The pages by the root of their tree; the app's own is `main`. */
const pages = new Map<NativeNode, Page>();
let main: Page | null = null;
/** The one the user is in, or that is being built. */
let current: Page | null = null;
let openPage: OpenPage | null = null;

export function setMainPage(page: Page, open: OpenPage): void {
	pages.clear();
	main = page;
	current = page;
	openPage = open;
}

/** @internal What opens another page; null before `mount`. */
export const pageOpener = (): OpenPage | null => openPage;

export function addPage(root: NativeNode, page: Page): void {
	pages.set(root, page);
}

export function removePage(root: NativeNode): void {
	if (current === pages.get(root)) current = main;
	pages.delete(root);
}

export const currentPage = (): Page | null => current;

/** Run `build` as in `page`: what it opens floats above that one. */
export function inPage<T>(page: Page, build: () => T): T {
	const before = current;
	current = page;
	try {
		return build();
	} finally {
		current = before;
	}
}

/**
 * Aurora's `effect`, for what a template shows: run again, it is still in the
 * page it was made in, wherever the user is by then.
 */
export function effect(
	run: Parameters<typeof auroraEffect>[0],
): ReturnType<typeof auroraEffect> {
	const page = current;
	return auroraEffect(page ? () => inPage(page, run) : run);
}

function pageAround(node: NativeNode | null): Page | null {
	if (pages.size > 0)
		for (let at = node; at; at = at.parent) {
			const page = pages.get(at);
			if (page) return page;
		}
	return main;
}

/** The user did something on `node`: they are in its window. */
export function enterWindowOf(node: NativeNode | null): void {
	if (node && (pages.size > 0 || current !== main)) current = pageAround(node);
}

/** The page whose root is `node`, but the app's own. */
export const pageOf = (node: NativeNode | null): Page | undefined =>
	node ? pages.get(node) : undefined;

/** The size of the window `node` is in (reactive). */
export function sizeAround(node: NativeNode | null): Size {
	return (pageAround(node)?.size ?? viewportSize)();
}
