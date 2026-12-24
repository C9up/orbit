/** Language tags, what of them ICU has, and reading options as ECMA-402 does. */
import { native } from "./native.js";

export type Locales = string | Intl.Locale | readonly (string | Intl.Locale)[];
export type Options = Record<string, unknown>;

const TAG = (() => {
	const variant = "(?:[a-z0-9]{5,8}|[0-9][a-z0-9]{3})";
	const language = `(?:[a-z]{2,3}|[a-z]{5,8})(?:-[a-z]{4})?(?:-(?:[a-z]{2}|[0-9]{3}))?(?:-${variant})*`;
	return new RegExp(
		`^${language}(?:-[0-9a-wy-z](?:-[a-z0-9]{2,8})+)*(?:-x(?:-[a-z0-9]{1,8})+)?$`,
		"i",
	);
})();
/** A keyword's value: `gregory`, `islamic-civil`. */
const TYPE = /^[a-z0-9]{3,8}(?:-[a-z0-9]{3,8})*$/i;

/** The locale an `Intl.Locale` was made from, without its own `toString`. */
export const tags = new WeakMap<object, string>();

export function canonicalTag(tag: string): string {
	const refuse = () =>
		new RangeError(`Incorrect locale information provided: ${tag}`);
	if (!TAG.test(tag)) throw refuse();
	const [before = ""] = tag.toLowerCase().split("-x-");
	const parts = before.split("-");
	const extension = parts.findIndex((part, i) => i > 0 && part.length === 1);
	const base = extension < 0 ? parts : parts.slice(0, extension);
	const variants = base.slice(1).filter((p) => /^(?:.{5,8}|\d.{3})$/.test(p));
	const singletons = parts.filter((part, i) => i > 0 && part.length === 1);
	if (
		new Set(variants).size < variants.length ||
		new Set(singletons).size < singletons.length
	)
		throw refuse();
	const canonical = native.canonical(tag);
	if (canonical === "") throw refuse();
	return canonical;
}

export function canonicalList(locales: unknown): string[] {
	if (locales === undefined) return [];
	if (locales === null)
		throw new TypeError("Cannot convert undefined or null to object");
	const list =
		typeof locales === "string" || tags.has(locales as object)
			? [locales]
			: Array.from(Object(locales) as ArrayLike<unknown>);
	const out = new Set<string>();
	for (const locale of list) {
		if (
			typeof locale !== "string" &&
			(typeof locale !== "object" || locale === null)
		)
			throw new TypeError("Incorrect locale information provided");
		const known = typeof locale === "object" ? tags.get(locale) : undefined;
		out.add(known ?? canonicalTag(String(locale)));
	}
	return [...out];
}

/** `-u-` keywords of a tag, and the tag without them. */
export function split(tag: string): {
	base: string;
	keywords: Map<string, string>;
} {
	const keywords = new Map<string, string>();
	const found = /-u((?:-[a-z0-9]{2,8})+)/.exec(tag);
	// Past `-x-` all is private.
	if (found === null || /-x-/.test(tag.slice(0, found.index)))
		return { base: tag, keywords };
	let key = "";
	for (const part of (found[1] as string).slice(1).split("-")) {
		if (part.length === 2) {
			key = part;
			keywords.set(key, "");
		} else if (key !== "") {
			const value = keywords.get(key);
			keywords.set(key, value ? `${value}-${part}` : part);
		}
	}
	return { base: tag.replace(found[0], ""), keywords };
}

export function join(base: string, keywords: Map<string, string>): string {
	if (keywords.size === 0) return base;
	const list = [...keywords]
		.sort(([a], [b]) => (a < b ? -1 : 1))
		.map(([key, value]) =>
			value === "" || value === "true" ? key : `${key}-${value}`,
		);
	const at = base.indexOf("-x-");
	const [head, tail] =
		at < 0 ? [base, ""] : [base.slice(0, at), base.slice(at)];
	return `${head}-u-${list.join("-")}${tail}`;
}

/** The longest start of a tag that ICU has. */
function best(base: string): string | undefined {
	let candidate = base.replace(/-[a-wyz0-9]-.*$/i, "");
	while (candidate !== "") {
		if (native.has(candidate)) return candidate;
		const at = candidate.lastIndexOf("-");
		if (at < 0) return undefined;
		candidate = candidate.slice(0, at);
	}
	return undefined;
}

let own: string | undefined;

/** The system's language; without one (`LANG=C`), American English. */
export function defaultLocale(): string {
	if (own === undefined) {
		const system = native.defaultLocale();
		const { base } = split(system);
		own = (/posix/i.test(system) ? undefined : best(base)) ?? "en-US";
	}
	return own;
}

export function supported(locales: unknown, options: unknown): string[] {
	const list = canonicalList(locales);
	const given = options === undefined ? {} : (Object(options) as Options);
	pick(given, "localeMatcher", ["lookup", "best fit"], "best fit");
	return list.filter((tag) => best(split(tag).base) !== undefined);
}

