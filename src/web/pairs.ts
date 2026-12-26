/**
 * The name and value pairs `Headers` and `URLSearchParams` are built from,
 * read from an object: an iterable of pairs, or a record.
 */

function isIterable(value: unknown): value is Iterable<unknown> {
	return (
		typeof value === "object" && value !== null && Symbol.iterator in value
	);
}

/** The pairs of `init`; `invalid` is the error's text for an item that is not a pair. */
export function pairsOf(
	init: object,
	invalid: string,
): Array<[string, string]> {
	if (!isIterable(init)) {
		return Object.keys(init).map((key) => [
			key,
			String(Reflect.get(init, key)),
		]);
	}
	const pairs: Array<[string, string]> = [];
	for (const pair of init) {
		const entry = isIterable(pair) ? [...pair] : [];
		if (entry.length !== 2) throw new TypeError(invalid);
		pairs.push([String(entry[0]), String(entry[1])]);
	}
	return pairs;
}
