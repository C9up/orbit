/** A Mac's app, and the disk image it is dragged out of. */
import { execFileSync } from "node:child_process";
import {
	chmodSync,
	copyFileSync,
	mkdirSync,
	symlinkSync,
	writeFileSync,
} from "node:fs";
import { join } from "node:path";
import { icns } from "./icons.mjs";

export function plist(app) {
	const text = (value) =>
		value.replaceAll("&", "&amp;").replaceAll("<", "&lt;");
	const entries = {
		CFBundleName: app.name,
		CFBundleDisplayName: app.name,
		CFBundleIdentifier: app.id,
		CFBundleExecutable: app.slug,
		CFBundleIconFile: "app.icns",
		CFBundlePackageType: "APPL",
		CFBundleShortVersionString: app.version,
		CFBundleVersion: app.version,
		CFBundleInfoDictionaryVersion: "6.0",
		LSMinimumSystemVersion: "11.0",
	};
	const lines = Object.entries(entries).map(
		([key, value]) => `\t<key>${key}</key>\n\t<string>${text(value)}</string>`,
	);
	const types = app.files.map(
		({ name, extensions }) => `
		<dict>
			<key>CFBundleTypeName</key>
			<string>${text(name)}</string>
			<key>CFBundleTypeRole</key>
			<string>Editor</string>
			<key>LSHandlerRank</key>
			<string>Alternate</string>
			<key>CFBundleTypeExtensions</key>
			<array>${extensions.map((one) => `<string>${one}</string>`).join("")}</array>
		</dict>`,
	);
	if (types.length > 0)
		lines.push(
			`\t<key>CFBundleDocumentTypes</key>\n\t<array>${types.join("")}\n\t</array>`,
		);
	return `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
${lines.join("\n")}
	<key>NSHighResolutionCapable</key>
	<true/>
</dict>
</plist>
`;
}

export function bundle({ app, executable, icon, work }) {
	const folder = join(work, "dmg", `${app.name}.app`);
	const contents = join(folder, "Contents");
	for (const name of ["MacOS", "Resources"])
		mkdirSync(join(contents, name), { recursive: true });
	const program = join(contents, "MacOS", app.slug);
	copyFileSync(executable, program);
	chmodSync(program, 0o755);
	writeFileSync(join(contents, "Resources", "app.icns"), icns(icon));
	writeFileSync(join(contents, "Info.plist"), plist(app));
	return folder;
}

/** `ORBIT_SIGN`: a certificate's name. Without one, only this Mac trusts it. */
export function dmg(given) {
	const { app, work, out } = given;
	const folder = bundle(given);
	const run = (command, args) =>
		execFileSync(command, args, { stdio: "inherit" });
	const sign = process.env.ORBIT_SIGN;
	run("codesign", [
		...["--force", "--sign", sign ?? "-"],
		...(sign ? ["--options", "runtime", "--timestamp"] : []),
		folder,
	]);
	symlinkSync("/Applications", join(work, "dmg", "Applications"));
	const file = join(out, `${app.slug}-${app.version}-${process.arch}.dmg`);
	run("hdiutil", [
		...["create", "-volname", app.name, "-srcfolder", join(work, "dmg")],
		...["-ov", "-format", "UDZO", file],
	]);
	return file;
}
