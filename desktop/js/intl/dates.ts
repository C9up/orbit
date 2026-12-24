/** `Intl.DateTimeFormat`, through ICU's date patterns. */
import {
	canonicalList,
	flag,
	isCalendar,
	join,
	LEGACY_CALENDARS,
	numberingSystems,
	type Options,
	optionsObject,
	pick,
	present,
	type Resolved,
	resolve,
	supported,
	type,
	whole,
} from "./locale.js";
import { type Handle, native, type Run, runs } from "./native.js";

/** What each component may be, and the letters that ask ICU for it. */
const COMPONENTS: Record<string, Record<string, string>> = {
	weekday: { narrow: "EEEEE", short: "EEE", long: "EEEE" },
	era: { narrow: "GGGGG", short: "GGG", long: "GGGG" },
	year: { "2-digit": "yy", numeric: "y" },
	month: {
		"2-digit": "MM",
		numeric: "M",
		narrow: "MMMMM",
		short: "MMM",
		long: "MMMM",
	},
	day: { "2-digit": "dd", numeric: "d" },
	dayPeriod: { narrow: "BBBBB", short: "B", long: "BBBB" },
	hour: { "2-digit": "jj", numeric: "j" },
	minute: { "2-digit": "mm", numeric: "m" },
	second: { "2-digit": "ss", numeric: "s" },
	fractionalSecondDigits: { 1: "S", 2: "SS", 3: "SSS" },
	timeZoneName: {
		short: "z",
		long: "zzzz",
		shortOffset: "O",
		longOffset: "OOOO",
		shortGeneric: "v",
		longGeneric: "vvvv",
	},
};
const DATE = ["weekday", "year", "month", "day"];
const TIME = [
	"dayPeriod",
	"hour",
	"minute",
	"second",
	"fractionalSecondDigits",
];
const STYLES = ["full", "long", "medium", "short"] as const;
const CYCLES: Record<string, string> = {
	h11: "K",
	h12: "h",
	h23: "H",
	h24: "k",
};

/** A pattern's runs of a letter, its quoted text kept apart. */
function pieces(pattern: string): string[] {
	return pattern.match(/'(?:[^']|'')*'|([a-zA-Z])\1*|[^a-zA-Z']+/g) ?? [];
}

const hourOf = (pattern: string): string | undefined =>
	pieces(pattern).find((piece) => /^[hHkK]/.test(piece))?.[0];

const cycleOf = (letter: string | undefined): string | undefined =>
	Object.keys(CYCLES).find((cycle) => CYCLES[cycle] === letter);

/** The pattern with its hour counted another way: `HH` to `kk`. */
const withHour = (pattern: string, letter: string): string =>
	pieces(pattern)
		.map((piece) =>
			/^[hHkK]/.test(piece) ? letter.repeat(piece.length) : piece,
		)
		.join("");

/** What a pattern shows, as options: a locale may have changed a length. */
function components(pattern: string): Options {
	// In the order the standard lists them.
	const out: Options = Object.fromEntries(
		Object.keys(COMPONENTS).map((name) => [name, undefined]),
	);
	const width = (n: number) =>
		n === 5 ? "narrow" : n === 4 ? "long" : "short";
	const digits = (n: number) => (n === 2 ? "2-digit" : "numeric");
	for (const piece of pieces(pattern)) {
		const n = piece.length;
		if (/^[Eec]/.test(piece)) out.weekday = width(n);
		else if (/^G/.test(piece)) out.era = width(n);
		else if (/^[yurU]/.test(piece)) out.year = digits(n);
		else if (/^[ML]/.test(piece)) out.month = n < 3 ? digits(n) : width(n);
		else if (/^d/.test(piece)) out.day = digits(n);
		else if (/^B/.test(piece)) out.dayPeriod = width(n);
		else if (/^[hHkK]/.test(piece)) out.hour = digits(n);
		else if (/^m/.test(piece)) out.minute = digits(n);
		else if (/^s/.test(piece)) out.second = digits(n);
		else if (/^S/.test(piece)) out.fractionalSecondDigits = n;
		else if (/^z/.test(piece)) out.timeZoneName = n < 4 ? "short" : "long";
		else if (/^O/.test(piece))
			out.timeZoneName = n < 4 ? "shortOffset" : "longOffset";
		else if (/^v/.test(piece))
			out.timeZoneName = n < 4 ? "shortGeneric" : "longGeneric";
	}
	return out;
}

let zones: Map<string, string> | undefined;

export function timeZones(): Map<string, string> {
	zones ??= new Map(native.timeZones().map((z) => [z.toUpperCase(), z]));
	return zones;
}

