/**
 * `Intl`, for an app on a desktop: the standard's services on the ICU the
 * executable links, and the methods of `Number`, `Date`, `String` and
 * `Array` that go through them. Import it before anything that formats:
 * `js/run.ts` does.
 */
import { DateTimeFormat, type Default, type Need } from "./intl/dates.js";
import {
	calendars,
	canonicalList,
	canonicalTag,
	collations,
	defaultLocale,
	flag,
	join,
	LEGACY_CALENDARS,
	numberingSystems,
	optionsObject,
	pick,
	split,
	tagged,
	tags,
	type,
} from "./intl/locale.js";
import { native } from "./intl/native.js";
import { NumberFormat, PluralRules, units } from "./intl/numbers.js";
import {
	Collator,
	DisplayNames,
	ListFormat,
	RelativeTimeFormat,
	Segmenter,
} from "./intl/words.js";

const DAYS = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

class Locale {
	constructor(tag: unknown, given?: unknown) {
		if (typeof tag !== "string" && (typeof tag !== "object" || tag === null))
			throw new TypeError(
				"First argument to Intl.Locale constructor can't be empty or missing",
			);
		const options = optionsObject(given);
		const { base, keywords } = split(
			tags.get(tag as object) ?? canonicalTag(String(tag)),
		);
		const parts = parse(base);
		const part = (name: "language" | "script" | "region", ok: RegExp) => {
			if (options[name] === undefined) return;
			const value = String(options[name]);
			if (!ok.test(value)) throw new RangeError(`Incorrect ${name}: ${value}`);
			parts[name] = value;
		};
		part("language", /^(?:[a-z]{2,3}|[a-z]{5,8})$/i);
		part("script", /^[a-z]{4}$/i);
		part("region", /^(?:[a-z]{2}|\d{3})$/i);
		const set = (key: string, value: string | undefined) => {
			if (value !== undefined) keywords.set(key, value);
		};
		set("ca", type(options, "calendar"));
		set("co", type(options, "collation"));
		set("fw", firstDay(options.firstDayOfWeek));
		set("hc", pick(options, "hourCycle", ["h11", "h12", "h23", "h24"]));
		set("kf", pick(options, "caseFirst", ["upper", "lower", "false"]));
		set("kn", flag(options, "numeric")?.toString());
		set("nu", type(options, "numberingSystem"));
		tags.set(this, canonicalTag(join(unparse(parts), keywords)));
	}

	get baseName(): string {
		return split(tagOf(this)).base;
	}
	get language(): string {
		return parse(this.baseName).language;
	}
	get script(): string | undefined {
		return parse(this.baseName).script;
	}
	get region(): string | undefined {
		return parse(this.baseName).region;
	}
	get calendar(): string | undefined {
		return keyword(this, "ca");
	}
	get collation(): string | undefined {
		return keyword(this, "co");
	}
	get firstDayOfWeek(): string | undefined {
		return keyword(this, "fw");
	}
	get hourCycle(): string | undefined {
		return keyword(this, "hc");
	}
	get caseFirst(): string | undefined {
		return keyword(this, "kf");
	}
	get numeric(): boolean {
		const value = keyword(this, "kn");
		return value === "" || value === "true";
	}
	get numberingSystem(): string | undefined {
		return keyword(this, "nu");
	}

	maximize(): Locale {
		return relikely(this, native.maximize);
	}
	minimize(): Locale {
		return relikely(this, native.minimize);
	}
	toString(): string {
		return tagOf(this);
	}

