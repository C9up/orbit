/** A .deb, and an AppImage: one file that runs on any recent Linux. */
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
	chmodSync,
	copyFileSync,
	createReadStream,
	createWriteStream,
	existsSync,
	mkdirSync,
	readFileSync,
	symlinkSync,
	writeFileSync,
} from "node:fs";
import { dirname, join } from "node:path";
import { pipeline } from "node:stream/promises";
import { sizes } from "./icons.mjs";

const ICONS = [16, 24, 32, 48, 64, 128, 256, 512];

/** What starts an AppImage: https://github.com/AppImage/type2-runtime */
const RUNTIME = "20251108";
const RUNTIMES = {
	x86_64: "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d",
	aarch64: "00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444",
};

/**
 * The libraries the executable is linked with, and those it opens by itself:
 * X11 or Wayland, the keyboard, the GPU.
 */
const DEPENDS = [
	"libstdc++6",
	"libfontconfig1",
	"libx11-6",
	"libx11-xcb1",
	"libxcursor1",
	"libxi6",
	"libxkbcommon0",
	"libxkbcommon-x11-0",
	"libwayland-client0",
	"libvulkan1",
];
/** A GPU's driver, or its replacement; the Open and Save As dialogs. */
const RECOMMENDS = [
	"mesa-vulkan-drivers | vulkan-driver",
	"xdg-desktop-portal-gtk | xdg-desktop-portal-backend",
];

function put(path, content, mode = 0o644) {
	mkdirSync(dirname(path), { recursive: true });
	writeFileSync(path, content);
	chmodSync(path, mode);
}

/** The oldest glibc an executable runs with. */
export function glibc(executable) {
	const found = executable.toString("latin1").matchAll(/GLIBC_2\.(\d+)/g);
	return `2.${Math.max(17, ...[...found].map(([, minor]) => Number(minor)))}`;
}

export function entry(app) {
	const text = (value) => value.replaceAll("\\", "\\\\");
	return [
		"[Desktop Entry]",
		"Type=Application",
		`Name=${text(app.name)}`,
		`Comment=${text(app.description)}`,
		`Exec=${app.slug}${app.files.length ? " %F" : ""}`,
		`Icon=${app.id}`,
		"Terminal=false",
		`Categories=${app.category}${/^(Audio|Video)$/.test(app.category) ? ";AudioVideo" : ""};`,
		...(app.files.length
			? [`MimeType=${[...new Set(app.files.map(({ type }) => type))].join(";")};`]
			: []),
		// How a window finds the entry it is of, and so its icon.
		`StartupWMClass=${app.id}`,
		"",
	].join("\n");
}

/** The kinds of files that are not a standard's: the system learns them here. */
export function kinds(app) {
	const text = (value) => value.replaceAll("&", "&amp;").replaceAll("<", "&lt;");
	const own = app.files.filter(({ type }) => /\/(x-|vnd\.)/.test(type));
	if (own.length === 0) return null;
	const lines = own.flatMap(({ name, type, extensions }) => [
		`\t<mime-type type="${type}">`,
		`\t\t<comment>${text(name)}</comment>`,
		...extensions.map((one) => `\t\t<glob pattern="*.${one}"/>`),
		"\t</mime-type>",
	]);
	return `<?xml version="1.0" encoding="UTF-8"?>
<mime-info xmlns="http://www.freedesktop.org/standards/shared-mime-info">
${lines.join("\n")}
</mime-info>
`;
}

/** `usr/`, as both hold it. */
function tree(folder, app, executable, icon) {
	put(join(folder, "usr/bin", app.slug), readFileSync(executable), 0o755);
	put(join(folder, "usr/share/applications", `${app.id}.desktop`), entry(app));
	const own = kinds(app);
	if (own) put(join(folder, "usr/share/mime/packages", `${app.id}.xml`), own);
	for (const [size, png] of sizes(icon, ICONS))
		put(
			join(
				folder,
				`usr/share/icons/hicolor/${size}x${size}/apps/${app.id}.png`,
			),
			png,
		);
}

export function control(app, architecture, libc, size) {
	const mail = app.email ?? "nobody@localhost";
	return [
		`Package: ${app.slug}`,
		`Version: ${app.version}`,
		`Architecture: ${architecture}`,
		`Maintainer: ${app.publisher} <${mail}>`,
		`Installed-Size: ${Math.ceil(size / 1024)}`,
		`Depends: libc6 (>= ${libc}), ${DEPENDS.join(", ")}`,
		`Recommends: ${RECOMMENDS.join(", ")}`,
		"Section: misc",
		"Priority: optional",
		...(app.homepage ? [`Homepage: ${app.homepage}`] : []),
		`Description: ${app.description}`,
		"",
	].join("\n");
}

export function deb({ app, executable, icon, work, out }) {
	const folder = join(work, "deb");
	tree(folder, app, executable, icon);
	const binary = readFileSync(executable);
	const architecture = { x64: "amd64", arm64: "arm64" }[process.arch];
	put(
		join(folder, "DEBIAN/control"),
		control(app, architecture, glibc(binary), binary.length),
	);
	const file = join(out, `${app.slug}_${app.version}_${architecture}.deb`);
	execFileSync("dpkg-deb", ["--build", "--root-owner-group", folder, file], {
		stdio: ["ignore", "ignore", "inherit"],
	});
	return file;
}

async function runtime(architecture, cache) {
	const file = join(cache, `appimage-runtime-${RUNTIME}-${architecture}`);
	if (!existsSync(file)) {
		const url = `https://github.com/AppImage/type2-runtime/releases/download/${RUNTIME}/runtime-${architecture}`;
		mkdirSync(cache, { recursive: true });
		// curl, and not fetch: it goes through the proxy the shell is set to.
		execFileSync("curl", ["-fsSL", "--retry", "3", "-o", `${file}.part`, url], {
			stdio: ["ignore", "ignore", "inherit"],
		});
		copyFileSync(`${file}.part`, file);
	}
	const sum = createHash("sha256").update(readFileSync(file)).digest("hex");
	if (sum !== RUNTIMES[architecture])
		throw new Error(`${file} is not the AppImage runtime expected: delete it`);
	return file;
}

export async function appImage({ app, executable, icon, work, out, cache }) {
	const folder = join(work, "AppDir");
	tree(folder, app, executable, icon);
	put(join(folder, `${app.id}.desktop`), entry(app));
	const [largest] = [...sizes(icon, [256]).values()];
	put(join(folder, `${app.id}.png`), largest);
	symlinkSync(`${app.id}.png`, join(folder, ".DirIcon"));
	symlinkSync(`usr/bin/${app.slug}`, join(folder, "AppRun"));
	const architecture = { x64: "x86_64", arm64: "aarch64" }[process.arch];
	const image = join(work, "app.squashfs");
	execFileSync(
		"mksquashfs",
		[
			...[folder, image, "-root-owned", "-noappend", "-quiet", "-no-progress"],
			...["-comp", "zstd", "-Xcompression-level", "19"],
		],
		{ stdio: ["ignore", "ignore", "inherit"] },
	);
	const file = join(out, `${app.slug}-${app.version}-${architecture}.AppImage`);
	copyFileSync(await runtime(architecture, cache), file);
	await pipeline(
		createReadStream(image),
		createWriteStream(file, { flags: "a" }),
	);
	chmodSync(file, 0o755);
	return file;
}
