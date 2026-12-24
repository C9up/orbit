/** `Intl.NumberFormat` and `Intl.PluralRules`, through ICU's skeletons. */
import {
	canonicalList,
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
	whole,
} from "./locale.js";
import { type Handle, native, type Run, runs } from "./native.js";

const UNITS = new Set(
	(
		"acre bit byte celsius centimeter day degree fahrenheit fluid-ounce foot gallon gigabit " +
		"gigabyte gram hectare hour inch kilobit kilobyte kilogram kilometer liter megabit megabyte " +
		"meter microsecond mile mile-scandinavian milliliter millimeter millisecond minute month " +
		"nanosecond ounce percent petabyte pound second stone terabit terabyte week yard year"
	).split(" "),
);

export const units = (): string[] => [...UNITS];

function isUnit(name: string): boolean {
	if (UNITS.has(name)) return true;
	const [of, per, ...more] = name.split("-per-");
	return more.length === 0 && UNITS.has(of ?? "") && UNITS.has(per ?? "");
}

/** Digits, exact, as ICU takes them. */
export type Digits = number | string;

export function digitsOf(value: unknown): Digits {
	if (typeof value === "bigint") return value.toString();
	if (typeof value !== "string") return Number(value);
	const text = value.trim();
	// Kept as written: a price in a string may have more digits than a number.
	if (/^[+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?$/i.test(text)) return text;
	return Number(text);
}

type Rounding = "auto" | "morePrecision" | "lessPrecision";

interface DigitOptions {
	minimumIntegerDigits: number;
	fraction?: [number, number] | undefined;
	significant?: [number, number] | undefined;
	/** A compact number's: two digits, or its integer. */
	compact: boolean;
	priority: Rounding;
	increment: number;
	mode: string;
	trailingZero: "auto" | "stripIfInteger";
}

const INCREMENTS = [
	1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500, 5000,
];
const MODES: Record<string, string> = {
	ceil: "ceiling",
	floor: "floor",
	expand: "up",
	trunc: "down",
	halfCeil: "half-ceiling",
	halfFloor: "half-floor",
	halfExpand: "half-up",
	halfTrunc: "half-down",
	halfEven: "half-even",
};

function readDigits(
	options: Options,
	least: number,
	most: number,
	compact: boolean,
): DigitOptions {
	const minimumIntegerDigits =
		whole(options.minimumIntegerDigits, "minimumIntegerDigits", 1, 21) ?? 1;
	let min = options.minimumFractionDigits;
	let max = options.maximumFractionDigits;
	const minSignificant = options.minimumSignificantDigits;
	const maxSignificant = options.maximumSignificantDigits;
	const increment =
		whole(options.roundingIncrement, "roundingIncrement", 1, 5000) ?? 1;
	if (!INCREMENTS.includes(increment))
		throw new RangeError("roundingIncrement value is out of range.");
	const mode = pick(options, "roundingMode", Object.keys(MODES), "halfExpand");
	const priority = pick(
		options,
		"roundingPriority",
		["auto", "morePrecision", "lessPrecision"],
		"auto",
	);
	const trailingZero = pick(
		options,
		"trailingZeroDisplay",
		["auto", "stripIfInteger"],
		"auto",
	);
	if (increment !== 1) most = least;
	const hasSignificant =
		minSignificant !== undefined || maxSignificant !== undefined;
	const hasFraction = min !== undefined || max !== undefined;
	const wantSignificant = priority !== "auto" || hasSignificant;
	const wantFraction =
		priority !== "auto" || !(hasSignificant || (!hasFraction && compact));
	const out: DigitOptions = {
		minimumIntegerDigits,
		compact: false,
		priority,
		increment,
		mode,
		trailingZero,
	};
	if (wantSignificant) {
		const low = whole(minSignificant, "minimumSignificantDigits", 1, 21) ?? 1;
		out.significant = [
			low,
			whole(maxSignificant, "maximumSignificantDigits", low, 21) ?? 21,
		];
	}
	if (wantFraction) {
		if (hasFraction) {
			min = whole(min, "minimumFractionDigits", 0, 100);
			max = whole(max, "maximumFractionDigits", 0, 100);
			if (min === undefined) min = Math.min(least, max as number);
			else if (max === undefined) max = Math.max(most, min as number);
			else if ((min as number) > (max as number))
				throw new RangeError("maximumFractionDigits value is out of range.");
			out.fraction = [min as number, max as number];
		} else out.fraction = compact ? [0, 0] : [least, most];
	}
	if (!wantSignificant && !wantFraction) {
		out.compact = true;
		out.fraction = [0, 0];
		out.significant = [1, 2];
		out.priority = "morePrecision";
	}
	if (increment !== 1) {
		if (out.significant)
			throw new TypeError("roundingIncrement needs fraction digits");
		if (out.fraction?.[0] !== out.fraction?.[1])
			throw new RangeError(
				"roundingIncrement needs as many fraction digits at least and at most",
			);
	}
	return out;
}

function precision(digits: DigitOptions): string[] {
	const out: string[] = [`rounding-mode-${MODES[digits.mode]}`];
	if (digits.minimumIntegerDigits > 1)
		out.push(`integer-width/*${"0".repeat(digits.minimumIntegerDigits)}`);
	const { fraction, significant, increment } = digits;
	const strip = digits.trailingZero === "stripIfInteger" ? "/w" : "";
	const places = fraction
		? `.${"0".repeat(fraction[0])}${"#".repeat(fraction[1] - fraction[0])}`
		: "";
	const figures = significant
		? `${"@".repeat(significant[0])}${"#".repeat(significant[1] - significant[0])}`
		: "";
	if (digits.compact) return out;
	if (increment !== 1 && fraction) {
		const text = String(increment).padStart(fraction[1] + 1, "0");
		const at = text.length - fraction[1];
		const step = fraction[1] ? `${text.slice(0, at)}.${text.slice(at)}` : text;
		out.push(`precision-increment/${step}${strip}`);
	} else if (places && figures)
		out.push(
			`${places === "." ? "precision-integer" : places}/${figures}${digits.priority === "lessPrecision" ? "s" : "r"}${strip}`,
		);
	else if (figures) out.push(`${figures}${strip}`);
	else out.push(`${places === "." ? "precision-integer" : places}${strip}`);
	return out;
}

function resolvedDigits(digits: DigitOptions): Options {
	return {
		minimumIntegerDigits: digits.minimumIntegerDigits,
		minimumFractionDigits: digits.fraction?.[0],
		maximumFractionDigits: digits.fraction?.[1],
		minimumSignificantDigits: digits.significant?.[0],
		maximumSignificantDigits: digits.significant?.[1],
	};
}

const resolvedRounding = (digits: DigitOptions): Options => ({
	roundingIncrement: digits.increment,
	roundingMode: digits.mode,
	roundingPriority: digits.priority,
	trailingZeroDisplay: digits.trailingZero,
});

function numbering(locales: unknown, options: Options): Resolved {
	const requested = canonicalList(locales);
	pick(options, "localeMatcher", ["lookup", "best fit"], "best fit");
	return resolve(requested, { nu: type(options, "numberingSystem") }, (_, v) =>
		numberingSystems().has(v),
	);
}

const icuTag = ({ base, keywords }: Resolved) => join(base, keywords);

type Part = { type: string; value: string; source?: string };

function numberPart(run: Run, digits: Digits, percentUnit: boolean): string {
	const field = run.fields.find(({ category }) => category === 2)?.field;
	const negative =
		typeof digits === "string"
			? digits.startsWith("-")
			: digits < 0 || Object.is(digits, -0);
	switch (field) {
		case 0:
			if (digits === Infinity || digits === -Infinity) return "infinity";
			return Number.isNaN(digits) ? "nan" : "integer";
		case 1:
			return "fraction";
		case 2:
			return "decimal";
		case 3:
			return "exponentSeparator";
		case 4:
			return "exponentMinusSign";
		case 5:
			return "exponentInteger";
		case 6:
			return "group";
		case 7:
			return "currency";
		case 8:
			return percentUnit ? "unit" : "percentSign";
		case 10:
			return negative ? "minusSign" : "plusSign";
		case 11:
			return "unit";
		case 12:
			return "compact";
		case 14:
			return "approximatelySign";
		default:
			return "literal";
	}
}

/** Two runs of a kind that a nested one parted stay two. */
function merged(parts: Part[]): Part[] {
	const out: Part[] = [];
	for (const part of parts) {
		const last = out[out.length - 1];
		if (last && last.type === part.type && last.source === part.source)
			last.value += part.value;
		else out.push({ ...part });
	}
	return out;
}

const SIGNS: Record<string, string> = {
	auto: "auto",
	always: "always",
	never: "never",
	exceptZero: "except-zero",
	negative: "negative",
};

export class NumberFormat {
	#resolved: Resolved;
	#options: Options;
	#digits: DigitOptions;
	#skeleton: string;
	#format: Handle;
	#range: Handle | null | undefined;
	#bound: ((value: unknown) => string) | undefined;

	constructor(locales?: unknown, given?: unknown) {
		const options = optionsObject(given);
		this.#resolved = numbering(locales, options);
		const style = pick(
			options,
			"style",
			["decimal", "percent", "currency", "unit"],
			"decimal",
		);
		let currency: string | undefined;
		if (options.currency !== undefined) {
			currency = String(options.currency).toUpperCase();
			if (!/^[A-Z]{3}$/.test(currency))
				throw new RangeError(`Invalid currency code : ${options.currency}`);
		} else if (style === "currency")
			throw new TypeError("Currency code is required with currency style.");
		const currencyDisplay = pick(
			options,
			"currencyDisplay",
			["code", "symbol", "narrowSymbol", "name"],
			"symbol",
		);
		const currencySign = pick(
			options,
			"currencySign",
			["standard", "accounting"],
			"standard",
		);
		const unit = options.unit === undefined ? undefined : String(options.unit);
		if (unit !== undefined && !isUnit(unit))
			throw new RangeError(
				`Invalid unit argument for Intl.NumberFormat() '${unit}'`,
			);
		if (style === "unit" && unit === undefined)
			throw new TypeError("Unit is required with unit style.");
		const unitDisplay = pick(
			options,
			"unitDisplay",
			["short", "narrow", "long"],
			"short",
		);
		const notation = pick(
			options,
			"notation",
			["standard", "scientific", "engineering", "compact"],
			"standard",
		);
		const places =
			style === "currency" && notation === "standard"
				? native.currencyDigits(currency as string)
				: 0;
		this.#digits = readDigits(
			options,
			places,
			style === "currency" && notation === "standard"
				? places
				: style === "percent"
					? 0
					: 3,
			notation === "compact",
		);
		const compactDisplay = pick(
			options,
			"compactDisplay",
			["short", "long"],
			"short",
		);
		const useGrouping = grouping(options.useGrouping, notation === "compact");
		const signDisplay = pick(
			options,
			"signDisplay",
			["auto", "never", "always", "exceptZero", "negative"],
			"auto",
		);

		const skeleton = precision(this.#digits);
		if (style === "percent") skeleton.push("percent", "scale/100");
		if (style === "currency") {
			skeleton.push(`currency/${currency}`);
			const width = {
				code: "unit-width-iso-code",
				symbol: "",
				narrowSymbol: "unit-width-narrow",
				name: "unit-width-full-name",
			}[currencyDisplay];
			if (width) skeleton.push(width);
		}
		if (style === "unit") {
			// ICU's own percent sign follows a number without a space.
			skeleton.push(unit === "percent" ? "percent" : `unit/${unit}`);
			if (unitDisplay !== "short")
				skeleton.push(
					unitDisplay === "long" ? "unit-width-full-name" : "unit-width-narrow",
				);
		}
		if (notation === "compact") skeleton.push(`compact-${compactDisplay}`);
		else if (notation !== "standard") skeleton.push(notation);
		const accounting = style === "currency" && currencySign === "accounting";
		if (accounting || signDisplay !== "auto")
			skeleton.push(
				`sign-${accounting ? "accounting" : ""}${
					accounting && signDisplay === "auto"
						? ""
						: `${accounting ? "-" : ""}${SIGNS[signDisplay]}`
				}`,
			);
		if (useGrouping === false) skeleton.push("group-off");
		else if (useGrouping === "min2") skeleton.push("group-min2");
		else if (useGrouping === "always") skeleton.push("group-on-aligned");
		this.#skeleton = skeleton.join(" ");
		this.#format = native.numberFormat(icuTag(this.#resolved), this.#skeleton);
		this.#options = {
			style,
			currency: style === "currency" ? currency : undefined,
			currencyDisplay: style === "currency" ? currencyDisplay : undefined,
			currencySign: style === "currency" ? currencySign : undefined,
			unit: style === "unit" ? unit : undefined,
			unitDisplay: style === "unit" ? unitDisplay : undefined,
			...resolvedDigits(this.#digits),
			useGrouping,
			notation,
			compactDisplay: notation === "compact" ? compactDisplay : undefined,
			signDisplay,
			...resolvedRounding(this.#digits),
		};
	}

	static supportedLocalesOf(locales?: unknown, options?: unknown): string[] {
		return supported(locales, options);
	}

	get format(): (value: unknown) => string {
		this.#bound ??= (value) =>
			native.formatNumber(this.#format, digitsOf(value), false);
		return this.#bound;
	}

	formatToParts(value?: unknown): Part[] {
		const digits = digitsOf(value);
		const percentUnit = this.#options.unit === "percent";
		return merged(
			runs(native.formatNumber(this.#format, digits, true)).map((run) => ({
				type: numberPart(run, digits, percentUnit),
				value: run.value,
			})),
		);
	}

	formatRange(from: unknown, to: unknown): string {
		const [range, x, y] = this.#ends(from, to);
		return range === null
			? `${this.format(from)}–${this.format(to)}`
			: native.formatNumberRange(range, x, y, false);
	}

	formatRangeToParts(from: unknown, to: unknown): Part[] {
		const [range, x, y] = this.#ends(from, to);
		if (range === null) {
			const side = (value: unknown, source: string) =>
				this.formatToParts(value).map((part) => ({ ...part, source }));
			return [
				...side(from, "startRange"),
				{ type: "literal", value: "–", source: "shared" },
				...side(to, "endRange"),
			];
		}
		const percentUnit = this.#options.unit === "percent";
		return merged(
			runs(native.formatNumberRange(range, x, y, true)).map((run) => {
				const side = run.fields.find(({ category }) => category === 0x1002);
				return {
					type: numberPart(run, side?.field === 1 ? y : x, percentUnit),
					value: run.value,
					source: ["startRange", "endRange"][side?.field ?? 2] ?? "shared",
				};
			}),
		);
	}

	#ends(from: unknown, to: unknown): [Handle | null, string, string] {
		if (from === undefined || to === undefined)
			throw new TypeError("start or end is undefined");
		const [x, y] = [digitsOf(from), digitsOf(to)];
		if (Number.isNaN(x) || Number.isNaN(y))
			throw new RangeError("start or end is not a number");
		if (this.#range === undefined)
			this.#range = native.numberRange(icuTag(this.#resolved), this.#skeleton);
		return [this.#range, String(x), String(y)];
	}

	resolvedOptions(): Options {
		return present({
			locale: this.#resolved.locale,
			numberingSystem: native.numberingSystem(icuTag(this.#resolved)),
			...this.#options,
		});
	}
}

function grouping(value: unknown, compact: boolean): string | false {
	if (value === undefined) return compact ? "min2" : "auto";
	if (value === true) return "always";
	if (value === false || value === null || value === 0 || value === "")
		return false;
	const text = String(value);
	if (text === "true" || text === "false") return compact ? "min2" : "auto";
	if (!["min2", "auto", "always"].includes(text))
		throw new RangeError(
			`Value ${text} out of range for Intl.NumberFormat options property useGrouping`,
		);
	return text;
}

const CATEGORIES = ["zero", "one", "two", "few", "many", "other"];

export class PluralRules {
	#resolved: Resolved;
	#type: string;
	#digits: DigitOptions;
	#rules: Handle;
	#format: Handle;

	constructor(locales?: unknown, given?: unknown) {
		const options = optionsObject(given);
		this.#resolved = resolve(canonicalList(locales), {}, () => false);
		pick(options, "localeMatcher", ["lookup", "best fit"], "best fit");
		this.#type = pick(options, "type", ["cardinal", "ordinal"], "cardinal");
		this.#digits = readDigits(options, 0, 3, false);
		const { base } = this.#resolved;
		this.#rules = native.plurals(base, this.#type === "ordinal" ? 1 : 0);
		this.#format = native.numberFormat(base, precision(this.#digits).join(" "));
	}

	static supportedLocalesOf(locales?: unknown, options?: unknown): string[] {
		return supported(locales, options);
	}

	select(value?: unknown): string {
		const number = Number(value);
		if (!Number.isFinite(number)) return "other";
		return native.plural(this.#rules, this.#format, number);
	}

	/** Most languages count a range by its end. */
	selectRange(from: unknown, to: unknown): string {
		if (from === undefined || to === undefined)
			throw new TypeError("start or end is undefined");
		if (Number.isNaN(Number(from)) || Number.isNaN(Number(to)))
			throw new RangeError("start or end is not a number");
		return this.select(to);
	}

	resolvedOptions(): Options {
		const has = new Set(native.pluralKeywords(this.#rules));
		return present({
			locale: this.#resolved.locale,
			type: this.#type,
			...resolvedDigits(this.#digits),
			pluralCategories: CATEGORIES.filter((name) => has.has(name)),
			...resolvedRounding(this.#digits),
		});
	}
}