	getWeekInfo(): { firstDay: number; weekend: number[]; minimalDays: number } {
		const [first = 2, minimalDays = 1, ...days] = native.week(tagOf(this));
		// ICU counts from Sunday, 1; the standard from Monday.
		const day = (n: number) => ((n + 5) % 7) + 1;
		const asked = DAYS.indexOf(this.firstDayOfWeek ?? "");
		return {
			firstDay: asked < 0 ? day(first) : asked + 1,
			weekend: days
				.flatMap((kind, i) => (kind === 0 ? [] : [day(i + 1)]))
				.sort((a, b) => a - b),
			minimalDays,
		};
	}
	getTextInfo(): { direction: "ltr" | "rtl" } {
		return { direction: native.isRtl(this.baseName) ? "rtl" : "ltr" };
	}
	getCalendars(): string[] {
		if (this.calendar) return [this.calendar];
		return native
			.calendars(this.baseName, true)
			.map((name) => LEGACY_CALENDARS[name] ?? name);
	}
	getCollations(): string[] {
		if (this.collation) return [this.collation];
		return collations(this.baseName, true);
	}
	getHourCycles(): string[] {
		if (this.hourCycle) return [this.hourCycle];
		const format = new DateTimeFormat(this.baseName, { hour: "numeric" });
		return [String(format.resolvedOptions().hourCycle)];
	}
	getNumberingSystems(): string[] {
		return [native.numberingSystem(tagOf(this))];
	}
	getTimeZones(): string[] | undefined {
		const { region } = this;
		if (region === undefined) return undefined;
		return native.zonesOf(region).sort();
	}
}

const tagOf = (locale: object): string => {
	const tag = tags.get(locale);
	if (tag === undefined) throw new TypeError("not an Intl.Locale");
	return tag;
};

const keyword = (locale: Locale, key: string): string | undefined =>
	split(tagOf(locale)).keywords.get(key);

function relikely(locale: Locale, by: (tag: string) => string): Locale {
	const { base, keywords } = split(tagOf(locale));
	return new Locale(join(by(base) || base, keywords));
}

function firstDay(value: unknown): string | undefined {
	if (value === undefined) return undefined;
	const day = String(value);
	return /^[0-7]$/.test(day) ? DAYS[(Number(day) + 6) % 7] : day;
}

interface TagParts {
	language: string;
	script?: string;
	region?: string;
	rest: string[];
}

function parse(base: string): TagParts {
	const [language = "und", ...parts] = base.split("-");
	const out: TagParts = { language, rest: [] };
	if (/^[a-z]{4}$/i.test(parts[0] ?? "")) out.script = parts.shift() as string;
	if (/^(?:[a-z]{2}|\d{3})$/i.test(parts[0] ?? ""))
		out.region = parts.shift() as string;
	out.rest = parts;
	return out;
}

const unparse = ({ language, script, region, rest }: TagParts): string =>
	[language, script, region, ...rest].filter((p) => p !== undefined).join("-");

function getCanonicalLocales(locales?: unknown): string[] {
	return canonicalList(locales);
}

