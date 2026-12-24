/** `Intl`'s collator, lists, relative times, names and segments. */
import {
	canonicalList,
	canonicalTag,
	collations,
	flag,
	isCalendar,
	join,
	numberingSystems,
	type Options,
	optionsObject,
	pick,
	present,
	type Resolved,
	resolve,
	supported,
	type,
} from "./locale.js";
import { type Handle, native, runs } from "./native.js";
import { NumberFormat } from "./numbers.js";

const MATCHERS = ["lookup", "best fit"] as const;
const matcher = (options: Options) =>
	pick(options, "localeMatcher", MATCHERS, "best fit");

// ICU's attributes of a collator, and their values.
const ALTERNATE = 1;
const CASE_FIRST = 2;
const CASE_LEVEL = 3;
const NORMALIZATION = 4;
const STRENGTH = 5;
const NUMERIC = 7;
const [OFF, ON, SHIFTED, NON_IGNORABLE] = [16, 17, 20, 21];
const CASES: Record<string, number> = { false: OFF, lower: 24, upper: 25 };

export class Collator {
	#resolved: Resolved;
	#options: Options;
	#collator: Handle;
	#bound: ((x: unknown, y: unknown) => number) | undefined;

	constructor(locales?: unknown, given?: unknown) {
		const options = optionsObject(given);
		const requested = canonicalList(locales);
		const usage = pick(options, "usage", ["sort", "search"], "sort");
		matcher(options);
		const numeric = flag(options, "numeric");
		const caseFirst = pick(options, "caseFirst", ["upper", "lower", "false"]);
		this.#resolved = resolve(
			requested,
			{
				co: usage === "search" ? null : type(options, "collation"),
				kf: caseFirst,
				kn: numeric === undefined ? undefined : String(numeric),
			},
			(key, value, base) =>
				key === "co"
					? collations(base).includes(value)
					: key === "kf"
						? value in CASES
						: value === "true" || value === "false",
		);
		const { base, keywords } = this.#resolved;
		const icu = new Map(keywords);
		icu.delete("kn");
		icu.delete("kf");
		if (usage === "search") icu.set("co", "search");
		const sensitivity = pick(options, "sensitivity", [
			"base",
			"accent",
			"case",
			"variant",
		]);
		const ignorePunctuation = flag(options, "ignorePunctuation");
		const attributes = [NORMALIZATION, ON];
		attributes.push(NUMERIC, keywords.get("kn") === "true" ? ON : OFF);
		const first = keywords.get("kf");
		if (first !== undefined)
			attributes.push(CASE_FIRST, CASES[first] as number);
		// By default a word's case and accents count, in a search too.
		const strength = { base: 0, accent: 1, case: 0, variant: 2 };
		attributes.push(STRENGTH, strength[sensitivity ?? "variant"]);
		if (sensitivity === "case") attributes.push(CASE_LEVEL, ON);
		if (ignorePunctuation !== undefined)
			attributes.push(ALTERNATE, ignorePunctuation ? SHIFTED : NON_IGNORABLE);
		this.#collator = native.collator(join(base, icu), attributes);
		const cases = native.collatorAttribute(this.#collator, CASE_FIRST);
		this.#options = {
			usage,
			sensitivity: sensitivity ?? "variant",
			ignorePunctuation:
				native.collatorAttribute(this.#collator, ALTERNATE) === SHIFTED,
			collation: keywords.get("co") ?? "default",
			numeric: keywords.get("kn") === "true",
			caseFirst: Object.keys(CASES).find((name) => CASES[name] === cases),
		};
	}

	static supportedLocalesOf(locales?: unknown, options?: unknown): string[] {
		return supported(locales, options);
	}

