/**
 * `Intl`, from the app's side. The texts are ones no recent ICU disagrees
 * on: each system brings its own, and with it its own wording.
 */
import "../js/intl.js";
import "../../src/hermes.js";

type Test = [name: string, run: () => unknown, expected: unknown];

const at = new Date(Date.UTC(2026, 2, 5, 14, 7, 9, 87));
const zone = { timeZone: "Europe/Zurich" } as const;
const date = (tag: string, options: Intl.DateTimeFormatOptions) =>
	new Intl.DateTimeFormat(tag, { ...zone, ...options });
const number = (tag: string, options?: Intl.NumberFormatOptions) =>
	new Intl.NumberFormat(tag, options);
/** ICU's spaces changed kind over the years. */
const spaced = (text: string) => text.replace(/[\u00a0\u202f\u2009]/g, " ");
const thrown = (run: () => unknown): string => {
	try {
		run();
		return "nothing";
	} catch (error) {
		return error instanceof Error ? error.name : String(error);
	}
};

const tests: Test[] = [
	[
		"dates: styles, in the zone asked for",
		() => [
			date("fr-CH", { dateStyle: "full" }).format(at),
			date("de-DE", { dateStyle: "medium", timeStyle: "short" }).format(at),
			date("en-US", { timeStyle: "medium" }).format(at),
		],
		["jeudi, 5 mars 2026", "05.03.2026, 15:07", "3:07:09 PM"],
	],
	[
		"dates: components",
		() => [
			date("en-GB", { weekday: "short", day: "numeric", month: "long" }).format(
				at,
			),
			date("ja-JP", { year: "numeric", month: "long" }).format(at),
			new Intl.DateTimeFormat("fr", { timeZone: "UTC" }).format(at),
		],
		["Thu 5 March", "2026年3月", "05/03/2026"],
	],
	[
		"dates: 12 and 24 hours",
		() => {
			const midnight = new Date(Date.UTC(2026, 0, 1));
			const hours = (options: Intl.DateTimeFormatOptions) =>
				new Intl.DateTimeFormat("en-US", {
					timeZone: "UTC",
					hour: "2-digit",
					minute: "2-digit",
					...options,
				}).format(midnight);
			return [
				hours({ hour12: true }),
				hours({ hourCycle: "h23" }),
				hours({ hourCycle: "h24" }),
			];
		},
		["12:00 AM", "00:00", "24:00"],
	],
	[
		"dates: parts and ranges",
		() => {
			const format = date("en-US", {
				month: "short",
				day: "numeric",
				year: "numeric",
			});
			const later = new Date(at.getTime() + 4 * 86_400_000);
			return [
				format.formatToParts(at).map((part) => part.type),
				spaced(format.formatRange(at, later)),
				format.formatRange(at, at),
			];
		},
		[
			["month", "literal", "day", "literal", "year"],
			"Mar 5 – 9, 2026",
			"Mar 5, 2026",
		],
	],
	[
		"dates: what was resolved",
		() => {
			const o = new Intl.DateTimeFormat("de-CH-u-nu-latn", {
				...zone,
				hour: "numeric",
			}).resolvedOptions();
			return [
				o.locale,
				o.calendar,
				o.numberingSystem,
				o.timeZone,
				o.hourCycle,
				o.hour,
			];
		},
		["de-CH-u-nu-latn", "gregory", "latn", "Europe/Zurich", "h23", "2-digit"],
	],
	[
		"numbers: decimals, currencies, percents, units",
		() =>
			[
				number("de-DE").format(-1234567.891),
				number("fr-FR", { style: "currency", currency: "EUR" }).format(1234.5),
				number("en-US", { style: "currency", currency: "JPY" }).format(1234.5),
				number("en-US", { style: "percent" }).format(0.256),
				number("en-US", {
					style: "unit",
					unit: "kilometer-per-hour",
				}).format(50),
				number("en-US").format(12345678901234567890n),
			].map(spaced),
		[
			"-1.234.567,891",
			"1 234,50 €",
			"¥1,235",
			"26%",
			"50 km/h",
			"12,345,678,901,234,567,890",
		],
	],
	[
		"numbers: compact, signs, rounding, not a number",
		() => [
			number("en-US", { notation: "compact" }).format(1234567),
			number("en-US", { signDisplay: "exceptZero" }).format(3),
			number("en-US", { maximumSignificantDigits: 3 }).format(123456),
			number("en-US", { minimumFractionDigits: 2 }).format(1.005),
			number("en-US").format(Number.NaN),
			number("en-US").format(-0),
		],
		["1.2M", "+3", "123,000", "1.005", "NaN", "-0"],
	],
	[
		"numbers: parts",
		() =>
			number("en-US", { style: "currency", currency: "USD" })
				.formatToParts(-1234.5)
				.map((part) => part.type),
		[
			"minusSign",
			"currency",
			"integer",
			"group",
			"integer",
			"decimal",
			"fraction",
		],
	],
	[
		"plurals",
		() => {
			const ordinal = new Intl.PluralRules("en", { type: "ordinal" });
			const polish = new Intl.PluralRules("pl");
			return [
				[1, 2, 3, 4, 11, 21].map((n) => ordinal.select(n)),
				[1, 2, 5, 22].map((n) => polish.select(n)),
			];
		},
		[
			["one", "two", "few", "other", "other", "one"],
			["one", "few", "many", "few"],
		],
	],
	[
		"order: accents, digits, languages",
		() => {
			const words = ["zèbre", "Été", "eau", "étage", "a10", "a9"];
			const numeric = new Intl.Collator("fr", { numeric: true });
			const base = new Intl.Collator("fr", { sensitivity: "base" });
			return [
				words.sort(numeric.compare),
				["z", "ä", "a"].sort((a, b) => a.localeCompare(b, "sv")),
				["z", "ä", "a"].sort((a, b) => a.localeCompare(b, "de")),
				base.compare("Café", "cafe"),
			];
		},
		[
			["a9", "a10", "eau", "étage", "Été", "zèbre"],
			["a", "z", "ä"],
			["a", "ä", "z"],
			0,
		],
	],
	[
		"lists",
		() => [
			new Intl.ListFormat("fr").format(["a", "b", "c"]),
			new Intl.ListFormat("en", { type: "disjunction" }).format(["a", "b"]),
			new Intl.ListFormat("en")
				.formatToParts(["a", "b"])
				.map((part) => part.type),
		],
		["a, b et c", "a or b", ["element", "literal", "element"]],
	],
	[
		"relative times",
		() => {
			const french = new Intl.RelativeTimeFormat("fr", { numeric: "auto" });
			const english = new Intl.RelativeTimeFormat("en");
			return [
				french.format(-1, "day"),
				spaced(french.format(3, "weeks")),
				english.format(-1, "day"),
				english.formatToParts(12, "hour"),
			];
		},
		[
			"hier",
			"dans 3 semaines",
			"1 day ago",
			[
				{ type: "literal", value: "in " },
				{ type: "integer", value: "12", unit: "hour" },
				{ type: "literal", value: " hours" },
			],
		],
	],
	[
		"names",
		() => {
			const name = (type: Intl.DisplayNamesType, code: string) =>
				new Intl.DisplayNames("fr", { type }).of(code);
			return [
				name("region", "CH"),
				name("language", "de"),
				name("currency", "chf"),
				name("dateTimeField", "month"),
				name("region", "QX"),
			];
		},
		["Suisse", "allemand", "franc suisse", "mois", "QX"],
	],
	[
		"segments",
		() => {
			const cut = (text: string, granularity: "grapheme" | "word") =>
				Array.from(
					new Intl.Segmenter("fr", { granularity }).segment(text),
					({ segment, isWordLike }) => (isWordLike === false ? "" : segment),
				);
			return [cut("👨‍👩‍👧é!", "grapheme"), cut("Ça va ?", "word")];
		},
		[
			["👨‍👩‍👧", "é", "!"],
			["Ça", "", "va", "", ""],
		],
	],
	[
		"locales",
		() => {
			const locale = new Intl.Locale("en-latn-us", { hourCycle: "h23" });
			const week = Reflect.get(Intl.Locale.prototype, "getWeekInfo");
			return [
				Intl.getCanonicalLocales(["EN-us", "zh-hant-tw", "iw"]),
				[locale.toString(), locale.baseName, locale.minimize().baseName],
				week.call(new Intl.Locale("fr-CH")).firstDay,
				week.call(new Intl.Locale("en-US")).firstDay,
			];
		},
		[
			["en-US", "zh-Hant-TW", "he"],
			["en-Latn-US-u-hc-h23", "en-Latn-US", "en"],
			1,
			7,
		],
	],
	[
		"the methods that go through it",
		() => [
			spaced((1234.5).toLocaleString("fr-FR")),
			at.toLocaleDateString("de-DE", zone),
			at.toLocaleTimeString("fr-FR", zone),
			new Date(Number.NaN).toLocaleString(),
			"I".toLocaleLowerCase("tr"),
			[1.5, null, 2].toLocaleString("de"),
			new Intl.NumberFormat() instanceof Intl.NumberFormat,
			Intl.DateTimeFormat() instanceof Intl.DateTimeFormat,
		],
		["1 234,5", "5.3.2026", "15:07:09", "Invalid Date", "ı", "1,5,,2"].concat(
			// Called as a function, as the oldest ones may be.
			[true, true] as never[],
		),
	],
	[
		"what is refused",
		() =>
			[
				() => number("en", { style: "currency" }),
				() => number("en", { maximumFractionDigits: 101 }),
				() => number("not a tag"),
				() => date("en", { timeZone: "Mars/Phobos" }),
				() => date("en", { dateStyle: "short", month: "long" }),
				() => date("en", {}).format(Number.NaN),
			].map(thrown),
		[
			"TypeError",
			"RangeError",
			"RangeError",
			"RangeError",
			"TypeError",
			"RangeError",
		],
	],
];

const results = tests.map(([name, run, expected]) => {
	try {
		const [got, wanted] = [JSON.stringify(run()), JSON.stringify(expected)];
		return got === wanted
			? { name, ok: true }
			: { name, ok: false, error: `${got} is not ${wanted}` };
	} catch (error) {
		return { name, ok: false, error: String(error) };
	}
});
console.log(`RESULTS ${JSON.stringify(results)}`);
