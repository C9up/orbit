# orbit on a desktop (prototype)

The same aurora components and the same Rust host (`crates/orbit-host`) as on
Android, in a desktop window. Only the platform layer is new: the host's mount
operations are drawn on the GPU by [vello](https://github.com/linebender/vello)
in a [winit](https://github.com/rust-windowing/winit) window, with text by
[parley](https://github.com/linebender/parley), instead of being applied to
Android views. No webview, no React Native.

It answers one question: is this worth it against a webview? It is not part of
the published package, and changes nothing outside this folder.

## Try it

Needs Rust, Node 22, and the `ream` CLI (or `REAM=/path/to/ream`) for the
style table.

```sh
pnpm install                                         # in orbit's root, once
cd desktop
pnpm install --ignore-workspace
pnpm build:native && pnpm build:demo
pnpm demo                                            # 10,000 messages
pnpm bench                                           # scrolls 600 frames, prints JSON
node js/launch.mjs demo/dist/app.mjs --bench=600 --uncapped   # without vsync
```

"Block JS for 2 s" shows what the design buys: the list still scrolls and the
animation still plays while the app's thread is busy.

## How it works

```
Node, main thread                     Node, worker
winit window, input, vello            the app: aurora, orbit's JS, taffy layout
scroll, gestures, animations   <----  mount operations, motion values
                               ---->  clicks, scroll offsets, window size
```

- The window has the main thread because macOS allows it nowhere else.
- `src/scene.rs`: the mounted views, hit-testing, scrolling (`OrbitHost.kt`'s job).
- `src/paint.rs`: views to vello. `src/text.rs`: measure and layout.
- `src/window.rs`: the loop, the GPU surface, the mouse, the benchmark.
- `js/launch.mjs` starts both threads; `js/run.ts` is the app's `run()`.

Sizes are laid out in dp and scaled when drawn, so text stays sharp on HiDPI.

## What the benchmark prints

- `launchToFirstFrameMs`: from the start of Node to the app's first views.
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

- Typing: fields show their text or placeholder. Selection, IME and clipboard
  are the hard part of what is left.
- Accessibility (AccessKit), keyboard focus, hover, cursors.
- Images (the box keeps its place), backdrop blur.
- Dragging the scrollbar, text selection, several windows, menus, dialogs.
- Packaging: it runs from Node; no installer, no signature.
