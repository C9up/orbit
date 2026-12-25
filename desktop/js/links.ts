/**
 * What opens outside the app, on the native module OrbitWindows
 * (src/windows.rs): a page in the user's browser, a message to an address.
 */
import { nativeModule } from "../../src/modules.js";

interface NativeLinks {
	browse(url: string): void;
}

/** Open an `http:`, `https:`, `mailto:` or `tel:` address. It throws for any other. */
export function openUrl(url: string): void {
	nativeModule<NativeLinks>("OrbitWindows").browse(url);
}

/** A pressed `<a href>`, unless the app's pages follow it. */
export function followLink(href: string): void {
	// A place in the page: there is none to go to.
	if (!href.startsWith("#")) openUrl(href);
}
