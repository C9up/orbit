/**
 * Fetch and build the Hermes the app's JS runs on, into `target/hermes`: the
 * release of `hermes-compiler`, which writes the bytecode, and without its
 * own compiler, as the app only runs bytecode. A few minutes, once.
 */
import { execFileSync } from "node:child_process";
import { existsSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";

const root = join(import.meta.dirname, "..");
const { version } = createRequire(import.meta.url)(
	"hermes-compiler/package.json",
);
const source = join(root, "target", "hermes", "source");
const build = join(root, "target", "hermes", "build");
const run = (command, args) =>
	execFileSync(command, args, { stdio: "inherit" });

function fetched() {
	if (!existsSync(join(source, ".git"))) return false;
	const tags = ["-C", source, "tag", "--points-at", "HEAD"];
	return execFileSync("git", tags, { encoding: "utf8" })
		.split("\n")
		.includes(`hermes-v${version}`);
}

if (!fetched()) {
	rmSync(join(root, "target", "hermes"), { recursive: true, force: true });
	run("git", [
		...["-c", "advice.detachedHead=false", "clone", "--depth=1"],
		...["--branch", `hermes-v${version}`],
		"https://github.com/facebook/hermes.git",
		source,
	]);
}
run("cmake", [
	...["-S", source, "-B", build, "-G", "Ninja"],
	"-DCMAKE_BUILD_TYPE=MinSizeRel",
	"-DHERMES_ENABLE_TEST_SUITE=OFF",
	"-DHERMES_ENABLE_DEBUGGER=OFF",
]);
run("cmake", ["--build", build, "--target", "hermesvmlean_a", "jsi"]);