/** Whether ICU knows a keyword's value for a locale. */
export type Knows = (key: string, value: string, base: string) => boolean;

export interface Resolved {
	/** What `resolvedOptions().locale` says. */
	locale: string;
	base: string;
	/** The keywords in force, from the options, then the locale. */
	keywords: Map<string, string>;
}

/** ECMA-402's ResolveLocale, for the `keys` a service takes. */
export function resolve(
	requested: string[],
	asked: Record<string, string | null | undefined>,
	knows: Knows,
): Resolved {
	let base: string | undefined;
	let given = new Map<string, string>();
	for (const tag of requested) {
		const parts = split(tag);
		base = best(parts.base);
		if (base !== undefined) {
			given = parts.keywords;
			break;
		}
	}
	base ??= defaultLocale();
	const keywords = new Map<string, string>();
	const shown = new Map<string, string>();
	for (const [key, option] of Object.entries(asked)) {
		const said = given.get(key);
		const value = said === "" ? "true" : said;
		if (value !== undefined && knows(key, value, base)) {
			keywords.set(key, value);
			shown.set(key, value);
		}
		if (option === null) {
			keywords.delete(key);
			shown.delete(key);
		} else if (
			option !== undefined &&
			option !== keywords.get(key) &&
			knows(key, option, base)
		) {
			keywords.set(key, option);
			shown.delete(key);
		}
	}
	return { locale: join(base, shown), base, keywords };
}

let systems: Set<string> | undefined;

export function numberingSystems(): Set<string> {
	systems ??= new Set(native.numberingSystems());
	return systems;
}

export const LEGACY_CALENDARS: Record<string, string> = {
	gregorian: "gregory",
	"ethiopic-amete-alem": "ethioaa",
};

const LEGACY_COLLATIONS: Record<string, string> = {
	dictionary: "dict",
	gb2312han: "gb2312",
	phonebook: "phonebk",
	traditional: "trad",
};

/** The orders one may ask for: `und` has some, a language its own. */
export function collations(tag: string, common = false): string[] {
	const all = native
		.collations(tag, common)
		.map((name) => LEGACY_COLLATIONS[name] ?? name)
		.filter((name) => !/^(?:standard|search|private.*)$/.test(name));
	return [...new Set(all)].sort();
}

export function calendars(): string[] {
	const all = native
		.calendars("und", false)
		.map((name) => LEGACY_CALENDARS[name] ?? name)
		.filter((name) => name !== "unknown");
	return [...new Set(all)].sort();
}

let known: Set<string> | undefined;

export function isCalendar(name: string): boolean {
	known ??= new Set(calendars());
	return known.has(name);
}

// ─── options ────────────────────────────────────────────────────────────────

export function optionsObject(options: unknown): Options {
	if (options === undefined) return Object.create(null) as Options;
	if (options === null)
		throw new TypeError("Cannot convert undefined or null to object");
	return Object(options) as Options;
}

export function pick<T extends string>(
	options: Options,
	name: string,
	values: readonly T[],
	fallback: T,
): T;
export function pick<T extends string>(
	options: Options,
	name: string,
	values: readonly T[],
): T | undefined;
export function pick(
	options: Options,
	name: string,
	values: readonly string[],
	fallback?: string,
): string | undefined {
	const value = options[name];
	if (value === undefined) return fallback;
	const text = String(value);
	if (!values.includes(text))
		throw new RangeError(
			`Value ${text} out of range for Intl options property ${name}`,
		);
	return text;
}

export function flag(options: Options, name: string): boolean | undefined {
	const value = options[name];
	return value === undefined ? undefined : Boolean(value);
}

export function whole(
	value: unknown,
	name: string,
	min: number,
	max: number,
): number | undefined {
	if (value === undefined) return undefined;
	const number = Number(value);
	if (!(number >= min && number <= max))
		throw new RangeError(`${name} value is out of range.`);
	return Math.floor(number);
}

/** A keyword's value given as an option. */
export function type(options: Options, name: string): string | undefined {
	const value = options[name];
	if (value === undefined) return undefined;
	const text = String(value);
	if (!TYPE.test(text)) throw new RangeError(`Invalid ${name} : ${text}`);
	return text.toLowerCase();
}

/** Leave out what is undefined, as `resolvedOptions` does. */
export function present<T extends object>(options: T): T {
	for (const key of Object.keys(options)) {
		if (Reflect.get(options, key) === undefined)
			Reflect.deleteProperty(options, key);
	}
	return options;
}

export function tagged(service: { prototype: object }, name: string): void {
	Object.defineProperty(service.prototype, Symbol.toStringTag, {
		value: `Intl.${name}`,
		configurable: true,
	});
}
