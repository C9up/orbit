/**
 * `@c9up/orbit/hermes`: the globals an app finds in a browser, on orbit's
 * own Hermes host (no React Native). Import it first in the app's entry:
 *
 *     import "@c9up/orbit/hermes";
 *
 * The host gives the primitives (`__jshostLog`, `__jshostNow`,
 * `__jshostRequestFrame`, timers, `queueMicrotask`); this module builds
 * `console`, `performance`, `window` and `self` on them, then installs the
 * web APIs the engine lacks (see `web/install.ts`). Elsewhere it changes
 * nothing that already exists.
 */

import { installWebApis } from "./web/install.js";

/** `Date` is there so that the compiler accepts `globalThis` as one. */
interface HostPrimitives {
	Date: DateConstructor;
	/** Level 0 debug to 3 error, the formatted text, then the values logged. */
	__jshostLog?: (level: number, text: string, ...values: unknown[]) => void;
	__jshostNow?: () => number;
	HermesInternal?: RejectionTracker;
}

const host: HostPrimitives = globalThis;

function describe(value: unknown, depth: number, seen: Set<unknown>): string {
	if (typeof value === "string")
		return depth === 0 ? value : JSON.stringify(value);
	if (typeof value === "function")
		return `[Function ${value.name || "(anonymous)"}]`;
	if (typeof value === "symbol" || typeof value === "bigint")
		return value.toString() + (typeof value === "bigint" ? "n" : "");
	if (typeof value !== "object" || value === null) return String(value);
	if (value instanceof Error) {
		return value.stack?.includes(value.message)
			? value.stack
			: `${value.name}: ${value.message}${value.stack ? `\n${value.stack}` : ""}`;
	}
	if (seen.has(value)) return "[Circular]";
	if (depth > 3) return Array.isArray(value) ? "[Array]" : "[Object]";
	seen.add(value);
	try {
		if (Array.isArray(value)) {
			return `[${value.map((v) => describe(v, depth + 1, seen)).join(", ")}]`;
		}
		if (value instanceof Map) {
			return `Map(${value.size}) {${[...value].map(([k, v]) => `${describe(k, depth + 1, seen)} => ${describe(v, depth + 1, seen)}`).join(", ")}}`;
		}
		if (value instanceof Set) {
			return `Set(${value.size}) {${[...value].map((v) => describe(v, depth + 1, seen)).join(", ")}}`;
		}
		const name = Object.getPrototypeOf(value)?.constructor?.name;
		const body = Object.keys(value)
			.map((k) => `${k}: ${describe(Reflect.get(value, k), depth + 1, seen)}`)
			.join(", ");
		return `${name && name !== "Object" ? `${name} ` : ""}{${body}}`;
	} finally {
		seen.delete(value);
	}
}

/** `console.log`'s `%s %d %i %f %o %O %j %c` substitutions, then the rest joined by spaces. */
export function format(args: unknown[]): string {
	if (args.length === 0) return "";
	const rest = [...args];
	let out = "";
	const first = rest[0];
	if (typeof first === "string" && first.includes("%")) {
		rest.shift();
		out = first.replace(/%([sdifoOjc%])/g, (match, kind: string) => {
			if (kind === "%") return "%";
			if (rest.length === 0) return match;
			const arg = rest.shift();
			switch (kind) {
				case "s":
					return typeof arg === "string" ? arg : describe(arg, 1, new Set());
				case "d":
				case "i":
					return String(
						kind === "i" ? Number.parseInt(String(arg), 10) : Number(arg),
					);
				case "f":
					return String(Number.parseFloat(String(arg)));
				case "c":
					return "";
				default:
					return describe(arg, 1, new Set());
			}
		});
		if (rest.length === 0) return out;
		out += " ";
	}
	return out + rest.map((a) => describe(a, 0, new Set())).join(" ");
}

/** Android's log priorities, as the host takes them: 0 debug, 1 info, 2 warn, 3 error. */
function makeConsole(
	log: (level: number, text: string, ...values: unknown[]) => void,
) {
	const counts = new Map<string, number>();
	const timers = new Map<string, number>();
	let indent = "";
	const now = () => (host.__jshostNow ? host.__jshostNow() : Date.now());
	const at =
		(level: number) =>
		(...args: unknown[]) =>
			log(level, indent + format(args), ...args);
	const out = {
		debug: at(0),
		log: at(1),
		info: at(1),
		warn: at(2),
		error: at(3),
		trace: (...args: unknown[]) =>
			log(
				0,
				`${indent}Trace${args.length ? `: ${format(args)}` : ""}\n${new Error().stack ?? ""}`,
			),
		assert: (condition: unknown, ...args: unknown[]) => {
			if (!condition)
				log(
					3,
					`${indent}Assertion failed${args.length ? `: ${format(args)}` : ""}`,
				);
		},
		dir: (value: unknown) =>
			log(1, indent + describe(value, 1, new Set()), value),
		table: (value: unknown) =>
			log(1, indent + describe(value, 1, new Set()), value),
		count: (label = "default") => {
			const n = (counts.get(label) ?? 0) + 1;
			counts.set(label, n);
			log(1, `${indent}${label}: ${n}`);
		},
		countReset: (label = "default") => {
			counts.delete(label);
		},
		time: (label = "default") => {
			timers.set(label, now());
		},
		timeLog: (label = "default", ...args: unknown[]) => {
			const start = timers.get(label);
			if (start === undefined) return log(2, `Timer '${label}' does not exist`);
			log(
				1,
				`${indent}${label}: ${(now() - start).toFixed(3)} ms${args.length ? ` ${format(args)}` : ""}`,
			);
		},
		timeEnd: (label = "default") => {
			out.timeLog(label);
			timers.delete(label);
		},
		group: (...args: unknown[]) => {
			if (args.length) log(1, indent + format(args));
			indent += "  ";
		},
		groupCollapsed: (...args: unknown[]) => out.group(...args),
		groupEnd: () => {
			indent = indent.slice(2);
		},
	};
	return out;
}

if (typeof host.__jshostLog === "function") {
	const log = host.__jshostLog;
	Reflect.set(globalThis, "console", makeConsole(log));
}

if (
	typeof host.__jshostNow === "function" &&
	Reflect.get(globalThis, "performance") === undefined
) {
	const now = host.__jshostNow;
	const origin = Date.now() - now();
	Reflect.set(globalThis, "performance", {
		now,
		timeOrigin: origin,
		mark() {},
		measure() {},
		getEntriesByName: () => [],
		getEntriesByType: () => [],
	});
}

// The device's language, which Hermes' Intl takes from Android.
if (Reflect.get(globalThis, "navigator") === undefined) {
	let language = "en-US";
	try {
		language = new Intl.DateTimeFormat().resolvedOptions().locale;
	} catch {}
	Reflect.set(globalThis, "navigator", {
		language,
		languages: [language],
		userAgent: "orbit",
		onLine: true,
	});
}

for (const name of ["window", "self", "global"]) {
	if (Reflect.get(globalThis, name) === undefined)
		Reflect.set(globalThis, name, globalThis);
}

interface RejectionTracker {
	enablePromiseRejectionTracker?(options: {
		allRejections: boolean;
		onUnhandled(id: number, error: unknown): void;
		onHandled(id: number): void;
	}): void;
}

// A promise rejected with no handler is reported, as a browser's console
// does, instead of passing in silence.
host.HermesInternal?.enablePromiseRejectionTracker?.({
	allRejections: true,
	onUnhandled: (_id, error) => console.error("Uncaught (in promise)", error),
	onHandled: () => {},
});

installWebApis();
