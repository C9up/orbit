/**
 * `DOMException`, which Hermes does not have: the error the web APIs throw
 * with a standard `name` (`AbortError`, `TimeoutError`, `InvalidStateError`…).
 */

const LEGACY_CODES: { [name: string]: number } = {
	IndexSizeError: 1,
	HierarchyRequestError: 3,
	WrongDocumentError: 4,
	InvalidCharacterError: 5,
	NoModificationAllowedError: 7,
	NotFoundError: 8,
	NotSupportedError: 9,
	InvalidStateError: 11,
	SyntaxError: 12,
	InvalidModificationError: 13,
	NamespaceError: 14,
	InvalidAccessError: 15,
	TypeMismatchError: 17,
	SecurityError: 18,
	NetworkError: 19,
	AbortError: 20,
	URLMismatchError: 21,
	QuotaExceededError: 22,
	TimeoutError: 23,
	InvalidNodeTypeError: 24,
	DataCloneError: 25,
};

export class StandardDOMException extends Error {
	readonly code: number;

	constructor(message = "", name = "Error") {
		super(message);
		Object.defineProperty(this, "name", {
			value: name,
			configurable: true,
			writable: true,
		});
		this.code = LEGACY_CODES[name] ?? 0;
	}
}

/** The platform's `DOMException` when it has one, ours otherwise. */
export const DOMExceptionClass: typeof StandardDOMException =
	typeof Reflect.get(globalThis, "DOMException") === "function"
		? (Reflect.get(
				globalThis,
				"DOMException",
			) as unknown as typeof StandardDOMException)
		: StandardDOMException;

export function domException(message: string, name: string): Error {
	return new DOMExceptionClass(message, name);
}
