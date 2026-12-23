/** Run a suite's app in the built executable and print what it reports. */
import { spawn } from "node:child_process";
import { join } from "node:path";
import { createInterface } from "node:readline";

const root = join(import.meta.dirname, "..");

/** `args`: the app's bytecode, then options. Returns whether all passed. */
export async function suite(args, env = {}) {
	const child = spawn(join(root, "target", "release", "orbit-desktop"), args, {
		stdio: ["ignore", "pipe", "inherit"],
		timeout: 60_000,
		env: { ...process.env, ...env },
	});
	let failed = -1;
	for await (const line of createInterface({ input: child.stdout })) {
		if (!line.startsWith("RESULTS ")) {
			console.log(line);
			continue;
		}
		const results = JSON.parse(line.slice("RESULTS ".length));
		for (const { name, ok, skipped, error } of results) {
			const mark = ok ? (skipped ? "skip" : "ok  ") : "FAIL";
			console.log(`${mark} ${name}${error ? `\n     ${error}` : ""}`);
		}
		failed = results.filter((result) => !result.ok).length;
		child.kill();
	}
	if (failed < 0) console.error("the suite did not finish");
	return failed === 0;
}
