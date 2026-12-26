# orbit on a desktop (prototype)

The same aurora components and the same Rust host (`crates/orbit-host`) as on
Android, in a desktop window. Only the platform layer is new: the host's mount
operations are drawn on the GPU by [vello](https://github.com/linebender/vello)
in a [winit](https://github.com/rust-windowing/winit) window, with text by
[parley](https://github.com/linebender/parley), instead of being applied to
Android views. The app's JS runs in Hermes, compiled to bytecode, as on
Android. No webview, no Node, no React Native: one executable.

It answers one question: is this worth it against a webview? It is not part of
the published package, and changes nothing outside this folder.

## Try it

Building needs Rust 1.96 or later, Node 22, pnpm 10 or later, CMake, Ninja, a C++ compiler, and the `ream` CLI
(or `REAM=/path/to/ream`) for the style table; on Linux, ICU's headers too
(`libicu-dev`). Running needs none of them. On Windows (10 1903 or later), build
from the "x64 Native Tools" prompt of Visual Studio, whose compiler Hermes
needs.

```sh
pnpm install                             # in orbit's root, once
cd desktop
pnpm install
pnpm build:hermes                        # once, a few minutes
pnpm build:demo                          # target/release/orbit-desktop
pnpm demo                                # 10,000 messages
pnpm demo:form                           # a sign-in form
pnpm demo:gallery                        # images
pnpm demo:notes                          # notes kept in a local database
pnpm bench                               # scrolls 600 frames, prints JSON
node scripts/run.mjs --bench=600 --uncapped              # without vsync
node scripts/run.mjs other.hbc --id=com.example.app      # another app's bytecode
```

"Block JS for 2 s" shows what the design buys: the list still scrolls and the
animation still plays while the app's thread is busy. In the form, typing goes
on too, and the app gets the text once it is free.

## How it works

```
main thread                           JS thread, Hermes
winit window, input, vello            the app: aurora, orbit's JS, taffy layout
scroll, gestures, animations   <----  mount operations, motion values
                               ---->  clicks, scroll offsets, window size
```

- The window has the main thread because macOS allows it nowhere else.
- `src/scene.rs`: the mounted views, hit-testing, scrolling (`OrbitHost.kt`'s job).
- `src/paint.rs`: views to vello. `src/text.rs`: measure and layout.
- `src/field.rs`: the text fields: editing, selection, clipboard, undo, IME.
- `src/spell.rs`: the spelling of the fields, `src/spell/` with what each system has.
- `src/notify.rs`: notifications, `src/notify/` with what each system has.
- `src/login.rs`: opening at login, `src/login/` with what each system has.
- `src/off/`: what stands for a feature that the app is built without.
- `src/tray.rs`: the icon by the clock, `src/tray/` with what each system has.
- `src/place.rs`, `src/instance.rs`, `src/opened.rs`: where windows were left, one
  app at a time, the files opened with it.
- `src/selection.rs`: the texts selected outside the fields.
- `src/menu.rs`: the menu of a field, or of the selected texts, under the right button, the menu key or
  Shift+F10, in the system's language (English, French, German, Spanish,
  Italian or Portuguese).
- `src/window.rs`: the loop, the GPU surface, the mouse, the keyboard and the
  focus, the benchmark.
- `src/js.cpp`: Hermes, its event loop, orbit's host in JSI. `src/js.rs`: its
  Rust side. `src/main.rs`: the options, the app's bytecode built in.
- `src/keyboard.rs`, `js/keyboard.ts`: the keys the app listens to, its
  shortcuts, the focus it gives.
- `src/modules.rs`: the native modules, as `@c9up/orbit/modules` finds them.
  `src/web.rs`: the network under `fetch`, `XMLHttpRequest`, `WebSocket` and
  `crypto`, with the system's proxy and trusted certificates.
- `src/images.rs`: `<img>`, loaded and decoded on threads of their own, at the
  size shown. `src/assets.rs`: the files bundled with the app.
- `src/access.rs`: what a screen reader is told.
- `src/files.rs`, `src/sqlite.rs`: files and databases, each on a thread of its
  own (`src/worker.rs`), in the app's folders (`src/folders.rs`).
- `src/engines.rs`, `src/atlas.rs`: the engines of chronos and atlas, and the
  SQLite driver atlas uses here.
- `src/picker.rs`, `js/picker.ts`: the Open and Save As dialogs, and the files
  chosen in them.
- `js/run.ts` is the app's `run()`, `js/files.ts` and `js/sqlite.ts` the API
  of the two modules above.

Sizes are laid out in dp and scaled when drawn, so text stays sharp on HiDPI.

## Files and databases

```ts
import { cache, data } from "../js/files.js";
import { openDatabase } from "../js/sqlite.js";

await data.writeText("notes/first.txt", "…"); // whole or not at all
const db = await openDatabase("app.db", {
	migrations: ["CREATE TABLE notes (id INTEGER PRIMARY KEY, text TEXT)"],
});
await db.transaction(async (trx) => {
	await trx.execute("INSERT INTO notes (text) VALUES (?)", ["…"]);
});
```

SQLite is built in. An app writes in folders named by its id: `ORBIT_APP_ID`
when it is built, or `--id=`. Without one, both modules fail with
`E_ORBIT_NO_APP_ID`. Files are in `files/` and databases in `databases/` under:

|         | data                                 | cache                   |
| ------- | ------------------------------------ | ----------------------- |
| Linux   | `~/.local/share/<id>`                | `~/.cache/<id>`         |
| macOS   | `~/Library/Application Support/<id>` | `~/Library/Caches/<id>` |
| Windows | `%LOCALAPPDATA%\<id>`                | `%LOCALAPPDATA%\<id>`   |

Neither is encrypted. Closing the window waits, up to 5 seconds, for the writes
already asked.

### Models, with atlas

[`@c9up/atlas`](https://github.com/C9up/atlas) and `@c9up/chronos` run in the
app, on the same Rust engines as on Node:

```ts
import { openDatabase } from "@c9up/atlas/orbit";
import { BaseModel, Column, PrimaryKey } from "@c9up/atlas/orm";

await openDatabase("app.db", { migrations: { "001_notes": CreateNotes } });
await Note.create({ text: "…" });
```

`migrations` names each class: there is no folder to read in an app. Bundle it
with the `react-native` condition, TypeScript's decorators and `keepNames`, as
`scripts/bytecode.mjs` does: atlas infers foreign keys from class names, which
minifying changes. Transactions run one at a time, on a connection of their
own; one that waits 30 seconds for its turn fails, as does one opened from the
global `db` inside another. SQLite has no boolean: as on Node, a model reads 1
or 0 unless its column has `consume: Boolean`. `demo/notes.ts` is a whole app.

## Tokens, passwords and cookies

[`@c9up/orbit-secure-store`](https://github.com/C9up/orbit-secure-store) works
as on Android, bundled with the `react-native` condition as `ream` does:

```ts
import { getItem, setItem } from "@c9up/orbit-secure-store";

await setItem("session", token);
```

Each value is a file in the app's data folder, `secure/`, sealed with
AES-256-GCM. The key is the app's own, in the system's keychain: Credential
Manager, macOS's Keychain, or on Linux what answers for the Secret Service
(GNOME Keyring, KWallet). Any program the user runs may ask those for it, macOS
aside: this protects a copied disk or backup, not from a hostile program.
There is no biometric check: `requireAuthentication` fails with
`E_ORBIT_SECURE_STORE_NO_BIOMETRICS`.

Cookies that have an end (`Max-Age`, `Expires`) are kept the same way from one
run to the next. The others end with the app, as in a browser. Two windows of
an app do not share theirs: the last to write is the one kept.

Without a keychain or an app id nothing is written, and never in the clear:
`setItem` fails with `E_ORBIT_SECURE_STORE_FAILED`, and cookies last until the
app closes, which it says on stderr.

## The user's files

```ts
import { openFile, openFiles, saveFile } from "../js/picker.js";

const filters = [{ name: "Text", extensions: ["txt", "md"] }];
const file = await openFile({ filters }); // null: the user cancelled
if (file !== null) await file.writeText((await file.readText()).trim());

const copy = await saveFile({ name: "notes.txt", filters });
await copy?.writeText("…");
```

The dialogs are the system's own, and the window goes on drawing behind them.
An app reads and writes the files chosen in them and no other, until it closes.
Saving replaces a file whole or not at all, and keeps its permissions; one with
several names or another owner is written in place.

One dialog at a time: another fails with `E_ORBIT_PICKER_BUSY`. On Linux they
come from xdg-desktop-portal, or else from zenity; without either,
`E_ORBIT_PICKER_UNAVAILABLE`.

Files double-clicked, or given on the command line, open in the app that runs:

```ts
onOpenFiles(async (files) => { // js/picker.ts
	for (const file of files) show(file.name, await file.readText());
});
```

The system offers the app for the kinds that its `desktop.json` lists:

```json
"files": [
	{ "name": "Note", "type": "application/x-orbit-note", "extensions": ["note"] }
]
```

`type` is the standard one if there is one (`text/plain`), or one of your own that
starts with `application/x-`. What opens these files already goes on doing so
until the user says otherwise. An AppImage tells the system nothing by itself.

`pickFiles({ accept: "image/*,.pdf", multiple: true })` gives them as `File`s
instead, like `<input type="file">`: read by `text()` or `arrayBuffer()`, sent in
a `FormData` without crossing to JS, shown by `URL.createObjectURL`. So do files
dropped on the window, in `event.dataTransfer.files`:

```ts
html`<div @dragenter=${light} @dragleave=${dim} @drop=${(event) =>
	add(event.dataTransfer.files)}></div>`;
```

`@dragenter` and `@dragleave` are told once per element, not for each child.
Under Wayland the system does not tell this window of a drag; there, only the
dialogs give files.

A `<textarea>` and an `<input>` of plain text have their spelling checked, in the
languages the system is set to: a wrong word is underlined once it is written,
and the menu of the right button suggests others or adds it to the dictionary.
`spellcheck="false"` turns it off, `"true"` on for another type; a password is
never checked, nor is a field whose `autocomplete` says it is a name or an address
unless asked. Windows and macOS do it with their own checker; Linux with the
hunspell dictionaries installed (`hunspell-fr`, `hunspell-en-us`), and nothing is
checked without one. Words added are the user's in every app, but on Linux, where
they are the app's.

A field with a `@paste` is given the files pasted in it, a copied image as
`image.png`, in `event.clipboardData.files`. A text goes in the field by itself,
unheard. The image is in a temporary folder that goes when the app closes.

`navigator.clipboard` has `readText()` and `writeText()`.

## Windows

```ts
import { mainWindow, openWindow } from "../js/window.js";

const settings = openWindow(() => html`${Settings({})}`, {
	title: "Settings",
	width: 480,
	height: 360,
	minWidth: 320,
	minHeight: 240,
	remember: "settings", // opens where the user left it
	onClose: () => saved(), // false keeps it open
});
settings.setTitle("Settings, changed");
settings.focus();
settings.close();
mainWindow.setTitle("My app");
mainWindow.setMinSize(360, 480);
```

All windows run in the same JS and share its signals. `sm:`, `vw` and
`windowSize()` are of the window they are in; an `overlay()`, and so nebula's
dialogs and menus, opens in the one the user is in. An `id` is one among them
all: `focus(id)` looks in every window. Closing the app's own window ends the app.
They are drawn by one renderer, on one GPU.

An app with an id opens its own window where the user left it, in the size they
gave it, maximized if it was; another window does with a name to `remember` it
by. Wayland tells no app where its windows are: there, only the size is kept.

### Without the system's frame

```ts
openWindow(
	(note) => html`
		<div data-window-drag class="flex h-9 items-center px-2">
			<span class="flex-1">Note</span>
			<button @click=${() => note.minimize()}>–</button>
			<button @click=${() => note.toggleMaximize()}>${() => (note.maximized() ? "Restore" : "Maximize")}</button>
			<button @click=${() => note.close()}>×</button>
		</div>
	`,
	{ frame: false, alwaysOnTop: true },
);
```

`frame: false` leaves the window without its title bar and borders, for the app to
draw its own. An element with `data-window-drag` moves the window when it is held,
and maximizes it when clicked twice; what in it can be pressed or typed in still
is. The window's edges resize it. `mainWindow` has the same functions, and
`setFrame()` and `setAlwaysOnTop()` as any window; `"frame": false` in
`desktop.json` starts the app without a frame (`--no-frame` for a demo).

Wayland lets no app put itself on top of the others.

A packaged app runs once: launched again, it brings its window to the front, so
that two never write to the same files.

A pressed `<a href>` to `http:`, `https:`, `mailto:` or `tel:` opens in the
user's browser or mail program, as `openUrl(url)` (`js/links.ts`) does. Any other
is refused and reported. With `@c9up/orbit/pages`, links are the pages' own: give
it `open: openUrl` for those that leave the server.

## Notifications

```ts
import { notify } from "../js/notifications.js";

const shown = await notify({
	title: "Marie",
	body: "Are you there?",
	tag: "chat-marie", // takes the place of the last one with it
	actions: [{ id: "later", label: "Later" }],
	onClick: (action) => (action === "later" ? snooze() : open(chat)),
});
shown.close();
```

The system's own, whether or not the app is in front. A click brings the app's
window to the front; a button does not. They are plain text, with the app's icon.

- Linux: the desktop's service. Without one, `E_ORBIT_NOTIFICATIONS_UNAVAILABLE`.
- Windows: for an app with an id. They go when the app closes.
- macOS: for a packaged app. The user is asked the first time; refused, there or
  in Windows' settings, it is `E_ORBIT_NOTIFICATIONS_DENIED`.

## By the clock

```ts
import { tray } from "../js/tray.js";

tray(() => ({
	title: `${unread()} unread`,
	items: [
		{ role: "show" },
		{ label: "Mute", checked: muted(), run: () => muted(!muted()) },
		"separator",
		{ role: "quit" },
	],
}));
```

The app's icon in Windows' notification area, a Mac's menu bar or a Linux
panel. While it shows, closing the app's window leaves the app running, with its
timers, its network and its notifications: a click on the icon opens the window
again, where it was; on a Mac the menu does. `keepRunning: false` ends the app
with its window, `tray()` alone has a menu with Show window and Quit.

- The window goes, and its share of the GPU's memory: `requestAnimationFrame`
  waits for it to come back.
- Linux: through StatusNotifierItem, which KDE, Xfce and Cinnamon show, and GNOME
  with an extension. Where nothing shows the icon, closing the window ends the
  app.

## At login

```ts
import { openAtLogin, opensAtLogin } from "../js/login.js";

openAtLogin(true, { hidden: true });
```

The system then opens the app when this user logs in. Have the user ask for it:
it is a box to tick, and what `opensAtLogin()` says is its state, which the
user also changes in the system's settings. `hidden` opens it in its
[icon by the clock](#by-the-clock) alone; if 20 seconds later the icon has
nowhere to show, the window opens. Only a packaged app can: any other throws.

- Linux: a file in `~/.config/autostart`. Windows: the registry's `Run`; the Task
  Manager lists it. macOS: a launch agent; turned off in the system's settings,
  `opensAtLogin()` does not know it.
- An app that was moved, as an AppImage may be, is opened from where it last ran.

## The menu bar

```ts
import { menuBar } from "../js/menubar.js";

menuBar(() => [
	{ label: "File", items: [
		{ label: "Save", shortcut: "Mod+S", run: save, disabled: !changed() },
		{ label: "Recent", items: recent().map((name) => ({ label: name, run: () => open(name) })) },
		"separator",
		{ role: "close" },
		{ role: "quit" },
	] },
	{ label: "Edit", items: [{ role: "undo" }, { role: "copy" }, { role: "paste" }] },
	{ label: "View", items: [{ label: "Wrap", checked: wraps(), run: () => wraps(!wraps()) }] },
]);
```

It is shown again when a signal it reads changes. A `role` (`undo`, `redo`,
`cut`, `copy`, `paste`, `selectAll`, `close`, `minimize`, `quit`) needs nothing
else: the window does it, in the user's language, and greys what cannot be done.
The shortcuts work in every window. On Linux and Windows the bar is above the
app's own window, dark when `colorScheme()` is; Alt, F10 or Alt and a title's
first letter open it, and it opens while JS is busy. On a Mac it is the
system's, which has never been run. `pnpm demo:windows` shows both.

## Selecting text

The mouse selects the app's texts as in a browser: drag, double-click for a
word, triple-click for a paragraph, Shift and a click to go on to there, and a
drag past the edge of what scrolls scrolls it. Ctrl+C (Command on a Mac) and
the right button's menu copy, Ctrl+A selects the page or the dialog in front.
It is all the window's: a busy app selects too.

A selection stays in what scrolls where it began, else in the page or the layer.
Lines are copied as lines, and a table's cells with tabs between them. A list's
rows that scroll away stay selected, and are copied.

The words of a control (`<button>`, or its `role`) are left out, and so are those in
`select-none`. Dragging something with a `@click` selects, and is no press.
Where the app hears `@pan` or `@swipe` it has the drag, unless the texts are in
a `select-text`. An element with a `@contextmenu` shows its own menu.

## Images

`<img src>` takes what it takes on a phone: `https://`, a file's address
(`data.uri("photo.jpg")`), bytes, or the name of a file bundled with the app.
Those are in the folder `ORBIT_ASSETS` names when the app is built, or in
`--assets=DIR` when it runs. PNG, JPEG, WebP, GIF and BMP.

A photo is decoded to the size it shows at, large ones one at a time. Images
that leave the screen stay in a 32 MB cache, then go.

Animated GIF, WebP and PNG play, as many times as they say, 16 at once: past
that, the first frame shows. Frames are decoded one by one as they show, and
none for an image off screen; it starts again from the first when it is back.

## Keyboard and screen readers

Tab goes through the fields and through everything with a `@click`, Enter and
Space press, the arrows, Page Up, Page Down, Home and End scroll. A blue ring
shows where the keyboard is, once it has been used. `tabindex="-1"` skips an
element, `disabled` turns it off, and an `aria-modal` keeps Tab inside it. A
`role="presentation"` with a `@click` is for the mouse alone.
A `role="toolbar"` is one stop: the arrows, Home and End go among its controls.

`@keydown` and `@keyup` hear the keys as in a browser: from what has the
keyboard up to the app's root, which hears them all, with `key`, `code`, `ctrlKey`…,
`preventDefault()` and `stopPropagation()`. Enter, Tab and the arrows wait for
the app's answer when it listens to them, and so do the keys typed after them:
none is lost if the app is late. Letters show at once.

```ts
import { focus, shortcut } from "../js/keyboard.js";

const remove = shortcut("Mod+S", save); // Command on a Mac, Ctrl elsewhere
focus("search"); // the element with this id, as soon as it shows
```

`pnpm demo:keys` has tabs, a menu and a message box made with these.

The styles follow: `hover:`, `active:`, `focus:`, `focus-visible:`,
`focus-within:`, their `group-*` and `peer-*`, `cursor-*`, and `z-*`, among
siblings. A phone, which
says none of these states, styles as if they never held.

Screen readers are told what the template says, through
[accesskit](https://accesskit.dev): the tag (`<button>`, `<h1>`, `<li>`…), the
`role`, `aria-label`, `aria-labelledby`, `aria-describedby`, `<label for>`,
`alt`, and the states (`aria-checked`, `aria-expanded`, `aria-live`…). A
`@click` on a `<div>` is told as a button. orbit sends all that to hosts that
ask for it (`src/semantics.ts`): phones do not yet.

## What floats

`overlay()` shows a template above the app, outside of any scroll or clipping;
`boxOf()` and `watchBox()` say where an element is in the window, and
`reveal()` scrolls a list to one of its rows, a lazy one's built if need be;
`onPressOutside()` tells when the mouse goes down elsewhere (`src/overlay.ts`, in
orbit itself). A layer's `maxHeight` makes what it holds scroll, `windowSize()`
is the window's and `textOf()` what an element shows. `pnpm demo:keys` builds its
menu with them. On a phone they work the same, but nothing says
`onPressOutside`.

A closed layer stays until its exit animations are over (`data-closed:animate-out`
once its `data-state` says `closed`), out of reach of the mouse, the keyboard and
`id`s.

When a layer that has the keyboard closes, it goes back to what had it before.
`focusIn(id)` (`js/keyboard.ts`) gives it to the first thing in an element, a
dialog's panel; with `aria-modal="true"` Tab stays in there.

`@contextmenu` is the right button, or the menu key and Shift+F10 on what has the
keyboard, with `clientX` and `clientY`. A field keeps its own menu.

`@mouseenter` and `@mouseleave` say, in `event.moved`, whether the mouse moved or
the element did, by a scroll: a list walked by the keyboard under a resting
mouse ignores the latter.

`@wheel` is a trackpad moved sideways, or the wheel with Shift: `deltaX`, in px.
One with Ctrl (or a pinch, on a Mac) and one that scrolls nothing are told too,
with `deltaY`, `ctrlKey` and where the pointer is, `pageX` and `pageY`.
Up and down scrolls by itself. `revealEnd(id)` scrolls to the end what scrolls in
an element, a log that grows; `scrollTo(id, y, { smooth })` to a place in it.
`scrollOf(id)` says how far it is, of how much, and `watchScroll(id, listener)`
tells each scroll, and whether it was the user's. `boxOfEach(ids)` is `boxOf` for
many elements in one question.

`<input type="checkbox">` and `type="radio"` are pressed, by the mouse, the
keyboard or their `<label>`; `checked:` and `peer-checked:` follow.
`pointer-events-none` lets the mouse through, but for what is
`pointer-events-auto` in it, and what sticks out of a box is
pressed there too, unless the box clips. `<input type="range">` is pressed,
dragged, or moved by the arrows, Page Up, Page Down, Home and End.

## What moves

`transition-*` plays the changes of colours, `opacity`, `box-shadow`,
`translate-*`, `scale-*` and `rotate-*`, with its duration, delay and curve.
`animate-spin`, `-pulse`, `-ping` and `-bounce` play too, and tw-animate's
`animate-in` and `animate-out`. orbit sends how once (`src/finish.ts`) and the
window's thread plays them (`src/finish.rs`): a busy app does not stop them. One
that never ends costs nothing once scrolled away.

`animate-accordion-down` and `-up` open and close a section: it is laid out as it
ends, once, and the window slides all that moved (`Slide`). `afterExit(id, run)`
tells when an element's exit is over, to hide or remove it.

Linear gradients (`bg-linear-to-r from-… to-…`, `repeating-linear-gradient()`, in a
class or a `style`) are painted; radial and conic ones, and `background-size`, are not.

Not played: a text's colour and other changes of size or layout, which come at once;
other `@keyframes`; skews and 3D. What the app removes from its page goes at once,
without its `animate-out`; a layer that closes plays it.

Each corner and each side of a border may differ (`rounded-t-xl`, `border-b`).
A phone is sent none of this section and draws as before.

## Languages

`js/run.ts` brings `Intl` whole: `DateTimeFormat`, `NumberFormat`, `Collator`,
`PluralRules`, `ListFormat`, `RelativeTimeFormat`, `DisplayNames`, `Segmenter`
and `Locale`, and the methods that go through them, such as
`toLocaleDateString` and `localeCompare`. `js/intl/` follows the standard on top
of the system's ICU, so the wording is that of its version, as from one browser
to another. An AM or PM follows a plain space, as browsers write it.

On Windows that is `icu.dll`, there since Windows 10 1903. Windows 10's is old:
an "or" list is only worded in the common languages, others get a `/`, and a range
of numbers is two numbers and a dash.

On Linux an executable needs the ICU of the machine that built it, by major
version. `ORBIT_STATIC_ICU=1` at build time puts it inside, for 34 MB more: do
so for one you give to others. It needs ICU's `.a` files (`libicu-dev`), looked
for in the usual folders and in `ORBIT_ICU_DIR`.

## Tests

```sh
pnpm test           # the Rust side
pnpm test:package   # the packaging scripts
pnpm test:web       # orbit's web API conformance suite, in the executable
pnpm test:intl      # dates, numbers, plurals, order…
pnpm test:storage   # files and databases, over two launches (Linux)
pnpm test:atlas     # atlas and chronos on a local database, the same way (Linux)
pnpm test:secure    # tokens and cookies, with a GNOME Keyring of its own (Linux)
pnpm test:picker    # the user's files, with a stand-in for the dialogs (Linux)
```

Only Linux is tried for real. The Windows executable was built with MinGW, with
stand-ins for what it lacks and ICU 75 beside it, and passes the same suites
under Wine; Microsoft's compiler and a real Windows were not tried. For macOS the Rust
side was type-checked, no more: neither Hermes nor the app was built for it.

## Packaging an app

```sh
pnpm package path/to/desktop.json        # in desktop/dist/
pnpm package:notes                       # the notes demo
```

```json
{
	"name": "Orbit Notes",
	"id": "com.c9up.orbit.notes",
	"version": "0.1.0",
	"publisher": "C9up",
	"description": "Notes kept on this computer",
	"category": "Office",
	"entry": "../notes.ts",
	"css": "../app.css",
	"icon": "icon.png",
	"width": 480,
	"height": 640
}
```

### What the app is made of

The window, what is in it, the menu bar and the clipboard are in every app. The
rest is for it to list, and what it does not list is not in its executable:

```json
"features": ["picker", "sqlite", "tray"]
```

| Feature | What it brings |
|---|---|
| `network` | `fetch`, `XMLHttpRequest`, `WebSocket`, cookies, images in https |
| `files` | [the app's own files](#files-and-databases) |
| `sqlite` | [a local database](#files-and-databases) |
| `atlas` | [models](#models-with-atlas), with `sqlite` and `chronos` |
| `chronos` | the engine of `@c9up/chronos` |
| `secure-store` | [what is kept encrypted](#tokens-passwords-and-cookies) |
| `picker` | [the user's files](#the-users-files): dialogs, files dropped, pasted or opened with the app |
| `notifications` | [the system's notifications](#notifications) |
| `tray` | [the icon by the clock](#by-the-clock) |
| `login` | [opening at login](#at-login) |
| `spellcheck` | wrong words underlined in the fields |
| `single-instance` | launched again, the app shows its window instead of opening twice |
| `updates` | [the app updates itself](#updates), with `network` |

`pnpm package` refuses an app that imports from `js/` what it does not list. What
it cannot see, a `fetch` without `network` for one, fails when the app does it, with
an error that names the feature. The demos and the tests are built with all.

`assets`, a folder, `homepage`, `email`, `background` and `frame` can be given too, and
[where updates are](#updates). The icon is a square
PNG, 256 px at least and better 1024; each system's sizes are made from it. The
`id` names the app's folders: changed, the app finds none of what it kept.

| Built on | Gives | Needs |
|---|---|---|
| Linux | a `.deb`, and an AppImage: one file for the other Linuxes | `dpkg-deb`, `mksquashfs` (squashfs-tools), `curl` |
| Windows | an installer, for the user alone, without an administrator | [NSIS](https://nsis.sourceforge.io) 3 |
| a Mac | a `.dmg` | Xcode's tools |

- Each system's is built on that system. A Linux one runs with the glibc it was
  built with or a later one: build on the oldest to support. It carries its own
  ICU.
- Installing a newer version replaces the older one. What the app kept stays,
  uninstalled too.
- Nothing is signed: Windows warns before the installer runs. On a Mac,
  `ORBIT_SIGN` names the certificate to sign with; the image must then be
  notarized by hand, or macOS refuses it.
- On Windows it has run under Wine only, and never on a Mac.
- `target/release/orbit-desktop` is then the packaged app: `pnpm build:demo`
  builds the demo again.
- While the app starts, its window shows its icon and a bar that moves, on
  `background` (`#ffffff` when left out): the colour of its first screen looks
  best. A start under 0.3 s shows the background only. The first one compiles the
  GPU's programs: a moment with a GPU, up to about ten seconds without any.

## Updates

```ts
const update = await checkForUpdate(); // js/updates.ts
if (update?.installs) {
	await update.download((received, total) => progress(received / total));
	update.restart(); // or nothing: it is installed when the app closes
}
```

1. `pnpm package:key ~/keys/notes.key` makes the key that signs the app's updates,
   and prints its public half. Keep the file out of the repository, and keep a
   copy: without it, the apps already installed can no longer be updated.
2. In `desktop.json`, `"updatesKey"` is what it printed, and `"updates"` the
   address of a folder on any web server, in https. A GitHub repository's
   releases do: `https://github.com/me/notes/releases/latest/download/`.
3. `ORBIT_UPDATE_KEY=~/keys/notes.key pnpm package desktop.json --notes=NEWS.txt`
   writes a signed `.json` beside each file made. Put both on the server, the
   `.json` last.

An app installs nothing that its key did not sign, nor an older version than its
own, whoever holds the server. The AppImage is replaced where it is, under the
name it has; on Windows the installer runs without a question. A `.deb` and a
Mac's app do not replace themselves (`installs` is false): `update.open()` opens
the download in the browser.

## What the benchmark prints

- `launchToFirstFrameMs`: from the start of the process to the app's
  first views.
- `frameMs`: time between frames. With vsync it sits at the screen's period;
  what matters is how far p99 strays from it.
- `windowThreadMs`: the window thread's work per frame, waiting for the screen
  left out. It includes submitting to the GPU, not the GPU's own time: compare
  `frameMs` with `--uncapped` for that.

- `processes`, `rssMb`, `pssMb`: every process the app takes. `pssMb` (Linux
  only) divides shared pages among those sharing them: the fairer figure. Read
  with the window still open, so what the GPU's driver holds counts. With a
  software GPU all of it is the process's; a graphics card has its own memory.

## Against a webview

`webview/` shows the same component (`demo/conversation.ts`) in a Tauri
window. It is the benchmark's other side, and nothing else: orbit does not use
it. It needs [Tauri's system packages](https://v2.tauri.app/start/prerequisites/).

```sh
pnpm build:webview
pnpm demo:webview
pnpm bench:webview
```

A webview always follows the screen's refresh, so compare `frameMs` without
`--uncapped`. On macOS its processes are found by name: close Safari first.

On one Linux machine without a GPU, the 10,000 messages took 175 MB here and
370 MB in the webview (3 processes), and showed after 0.25 to 0.3 s and 1.0 to
1.4 s.

vello alone would add 170 MB, for buffers as large as its largest test scenes
need. `vendor/vello` is a copy with one addition, which lets `src/room.rs` size
them by what the last frames used. A frame that lacks room leaves the previous
one on screen and is drawn again with more.

## Not there

- The blue ring cannot be turned off (`outline-none`). An inline element's
  padding and border are not drawn.
- `preventDefault()` on what is typed in a field, Enter, Tab and the up and
  down arrows aside.
- In a field: scrolling while a selection is
  dragged past the edge, the middle click's paste on Linux. `inputmode` and
  `autocomplete` do nothing.
- AVIF, SVG files. Backdrop blur.
- Windows that one can see through; a menu bar in another window than the app's own.
- Outside the fields: extending the selection with the keyboard, the middle
  click's paste on Linux, and Ctrl+A over a lazy list's rows not built yet. A
  screen reader is not told what is selected.
- `<select multiple>`, refused by name.
- The user's folders: a dialog chooses files only, and what it chose is
  forgotten when the app closes. The Linux dialog's “read-only” is not heeded. Dragging
  files out of the window.
- Files read or written piece by piece: they cross to JS whole, as base64, up
  to 256 MB for the user's.
- npm packages that need Node, atlas and chronos aside. atlas's own commands
  (`make:migration`…) stay on Node too.
- Streamed uploads.
- Installers signed for Windows, an update of a part of the app only. On Linux the executable needs the
  major version of ICU it was built with, or its own: see [Languages](#languages).