/** ICU's name of a zone, and the one the standard shows. */
function zoneOf(given: unknown): { icu: string; shown: string } {
	if (given === undefined) {
		const system = native.defaultTimeZone();
		const shown = /^(?:Etc\/)?(?:UTC|GMT|Unknown|UCT)$/.test(system)
			? "UTC"
			: system;
		return { icu: shown, shown };
	}
	const text = String(given);
	const offset = /^([+-])([01]\d|2[0-3])(?::?([0-5]\d))?$/.exec(text);
	if (offset) {
		const [, sign, hours, minutes = "00"] = offset;
		const zero = hours === "00" && minutes === "00";
		return {
			icu: `GMT${sign}${hours}:${minutes}`,
			shown: `${zero ? "+" : sign}${hours}:${minutes}`,
		};
	}
	const name = timeZones().get(text.toUpperCase());
	if (name === undefined || /^Etc\/Unknown$/i.test(name))
		throw new RangeError(`Invalid time zone specified: ${text}`);
	const utc = /^(?:Etc\/)?(?:UTC|GMT|GMT0|UCT|Zulu|Universal|Greenwich)$/;
	const shown = utc.test(name) ? "UTC" : name;
	return { icu: shown, shown };
}

const FIELDS: Record<number, string> = {
	0: "era",
	1: "year",
	2: "month",
	3: "day",
	4: "hour",
	5: "hour",
	6: "minute",
	7: "second",
	8: "fractionalSecond",
	9: "weekday",
	14: "dayPeriod",
	15: "hour",
	16: "hour",
	17: "timeZoneName",
	19: "weekday",
	20: "year",
	23: "timeZoneName",
	24: "timeZoneName",
	25: "weekday",
	26: "month",
	29: "timeZoneName",
	30: "yearName",
	31: "timeZoneName",
	32: "timeZoneName",
	33: "timeZoneName",
	34: "relatedYear",
	35: "dayPeriod",
	36: "dayPeriod",
};

type Part = { type: string; value: string; source?: string };

const partOf = (run: Run): string =>
	FIELDS[run.fields.find(({ category }) => category === 1)?.field ?? -1] ??
	"literal";

/** CLDR's narrow no-break space before AM and PM, which browsers write plain. */
const plain = (text: string) => text.replace(/\u202f/g, " ");

const LIMIT = 8.64e15;

function timeOf(value: unknown): number {
	const at = value === undefined ? Date.now() : Number(value);
	if (!(Math.abs(at) <= LIMIT)) throw new RangeError("Invalid time value");
	return Math.trunc(at) + 0;
}

export type Need = "date" | "time" | "any";
export type Default = "date" | "time" | "all";

export class DateTimeFormat {
	#resolved: Resolved;
	#zone: { icu: string; shown: string };
	#pattern: string;
	#cycle: string | undefined;
	#styles: Options;
	#format: Handle;
	#range: Handle | undefined;
	#bound: ((date?: unknown) => string) | undefined;

	/** `need` and `fallback`: what `toLocaleDateString` and the like ask for. */
	constructor(
		locales?: unknown,
		given?: unknown,
		need: Need = "any",
		fallback: Default = "date",
	) {
		const options = optionsObject(given);
		const requested = canonicalList(locales);
		pick(options, "localeMatcher", ["lookup", "best fit"], "best fit");
		const hour12 = flag(options, "hour12");
		const hourCycle = pick(options, "hourCycle", Object.keys(CYCLES));
		this.#resolved = resolve(
			requested,
			{
				ca: type(options, "calendar"),
				hc: hour12 === undefined ? hourCycle : null,
				nu: type(options, "numberingSystem"),
			},
			(key, value) =>
				key === "hc"
					? value in CYCLES
					: key === "nu"
						? numberingSystems().has(value)
						: isCalendar(value),
		);
		this.#zone = zoneOf(options.timeZone);
		const asked: Record<string, string> = {};
		for (const [name, letters] of Object.entries(COMPONENTS)) {
			const value =
				name === "fractionalSecondDigits"
					? whole(options[name], name, 1, 3)?.toString()
					: pick(options, name, Object.keys(letters));
			if (value !== undefined) asked[name] = letters[value] as string;
		}
		pick(options, "formatMatcher", ["basic", "best fit"], "best fit");
		const dateStyle = pick(options, "dateStyle", STYLES);
		const timeStyle = pick(options, "timeStyle", STYLES);
		this.#styles = { dateStyle, timeStyle };
		const styled = dateStyle !== undefined || timeStyle !== undefined;
		const [explicit] = Object.keys(asked);
		if (styled && explicit !== undefined)
			throw new TypeError(
				`Can't set option ${explicit} when ${dateStyle === undefined ? "timeStyle" : "dateStyle"} is used`,
			);
		if (
			(need === "date" && timeStyle !== undefined) ||
			(need === "time" && dateStyle !== undefined)
		)
			throw new TypeError(
				`Invalid option : ${need === "date" ? "timeStyle" : "dateStyle"}`,
			);
		const wanted = [
			...(need === "time" ? [] : DATE),
			...(need === "date" ? [] : TIME),
		];
		if (!styled && !wanted.some((name) => name in asked)) {
			if (fallback !== "time")
				Object.assign(asked, { year: "y", month: "M", day: "d" });
			if (fallback !== "date")
				Object.assign(asked, { hour: "j", minute: "m", second: "s" });
		}