function supportedValuesOf(key: unknown): string[] {
	const lists: Record<string, () => string[]> = {
		calendar: calendars,
		collation: () => collations(""),
		currency: () => native.currencies(),
		numberingSystem: () => [...numberingSystems()],
		timeZone: () =>
			native
				.zonesOf("")
				.filter((zone) => /^(?!Etc\/|SystemV\/)\w+\//.test(zone)),
		unit: units,
	};
	const list = lists[String(key)];
	if (list === undefined) throw new RangeError(`Invalid key : ${String(key)}`);
	return [...new Set(list())].sort();
}

// ─── the globals ────────────────────────────────────────────────────────────

type Constructor = new (...args: unknown[]) => object;

/** A class one may call without `new`, as the standard's oldest three. */
function callable(from: Constructor, length = 0): Constructor {
	const out = function (this: unknown, locales?: unknown, options?: unknown) {
		return Reflect.construct(from, [locales, options], new.target ?? out);
	} as unknown as Constructor;
	Object.defineProperty(out, "name", { value: from.name, configurable: true });
	Object.defineProperty(out, "length", { value: length, configurable: true });
	Object.defineProperty(out, "prototype", {
		value: from.prototype,
		writable: false,
	});
	Object.defineProperty(from.prototype, "constructor", {
		value: out,
		writable: true,
		configurable: true,
	});
	Object.defineProperty(out, "supportedLocalesOf", {
		value: Reflect.get(from, "supportedLocalesOf"),
		writable: true,
		configurable: true,
	});
	return out;
}

const hidden = (target: object, values: Record<string, unknown>) => {
	for (const [name, value] of Object.entries(values)) {
		Object.defineProperty(target, name, {
			value,
			writable: true,
			configurable: true,
		});
	}
};

/** The last few formats of `toLocaleString` and the like: making one is slow. */
function kept<T>(make: (locales: unknown, options: unknown) => T) {
	const last = new Map<string, T>();
	return (locales: unknown, options: unknown): T => {
		// An object of one's own may answer otherwise the next time.
		const simple =
			(locales === undefined || typeof locales === "string") &&
			(options === undefined ||
				(options !== null &&
					Object.getPrototypeOf(options) === Object.prototype));
		if (!simple) return make(locales, options);
		const key = JSON.stringify([locales ?? null, options ?? null]);
		let format = last.get(key);
		if (format === undefined) {
			format = make(locales, options);
			if (last.size >= 32) last.delete(last.keys().next().value as string);
			last.set(key, format);
		}
		return format;
	};
}

const numbers = kept((locales, options) => new NumberFormat(locales, options));
const collators = kept((locales, options) => new Collator(locales, options));
const dates = (need: Need, fallback: Default) =>
	kept(
		(locales, options) => new DateTimeFormat(locales, options, need, fallback),
	);

function dateMethod(name: string, need: Need, fallback: Default) {
	const formats = dates(need, fallback);
	return {
		[name](this: Date, locales?: unknown, options?: unknown): string {
			const at = Date.prototype.getTime.call(this);
			if (Number.isNaN(at)) return "Invalid Date";
			return formats(locales, options).format(at);
		},
	};
}

function caseMethod(name: string, change: typeof native.lower) {
	return {
		[name](this: string, locales?: unknown): string {
			const [tag = defaultLocale()] = canonicalList(locales);
			return change(tag, String(this));
		},
	};
}

/** ES2024's rule: the elements' own `toLocaleString`, joined. */
function joinLocalized(
	this: ArrayLike<unknown>,
	locales?: unknown,
	options?: unknown,
): string {
	return Array.from(this, (item) =>
		item === undefined || item === null
			? ""
			: String(
					(item as Date).toLocaleString(locales as string, options as object),
				),
	).join(",");
}

if (native !== undefined) {
	const services = {
		Collator: callable(Collator),
		DateTimeFormat: callable(DateTimeFormat as Constructor),
		NumberFormat: callable(NumberFormat),
		DisplayNames,
		ListFormat,
		Locale,
		PluralRules,
		RelativeTimeFormat,
		Segmenter,
	};
	const intl = {};
	Object.defineProperty(intl, Symbol.toStringTag, {
		value: "Intl",
		configurable: true,
	});
	hidden(intl, { ...services, getCanonicalLocales, supportedValuesOf });
	for (const [name, service] of Object.entries(services)) tagged(service, name);
	hidden(globalThis, { Intl: intl });

	hidden(Number.prototype, {
		toLocaleString(this: number, locales?: unknown, options?: unknown) {
			return numbers(locales, options).format(
				Number.prototype.valueOf.call(this),
			);
		},
	});
	hidden(BigInt.prototype, {
		toLocaleString(this: bigint, locales?: unknown, options?: unknown) {
			return numbers(locales, options).format(
				BigInt.prototype.valueOf.call(this),
			);
		},
	});
	hidden(Date.prototype, {
		...dateMethod("toLocaleString", "any", "all"),
		...dateMethod("toLocaleDateString", "date", "date"),
		...dateMethod("toLocaleTimeString", "time", "time"),
	});
	hidden(String.prototype, {
		localeCompare(
			this: string,
			that: unknown,
			locales?: unknown,
			options?: unknown,
		) {
			return collators(locales, options).compare(String(this), that);
		},
		...caseMethod("toLocaleLowerCase", native.lower),
		...caseMethod("toLocaleUpperCase", native.upper),
	});
	hidden(Array.prototype, { toLocaleString: joinLocalized });
}
