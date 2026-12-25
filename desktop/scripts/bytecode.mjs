/** Bundle an app and compile it to Hermes bytecode, as `ream android:*` does. */
import { execFileSync } from "node:child_process";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { build } from "esbuild";

/**
 * `options`: esbuild's, and `onBundled`, told what it made before it is
 * compiled. Returns the bytecode's path, beside `outfile`.
 */
export async function bytecode({ onBundled, ...options }) {
	const bundled = await build({
		bundle: true,
		platform: "browser",
		format: "iife",
		target: "es2020",
		// As ream's bundler: Hermes gets some async functions wrong.
		supported: {
			"async-await": false,
			"async-generator": false,
			"for-await": false,
		},
		// A package's side for an app, as in ream's bundler.
		conditions: ["react-native"],
		// atlas's decorators, and the class names it infers foreign keys from.
		tsconfigRaw: {
			compilerOptions: {
				target: "es2022",
				experimentalDecorators: true,
				useDefineForClassFields: false,
			},
		},
		keepNames: true,
		define: { "process.env.NODE_ENV": '"production"' },
		...options,
		alias: {
			"@c9up/orbit/modules": join(
				import.meta.dirname,
				...["..", "..", "src", "modules.ts"],
			),
			...options.alias,
		},
	});
	onBundled?.(bundled);
	const compiler = dirname(
		createRequire(import.meta.url).resolve("hermes-compiler/package.json"),
	);
	const hermesc =
		{ darwin: "osx-bin/hermesc", win32: "win64-bin/hermesc.exe" }[
			process.platform
		] ?? "linux64-bin/hermesc";
	const out = options.outfile.replace(/\.js$/, ".hbc");
	execFileSync(
		join(compiler, "hermesc", hermesc),
		[
			...["-O", "-Xes6-block-scoping", "-Wno-undefined-variable"],
			...["-emit-binary", "-out", out, options.outfile],
		],
		{ stdio: "inherit" },
	);
	return out;
}