		// `hc` is ours to apply: ICU would take it for the hour's length too.
		const cycle = this.#resolved.keywords.get("hc");
		const { base } = this.#resolved;
		const usual = () => cycleOf(hourOf(native.bestPattern(base, "j"))) ?? "h23";
		const chosen =
			hour12 === undefined
				? cycle
				: hour12
					? usual() === "h11" || /-JP$/.test(base)
						? "h11"
						: "h12"
					: "h23";
		const tag = this.#tag();
		if (styled) {
			this.#pattern = native.stylePattern(
				tag,
				style(dateStyle),
				style(timeStyle),
			);
			const letter = hourOf(this.#pattern);
			if (chosen && letter && CYCLES[chosen] !== letter) {
				const twelve = chosen === "h11" || chosen === "h12";
				if (twelve !== /[hK]/.test(letter)) {
					const skeleton = withHour(
						native.skeleton(tag, this.#pattern),
						twelve ? "h" : "H",
					).replace(/[aB]/g, "");
					this.#pattern = native.bestPattern(tag, skeleton);
				}
				this.#pattern = withHour(this.#pattern, CYCLES[chosen] as string);
			}
		} else {
			const hour = chosen ?? ("hour" in asked ? usual() : "h23");
			const twelve = hour === "h11" || hour === "h12";
			const skeleton = Object.values(asked)
				.join("")
				.replace(/j/g, twelve ? "h" : "H");
			this.#pattern = withHour(
				native.bestPattern(tag, skeleton),
				CYCLES[hour] as string,
			);
		}
		this.#cycle = cycleOf(hourOf(this.#pattern));
		this.#format = native.dateFormat(tag, this.#zone.icu, this.#pattern);
	}

	static supportedLocalesOf(locales?: unknown, options?: unknown): string[] {
		return supported(locales, options);
	}

	#tag(): string {
		const keywords = new Map(this.#resolved.keywords);
		keywords.delete("hc");
		return join(this.#resolved.base, keywords);
	}

	get format(): (date?: unknown) => string {
		this.#bound ??= (date) =>
			plain(native.formatDate(this.#format, timeOf(date), false));
		return this.#bound;
	}

	formatToParts(date?: unknown): Part[] {
		return runs(native.formatDate(this.#format, timeOf(date), true)).map(
			(run) => ({ type: partOf(run), value: plain(run.value) }),
		);
	}

	formatRange(from: unknown, to: unknown): string {
		const [range, x, y] = this.#ends(from, to);
		const text = native.formatDateRange(range, x, y, true);
		// The same to the reader: one date, in this format's own words.
		return this.#spans(text)
			? plain(text[0])
			: plain(native.formatDate(this.#format, x, false));
	}

	formatRangeToParts(from: unknown, to: unknown): Part[] {
		const [range, x, y] = this.#ends(from, to);
		const text = native.formatDateRange(range, x, y, true);
		if (!this.#spans(text))
			return this.formatToParts(x).map((p) => ({ ...p, source: "shared" }));
		return runs(text).map((run) => {
			const side = run.fields.find(({ category }) => category === 0x1005);
			return {
				type: partOf(run),
				value: plain(run.value),
				source: ["startRange", "endRange"][side?.field ?? 2] ?? "shared",
			};
		});
	}

	#spans(text: [string, ...number[]]): boolean {
		return text.some((value, i) => i % 4 === 1 && value === 0x1005);
	}

	#ends(from: unknown, to: unknown): [Handle, number, number] {
		if (from === undefined || to === undefined)
			throw new TypeError("startDate or endDate cannot be undefined");
		const [x, y] = [timeOf(from), timeOf(to)];
		const tag = this.#tag();
		this.#range ??= native.dateRange(
			tag,
			this.#zone.icu,
			native.skeleton(tag, this.#pattern),
		);
		return [this.#range, x, y];
	}

	resolvedOptions(): Options {
		const { dateStyle, timeStyle } = this.#styles;
		const styled = dateStyle !== undefined || timeStyle !== undefined;
		const calendar = native.calendarOf(this.#format);
		const cycle = this.#cycle;
		return present({
			locale: this.#resolved.locale,
			calendar:
				this.#resolved.keywords.get("ca") ??
				LEGACY_CALENDARS[calendar] ??
				calendar,
			numberingSystem: native.numberingSystem(this.#tag()),
			timeZone: this.#zone.shown,
			hourCycle: cycle,
			hour12: cycle && (cycle === "h11" || cycle === "h12"),
			...(styled ? {} : components(this.#pattern)),
			dateStyle,
			timeStyle,
		});
	}
}

const style = (name: string | undefined): number =>
	name === undefined ? -1 : STYLES.indexOf(name as (typeof STYLES)[number]);
