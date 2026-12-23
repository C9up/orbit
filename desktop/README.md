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

Building needs Rust, Node 22, CMake, Ninja, a C++ compiler, and the `ream` CLI
(or `REAM=/path/to/ream`) for the style table; on Linux, ICU's headers too
(`libicu-dev`). Running needs none of them.

```sh
pnpm install                             # in orbit's root, once
cd desktop
pnpm install --ignore-workspace
pnpm build:hermes                        # once, a few minutes
pnpm build:demo                          # target/release/orbit-desktop
pnpm demo                                # 10,000 messages
pnpm demo:form                           # a sign-in form
pnpm bench                               # scrolls 600 frames, prints JSON
./target/release/orbit-desktop --bench=600 --uncapped    # without vsync
./target/release/orbit-desktop other.hbc                 # another app's bytecode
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
- `src/window.rs`: the loop, the GPU surface, the mouse, the keyboard and the
  focus, the benchmark.
- `src/js.cpp`: Hermes, its event loop, orbit's host in JSI. `src/js.rs`: its
  Rust side. `src/main.rs`: the options, the app's bytecode built in.
- `src/modules.rs`: the native modules, as `@c9up/orbit/modules` finds them.
  `src/web.rs`: the network under `fetch`, `XMLHttpRequest`, `WebSocket` and
  `crypto`, with the system's proxy and trusted certificates.
- `js/run.ts` is the app's `run()`.

Sizes are laid out in dp and scaled when drawn, so text stays sharp on HiDPI.

## Tests

```sh
pnpm test           # the Rust side
pnpm test:web       # orbit's web API conformance suite, in the executable
```

## What the benchmark prints

- `launchToFirstFrameMs`: from the start of the process to the app's
  first views.
- `frameMs`: time between frames. With vsync it sits at the screen's period;
  what matters is how far p99 strays from it.
- `windowThreadMs`: the window thread's work per frame, waiting for the screen
  left out. It includes submitting to the GPU, not the GPU's own time: compare
  `frameMs` with `--uncapped` for that.

- `processes`, `rssMb`, `pssMb`: every process the app takes. `pssMb` (Linux
  only) divides shared pages among those sharing them: the fairer figure.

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

## Not there

- Accessibility (AccessKit), hover. Tab goes through the fields only: buttons
  do not take the keyboard.
- In a field: a context menu, spell checking, scrolling while a selection is
  dragged past the edge, the middle click's paste on Linux. `inputmode` and
  `autocomplete` do nothing.
- Images (the box keeps its place), backdrop blur.
- Dragging the scrollbar, selecting text outside a field, several windows, menus, dialogs.
- Native modules but the network's: no files, no database. npm packages that
  need Node do not run.
- Cookies kept from one run to the next; streamed uploads.
- `Intl`: Hermes is built without it.
- Packaging: no installer, no signature. On Linux the executable needs the
  major version of ICU it was built with.
