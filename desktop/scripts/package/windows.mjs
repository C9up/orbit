/**
 * Windows' installer, written by NSIS (https://nsis.sourceforge.io), which also
 * runs on Linux. For the user alone, in their own folder: it asks for no
 * administrator.
 */
import { execFileSync } from "node:child_process";
import { existsSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { ico } from "./icons.mjs";

const LANGUAGES = [
	"English",
	"French",
	"German",
	"Spanish",
	"Italian",
	"Portuguese",
	"PortugueseBR",
];
const RUNNING = [
	"is open. Close it, then try again.",
	"est ouvert. Fermez-le, puis réessayez.",
	"ist geöffnet. Schließen Sie es und versuchen Sie es erneut.",
	"está abierto. Ciérrelo e inténtelo de nuevo.",
	"è aperto. Chiuderlo e riprovare.",
	"está aberto. Feche-o e tente novamente.",
	"está aberto. Feche-o e tente novamente.",
];

/** As NSIS reads a string. */
const quoted = (text) =>
	`"${text.replaceAll("$", "$$$$").replaceAll('"', '$\\"')}"`;

export function script(app, { executable, icon, file, size }) {
	const inside = (text) => quoted(text).slice(1, -1);
	const program = inside(`${app.name}.exe`);
	const uninstall = `Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\${app.id}`;
	const value = (name, text) =>
		`  WriteRegStr HKCU "${uninstall}" "${name}" ${text}`;
	// Written over while it runs, a program is left broken.
	const wait = (prefix) => `
Function ${prefix}WaitClosed
  again:
  IfFileExists "$INSTDIR\\${program}" 0 closed
  ClearErrors
  FileOpen $0 "$INSTDIR\\${program}" a
  IfErrors 0 free
    ; The app that starts this one to update itself is closing.
    \${If} $Closing > 0
      IntOp $Closing $Closing - 1
      Sleep 250
      Goto again
    \${EndIf}
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(RUNNING)" /SD IDCANCEL IDRETRY again
    SetErrorLevel 3
    Quit
  free:
  FileClose $0
  closed:
FunctionEnd`;
	const kinds = app.files.flatMap(({ name, extensions }) =>
		extensions.map((extension) => ({ name, extension })),
	);
	const classes = "Software\\Classes";
	const told =
		"  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'";
	// Offered for each; what opens it already, if anything, goes on doing so.
	const offered = kinds.map(({ name, extension }) => {
		const kind = `${classes}\\${app.id}.${extension}`;
		return `  WriteRegStr HKCU "${kind}" "" ${quoted(name)}
  WriteRegStr HKCU "${kind}\\DefaultIcon" "" '"$INSTDIR\\${program}",0'
  WriteRegStr HKCU "${kind}\\shell\\open\\command" "" '"$INSTDIR\\${program}" "%1"'
  WriteRegStr HKCU "${classes}\\.${extension}\\OpenWithProgids" "${app.id}.${extension}" ""
  ReadRegStr $0 HKCR ".${extension}" ""
  \${If} $0 == ""
    WriteRegStr HKCU "${classes}\\.${extension}" "" "${app.id}.${extension}"
  \${EndIf}`;
	});
	const withdrawn = kinds.map(
		({ extension }) => `  DeleteRegKey HKCU "${classes}\\${app.id}.${extension}"
  DeleteRegValue HKCU "${classes}\\.${extension}\\OpenWithProgids" "${app.id}.${extension}"
  ReadRegStr $0 HKCU "${classes}\\.${extension}" ""
  \${If} $0 == "${app.id}.${extension}"
    DeleteRegValue HKCU "${classes}\\.${extension}" ""
  \${EndIf}`,
	);
	const all = (lines) => (lines.length ? `${[...lines, told].join("\n")}\n` : "");
	return `; Written by scripts/package/windows.mjs
Unicode true
SetCompressor /SOLID lzma
!include MUI2.nsh
!include WinVer.nsh
!include FileFunc.nsh

Var Closing

Name ${quoted(app.name).replaceAll("&", "&&")}
OutFile ${quoted(file)}
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\\Programs\\${inside(app.name)}"
InstallDirRegKey HKCU "${uninstall}" "InstallLocation"
BrandingText " "

VIProductVersion "${app.version}.0"
VIAddVersionKey /LANG=0 "ProductName" ${quoted(app.name)}
VIAddVersionKey /LANG=0 "CompanyName" ${quoted(app.publisher)}
VIAddVersionKey /LANG=0 "LegalCopyright" ${quoted(app.publisher)}
VIAddVersionKey /LANG=0 "FileDescription" ${quoted(app.name)}
VIAddVersionKey /LANG=0 "FileVersion" "${app.version}"
VIAddVersionKey /LANG=0 "ProductVersion" "${app.version}"

!define MUI_ICON ${quoted(icon)}
!define MUI_UNICON ${quoted(icon)}
!define MUI_WELCOMEFINISHPAGE_BITMAP "\${NSISDIR}\\Contrib\\Graphics\\Wizard\\nsis3-metro.bmp"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\\${program}"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
${LANGUAGES.map((name) => `!insertmacro MUI_LANGUAGE "${name}"`).join("\n")}
${LANGUAGES.map((name, at) => `LangString RUNNING \${LANG_${name.toUpperCase()}} ${quoted(`${app.name} ${RUNNING[at]}`)}`).join("\n")}

Function .onInit
  ; It brings ICU, which the app takes languages from.
  \${IfNot} \${AtLeastBuild} 18362
    MessageBox MB_ICONSTOP "Windows 10 1903 +" /SD IDOK
    SetErrorLevel 2
    Quit
  \${EndIf}
  ; Counted in quarters of a second.
  StrCpy $Closing 0
  \${GetParameters} $1
  ClearErrors
  \${GetOptions} $1 "/UPDATE" $2
  \${IfNot} \${Errors}
    StrCpy $Closing 120
  \${EndIf}
FunctionEnd
${wait("")}
${wait("un.")}

Section
  Call WaitClosed
  SetOutPath "$INSTDIR"
  ; Beside the old one until it is whole.
  File ${quoted(`/oname=${app.name}.exe.new`)} ${quoted(executable)}
  Delete "$INSTDIR\\${program}"
  Rename "$INSTDIR\\${program}.new" "$INSTDIR\\${program}"
  WriteUninstaller "$INSTDIR\\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\\${inside(app.name)}.lnk" "$INSTDIR\\${program}"
${[
	value("DisplayName", quoted(app.name)),
	value("DisplayVersion", `"${app.version}"`),
	value("Publisher", quoted(app.publisher)),
	value("DisplayIcon", `"$INSTDIR\\${program}"`),
	value("InstallLocation", '"$INSTDIR"'),
	value("UninstallString", `'"$INSTDIR\\uninstall.exe"'`),
	value("QuietUninstallString", `'"$INSTDIR\\uninstall.exe" /S'`),
	...(app.homepage ? [value("URLInfoAbout", quoted(app.homepage))] : []),
].join("\n")}
  WriteRegDWORD HKCU "${uninstall}" "EstimatedSize" ${Math.ceil(size / 1024)}
  WriteRegDWORD HKCU "${uninstall}" "NoModify" 1
  WriteRegDWORD HKCU "${uninstall}" "NoRepair" 1
${all(offered)}  \${GetParameters} $1
  ClearErrors
  \${GetOptions} $1 "/REOPEN" $2
  \${IfNot} \${Errors}
    Exec '"$INSTDIR\\${program}"'
  \${EndIf}
SectionEnd

; What the app kept stays, as when it is updated.
Section Uninstall
  Call un.WaitClosed
  Delete "$INSTDIR\\${program}"
  Delete "$INSTDIR\\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\\${inside(app.name)}.lnk"
  DeleteRegKey HKCU "${uninstall}"
  ; The name of its notifications: src/notify/windows.rs.
  DeleteRegKey HKCU "Software\\Classes\\AppUserModelId\\${app.id}"
  ; Opening at login: src/login/windows.rs.
  DeleteRegValue HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "${app.id}"
  DeleteRegValue HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run" "${app.id}"
${all(withdrawn)}SectionEnd
`;
}

function makensis() {
	if (process.env.MAKENSIS) return process.env.MAKENSIS;
	const usual = "C:\\Program Files (x86)\\NSIS\\makensis.exe";
	return process.platform === "win32" && existsSync(usual) ? usual : "makensis";
}

export function installer({ app, executable, icon, size, work, out }) {
	const files = {
		executable,
		icon: join(work, "app.ico"),
		file: join(out, `${app.slug}-${app.version}-setup.exe`),
		size,
	};
	writeFileSync(files.icon, ico(icon));
	const path = join(work, "installer.nsi");
	writeFileSync(path, script(app, files));
	execFileSync(makensis(), ["-V2", "-WX", "-INPUTCHARSET", "UTF8", path], {
		stdio: "inherit",
	});
	return files.file;
}