	get compare(): (x: unknown, y: unknown) => number {
		this.#bound ??= (x, y) =>
			native.compare(this.#collator, String(x), String(y));
		return this.#bound;
	}

	resolvedOptions(): Options {
		return present({ locale: this.#resolved.locale, ...this.#options });
	}
}

type Part = { type: string; value: string; unit?: string };

const WIDTHS = ["long", "short", "narrow"] as const;

/** "Or", for an ICU too old to write such a list. */
const OR: Record<string, string> = {
	da: "eller",
	de: "oder",
	en: "or",
	es: "o",
	fr: "ou",
	it: "o",
	nb: "eller",
	nl: "of",
	pl: "lub",
	pt: "ou",
	ru: "или",
	sv: "eller",
	tr: "veya",
	uk: "або",
};

export class ListFormat {
	#resolved: Resolved;
	#type: string;
	#style: string;
	#list: Handle | null;

	constructor(locales?: unknown, given?: unknown) {
		const requested = canonicalList(locales);
		const options = strictOptions(given);
		matcher(options);
		this.#resolved = resolve(requested, {}, () => false);
		const types = ["conjunction", "disjunction", "unit"] as const;
		const kind = pick(options, "type", types, "conjunction");
		const width = pick(options, "style", WIDTHS, "long");
		this.#type = kind;
		this.#style = width;
		const { base } = this.#resolved;
		const index = types.indexOf(kind);
		this.#list =
			native.list(base, index, WIDTHS.indexOf(width)) ??
			// A short "and" is nearly the long one.
			(index === 0 ? native.list(base, 0, 0) : null);
	}

	static supportedLocalesOf(locales?: unknown, options?: unknown): string[] {
		return supported(locales, options);
	}

	format(list?: Iterable<string>): string {
		const items = words(list);
		return this.#list === null
			? this.#joined(items)
					.map((part) => part.value)
					.join("")
			: native.formatList(this.#list, items, false);
	}

	formatToParts(list?: Iterable<string>): Part[] {
		const items = words(list);
		if (items.length === 0) return [];
		if (this.#list === null) return this.#joined(items);
		return runs(native.formatList(this.#list, items, true)).map((run) => ({
			type: run.fields.some(
				({ category, field }) => category === 3 && field === 1,
			)
				? "element"
				: "literal",
			value: run.value,
		}));
	}

	/** Without ICU's help: its word for "or", else signs all may read. */
	#joined(items: string[]): Part[] {
		const [language = ""] = this.#resolved.base.split("-");
		const or = this.#type === "disjunction" ? OR[language] : undefined;
		const comma = this.#type === "unit" || or ? ", " : " / ";
		return items.flatMap((value, i) => {
			const last = i > 0 && i === items.length - 1;
			const between = last && or ? ` ${or} ` : comma;
			const item = { type: "element", value };
			return i === 0 ? [item] : [{ type: "literal", value: between }, item];
		});
	}

	resolvedOptions(): Options {
		return {
			locale: this.#resolved.locale,
			type: this.#type,
			style: this.#style,
		};
	}
}

function words(list: Iterable<unknown> | undefined): string[] {
	const out: string[] = [];
	for (const item of list ?? []) {
		if (typeof item !== "string")
			throw new TypeError("Iterable yielded a non-String value");
		out.push(item);
	}
	return out;
}

/** The later services take no options but an object's. */
function strictOptions(given: unknown): Options {
	if (given !== undefined && Object(given) !== given)
		throw new TypeError("Incorrect options information provided");
	return optionsObject(given);
}

const TIME_UNITS = [
	"year",
	"quarter",
	"month",
	"week",
	"day",
	"hour",
	"minute",
	"second",
];

export class RelativeTimeFormat {
	#resolved: Resolved;
	#style: string;
	#numeric: string;
	#format: Handle;
	#numbers: NumberFormat;

	constructor(locales?: unknown, given?: unknown) {
		const requested = canonicalList(locales);
		const options = optionsObject(given);
		matcher(options);
		this.#resolved = resolve(
			requested,
			{ nu: type(options, "numberingSystem") },
			(_, value) => numberingSystems().has(value),
		);
		const width = pick(options, "style", WIDTHS, "long");
		this.#style = width;
		this.#numeric = pick(options, "numeric", ["always", "auto"], "always");
		const tag = join(this.#resolved.base, this.#resolved.keywords);
		this.#format = native.relative(tag, WIDTHS.indexOf(width));
		this.#numbers = new NumberFormat(tag);
	}

	static supportedLocalesOf(locales?: unknown, options?: unknown): string[] {
		return supported(locales, options);
	}

	format(value: unknown, unit: unknown): string {
		const [number, index] = relativeTime(value, unit);
		return native.formatRelative(
			this.#format,
			number,
			index,
			this.#numeric === "always",
			false,
		);
	}

	formatToParts(value: unknown, unit: unknown): Part[] {
		const [number, index] = relativeTime(value, unit);
		const text = native.formatRelative(
			this.#format,
			number,
			index,
			this.#numeric === "always",
			true,
		);
		const digits = this.#numbers.formatToParts(Math.abs(number));
		const written = digits.map((part) => part.value).join("");
		const at = text[0].indexOf(written);
		const has = text.some((v, i) => i % 4 === 1 && v === 2);
		if (!has || at < 0) return [{ type: "literal", value: text[0] }];
		const name = TIME_UNITS[index] as string;
		return [
			{ type: "literal", value: text[0].slice(0, at) },
			...digits.map((part) => ({ ...part, unit: name })),
			{ type: "literal", value: text[0].slice(at + written.length) },
		].filter((part) => part.value !== "");
	}

	resolvedOptions(): Options {
		const { base, keywords, locale } = this.#resolved;
		return {
			locale,
			style: this.#style,
			numeric: this.#numeric,
			numberingSystem: native.numberingSystem(join(base, keywords)),
		};
	}
}

function relativeTime(value: unknown, unit: unknown): [number, number] {
	const number = Number(value);
	const name = String(unit);
	const index = TIME_UNITS.indexOf(name.replace(/s$/, ""));
	if (index < 0)
		throw new RangeError(`Invalid unit argument for format() '${name}'`);
	if (!Number.isFinite(number))
		throw new RangeError(
			"Value need to be finite number for Intl.RelativeTimeFormat.prototype.format()",
		);
	return [number, index];
}

/** ICU's numbers for the fields of a date. */
const FIELDS: Record<string, number> = {
	era: 0,
	year: 1,
	quarter: 2,
	month: 3,
	weekOfYear: 4,
	weekday: 6,
	day: 9,
	dayPeriod: 10,
	hour: 11,
	minute: 12,
	second: 13,
	timeZoneName: 15,
};

export class DisplayNames {
	#resolved: Resolved;
	#options: Options;
	#names: Handle;

	constructor(locales?: unknown, given?: unknown) {
		const requested = canonicalList(locales);
		if (given === undefined)
			throw new TypeError('Required option "type" must not be undefined');
		const options = strictOptions(given);
		matcher(options);
		const width = pick(options, "style", ["narrow", "short", "long"], "long");
		const kind = pick(options, "type", [
			"language",
			"region",
			"script",
			"currency",
			"calendar",
			"dateTimeField",
		]);
		if (kind === undefined)
			throw new TypeError('Required option "type" must not be undefined');
		const fallback = pick(options, "fallback", ["code", "none"], "code");
		const dialect = pick(
			options,
			"languageDisplay",
			["dialect", "standard"],
			"dialect",
		);
		this.#resolved = resolve(requested, {}, () => false);
		this.#names = native.names(
			this.#resolved.base,
			width !== "long",
			dialect === "dialect",
		);
		this.#options = {
			style: width,
			type: kind,
			fallback,
			languageDisplay: kind === "language" ? dialect : undefined,
		};
	}

	static supportedLocalesOf(locales?: unknown, options?: unknown): string[] {
		return supported(locales, options);
	}

	of(code: unknown): string | undefined {
		const { type: kind, fallback, style } = this.#options;
		const name = canonicalCode(kind as string, String(code));
		const { base } = this.#resolved;
		let found: string;
		if (kind === "currency") {
			// By name whatever the style, as browsers do.
			found = native.currencyName(base, name, 1);
		} else if (kind === "dateTimeField")
			found = native.fieldName(
				base,
				FIELDS[name] as number,
				WIDTHS.indexOf(style as "long"),
			);
		else found = native.nameOf(this.#names, kind as string, name);
		if (found !== "" && found !== name) return found;
		return fallback === "code" ? name : undefined;
	}

	resolvedOptions(): Options {
		return present({ locale: this.#resolved.locale, ...this.#options });
	}
}

function canonicalCode(kind: string, code: string): string {
	const refuse = () =>
		new RangeError("Invalid argument to Intl.DisplayNames.prototype.of");
	const matches = (pattern: RegExp) => {
		if (!pattern.test(code)) throw refuse();
	};
	switch (kind) {
		case "language":
			if (/-(?:[a-z0-9])-/i.test(code)) throw refuse();
			return canonicalTag(code);
		case "region":
			matches(/^(?:[a-z]{2}|\d{3})$/i);
			return code.toUpperCase();
		case "script":
			matches(/^[a-z]{4}$/i);
			return code[0]?.toUpperCase() + code.slice(1).toLowerCase();
		case "currency":
			matches(/^[a-z]{3}$/i);
			return code.toUpperCase();
		case "calendar": {
			const name = code.toLowerCase();
			matches(/^[a-z0-9]{3,8}(?:-[a-z0-9]{3,8})*$/i);
			return isCalendar(name) && name === "gregory" ? "gregorian" : name;
		}
		default:
			if (!(code in FIELDS)) throw refuse();
			return code;
	}
}

interface Segment {
	segment: string;
	index: number;
	input: string;
	isWordLike?: boolean;
}

const GRANULARITIES = ["grapheme", "word", "sentence"] as const;

export class Segmenter {
	#resolved: Resolved;
	#granularity: (typeof GRANULARITIES)[number];

	constructor(locales?: unknown, given?: unknown) {
		const requested = canonicalList(locales);
		const options = strictOptions(given);
		matcher(options);
		this.#resolved = resolve(requested, {}, () => false);
		this.#granularity = pick(options, "granularity", GRANULARITIES, "grapheme");
	}

	static supportedLocalesOf(locales?: unknown, options?: unknown): string[] {
		return supported(locales, options);
	}

	segment(text: unknown): Segments {
		const input = String(text);
		// Characters 0, words 1, sentences 3: ICU has lines at 2.
		const kind = { grapheme: 0, word: 1, sentence: 3 }[this.#granularity];
		const ends = native.segments(this.#resolved.base, kind, input);
		const all: Segment[] = [];
		let index = 0;
		for (let i = 0; i < ends.length; i += 2) {
			const end = ends[i] as number;
			const segment: Segment = {
				segment: input.slice(index, end),
				index,
				input,
			};
			// Below 100 are spaces and punctuation.
			if (kind === 1) segment.isWordLike = (ends[i + 1] as number) >= 100;
			all.push(segment);
			index = end;
		}
		return new Segments(all);
	}

	resolvedOptions(): Options {
		return {
			locale: this.#resolved.locale,
			granularity: this.#granularity,
		};
	}
}

class Segments {
	#all: Segment[];

	constructor(all: Segment[]) {
		this.#all = all;
	}

	containing(at?: unknown): Segment | undefined {
		const index = Math.trunc(Number(at)) || 0;
		const found = this.#all.find(
			(s) => index >= s.index && index < s.index + s.segment.length,
		);
		return found && { ...found };
	}

	*[Symbol.iterator](): Generator<Segment> {
		for (const segment of this.#all) yield { ...segment };
	}
}
