/** `__orbitIntl` (src/intl.cpp): ICU, a thin function each. */

export type Handle = { readonly __handle: unique symbol };
/** The text, then `category, field, begin, end` for each of its fields. */
export type RawParts = [string, ...number[]];

export interface NativeIntl {
	defaultLocale(): string;
	/** Empty when ICU refuses it. */
	canonical(tag: string): string;
	has(tag: string): boolean;
	maximize(tag: string): string;
	minimize(tag: string): string;
	isRtl(tag: string): boolean;
	week(tag: string): number[];
	calendars(tag: string, common: boolean): string[];
	collations(tag: string, common: boolean): string[];
	numberingSystem(tag: string): string;
	numberingSystems(): string[];
	timeZones(): string[];
	defaultTimeZone(): string;
	zonesOf(region: string): string[];
	currencies(): string[];
	currencyDigits(code: string): number;
	lower(tag: string, text: string): string;
	upper(tag: string, text: string): string;
	collator(tag: string, attributes: number[]): Handle;
	collatorAttribute(collator: Handle, attribute: number): number;
	compare(collator: Handle, x: string, y: string): number;
	bestPattern(tag: string, skeleton: string): string;
	skeleton(tag: string, pattern: string): string;
	stylePattern(tag: string, date: number, time: number): string;
	dateFormat(tag: string, zone: string, pattern: string): Handle;
	calendarOf(format: Handle): string;
	formatDate(format: Handle, at: number, parts: false): string;
	formatDate(format: Handle, at: number, parts: true): RawParts;
	dateRange(tag: string, zone: string, skeleton: string): Handle;
	formatDateRange(
		range: Handle,
		from: number,
		to: number,
		parts: false,
	): string;
	formatDateRange(
		range: Handle,
		from: number,
		to: number,
		parts: true,
	): RawParts;
	numberFormat(tag: string, skeleton: string): Handle;
	formatNumber(format: Handle, value: number | string, parts: false): string;
	formatNumber(format: Handle, value: number | string, parts: true): RawParts;
	numberRange(tag: string, skeleton: string): Handle | null;
	formatNumberRange(
		range: Handle,
		from: string,
		to: string,
		parts: false,
	): string;
	formatNumberRange(
		range: Handle,
		from: string,
		to: string,
		parts: true,
	): RawParts;
	plurals(tag: string, type: number): Handle;
	plural(plurals: Handle, format: Handle, value: number | string): string;
	pluralKeywords(plurals: Handle): string[];
	list(tag: string, type: number, width: number): Handle | null;
	formatList(list: Handle, items: string[], parts: false): string;
	formatList(list: Handle, items: string[], parts: true): RawParts;
	relative(tag: string, style: number): Handle;
	formatRelative(
		format: Handle,
		value: number,
		unit: number,
		always: boolean,
		parts: false,
	): string;
	formatRelative(
		format: Handle,
		value: number,
		unit: number,
		always: boolean,
		parts: true,
	): RawParts;
	names(tag: string, short: boolean, dialect: boolean): Handle;
	nameOf(names: Handle, type: string, code: string): string;
	fieldName(tag: string, field: number, width: number): string;
	currencyName(tag: string, code: string, style: number): string;
	segments(tag: string, granularity: number, text: string): number[];
}

export const native = Reflect.get(globalThis, "__orbitIntl") as NativeIntl;

/** A run of a text, and the fields it lies in, the innermost first. */
export interface Run {
	value: string;
	fields: Array<{ category: number; field: number }>;
}

/** Cut a text where any of its fields begins or ends. */
export function runs([text, ...numbers]: RawParts): Run[] {
	const spans: Array<{
		category: number;
		field: number;
		begin: number;
		end: number;
	}> = [];
	const cuts = new Set([0, text.length]);
	for (let i = 0; i + 3 < numbers.length; i += 4) {
		const [category, field, begin, end] = numbers.slice(i, i + 4) as [
			number,
			number,
			number,
			number,
		];
		spans.push({ category, field, begin, end });
		cuts.add(begin);
		cuts.add(end);
	}
	spans.sort((a, b) => a.end - a.begin - (b.end - b.begin));
	const at = [...cuts].sort((a, b) => a - b);
	const out: Run[] = [];
	for (let i = 0; i + 1 < at.length; i += 1) {
		const [begin, end] = [at[i] as number, at[i + 1] as number];
		const fields = spans.filter((s) => s.begin <= begin && s.end >= end);
		out.push({ value: text.slice(begin, end), fields });
	}
	return out;
}
