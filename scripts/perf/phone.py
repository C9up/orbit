#!/usr/bin/env python3
"""orbit against plain Android views, on a phone (orbit story 04-01).

One command per axis, each in alternated series (orbit, native, orbit, ...):

    python3 scripts/perf/phone.py scroll  [--runs 3] [--bare] [--cards 400]  frame times while a list scrolls
    python3 scripts/perf/phone.py startup [--runs 5]   cold start to the first frame with content
    python3 scripts/perf/phone.py tap     [--runs 3] [--screen rows]  from a tap to the frame that shows its effect
    python3 scripts/perf/phone.py widget  [--runs 15]  a home-screen widget update, cold then warm

The app is labs/orbit-app, com.c9up.orbitlab (labs/rn-jsi-spike,
com.rnjsispike, for `widget`): its orbit modes
(MainActivity `--es mode`) and their plain-views twins (NativeBaseline,
`--es screen`, in a process without React Native).

The phone may be someone's own: before every `input`, the script checks that
the app has the focus and stops otherwise. It compiles the app (`speed`) and
waits for dex2oat first, as orbit's lesson on measuring frames says.
Reading `scroll`: trust the jank % (frames that missed their vsync) first.
The median frame-to-GPU time jumps by whole vsyncs (5, 13, 24, 35 ms at
90 Hz) with the GPU's state, not with the content: when the GPU is close
to the frame budget, the RenderThread waits for a free buffer and gfxinfo
counts that wait as its own time. A trace (atrace gfx: DrawFrames) gives
what the RenderThread really draws. With the translucent header, both
variants are GPU-bound on the Redmi Note 11; `--bare` drops it.

Environment: ADB (default ~/Android/Sdk/platform-tools/adb), ANDROID_SERIAL.
"""

import argparse
import json
import os
import re
import statistics
import subprocess
import sys
import time
from collections import defaultdict

ADB = os.environ.get("ADB", os.path.expanduser("~/Android/Sdk/platform-tools/adb"))
# labs/orbit-app's applicationId; its classes stay in com.rnjsispike, which
# labs/rn-jsi-spike (the widget) still uses as its own id.
PKG = "com.c9up.orbitlab"
CLASSES = "com.rnjsispike"
WIDGET_PKG = "com.rnjsispike"

# What each axis compares: name -> (activity, extras).
SCROLL = {
    "orbit": (".MainActivity", ["--es", "mode", "glass-plain"]),
    "native": (".NativeBaseline", ["--es", "screen", "list"]),
}
COUNTER = {
    "orbit": (".MainActivity", ["--es", "mode", "template"]),
    "native": (".NativeBaseline", ["--es", "screen", "counter"]),
}
ROWS = {
    "orbit": (".MainActivity", ["--es", "mode", "rows"]),
    "native": (".NativeBaseline", ["--es", "screen", "rows"]),
}
# `tap --screen`: the screens and the text of the button tapped.
TAPS = {"counter": (COUNTER, "+1"), "rows": (ROWS, "Remplacer")}
STARTUP = {**{f"{k}-counter": v for k, v in COUNTER.items()}, **{f"{k}-list": v for k, v in SCROLL.items()}}


class Stop(Exception):
    pass


def adb(*args: str, check: bool = False) -> str:
    serial = ["-s", os.environ["ANDROID_SERIAL"]] if os.environ.get("ANDROID_SERIAL") else []
    run = subprocess.run([ADB, *serial, *args], capture_output=True, text=True)
    if check and run.returncode != 0:
        raise Stop(f"adb {' '.join(args)}: {run.stderr.strip()}")
    return run.stdout


def shell(*args: str) -> str:
    return adb("shell", *args)


def focused() -> str:
    m = re.search(r"mCurrentFocus=Window\{\S+ \S+ ([^}]+)\}", shell("dumpsys", "window"))
    return m.group(1) if m else ""


def require_focus() -> None:
    """Every `input` goes to the app or nowhere."""
    now = focused()
    if not now.startswith(f"{PKG}/"):
        raise Stop(f"the app lost the focus ({now or 'nothing'}): stopped before sending input")


def require_awake() -> None:
    power = shell("dumpsys", "power")
    if "mWakefulness=Awake" not in power:
        raise Stop("the screen is off: turn it on and unlock the phone")
    if "mHoldingDisplaySuspendBlocker=true" not in power:
        print("warning: the display may be dozing", file=sys.stderr)


def tap(x: int, y: int) -> None:
    require_focus()
    shell("input", "tap", str(x), str(y))


def swipe(x: int, y1: int, y2: int, ms: int) -> None:
    require_focus()
    shell("input", "swipe", str(x), str(y1), str(x), str(y2), str(ms))


def wait_dex2oat() -> None:
    for _ in range(120):
        if not shell("pidof", "dex2oat64").strip() and not shell("pidof", "dex2oat").strip():
            return
        time.sleep(1)


def prepare(args) -> None:
    if not adb("get-state").strip() == "device":
        raise Stop("no phone (adb get-state)")
    require_awake()
    if not args.no_compile:
        app = WIDGET_PKG if args.axis == "widget" else PKG
        print(f"compiling {app} (speed)...", flush=True)
        shell("cmd", "package", "compile", "-m", "speed", "-f", app)
        wait_dex2oat()


def component(activity: str) -> str:
    """`am`'s component for an orbit-app activity (`.MainActivity`), as the system logs it."""
    return f"{PKG}/{CLASSES}{activity}" if activity.startswith(".") else f"{PKG}/{activity}"


def launch(activity: str, extras: list, wait: bool = False) -> str:
    cmd = ["am", "start", "-S", *(["-W"] if wait else []), "-n", component(activity), *extras]
    return shell(*cmd)


def screen_size() -> tuple:
    m = re.search(r"(\d+)x(\d+)", shell("wm", "size").splitlines()[-1])
    return int(m.group(1)), int(m.group(2))


def median(xs):
    return statistics.median(xs) if xs else float("nan")


# --- scroll -----------------------------------------------------------------


def framestats(out: str) -> list:
    """(total-to-GPU, UI, RenderThread, GPU) ms for each frame gfxinfo kept."""
    lines = out.splitlines()
    try:
        i = next(k for k, l in enumerate(lines) if l.startswith("Flags,"))
    except StopIteration:
        return []
    head = lines[i].rstrip(",").split(",")
    col = {n: j for j, n in enumerate(head)}
    rows = []
    for l in lines[i + 1:]:
        if "---PROFILEDATA---" in l:
            break
        v = l.rstrip(",").split(",")
        if len(v) < len(head) or v[0] != "0":
            continue
        v = list(map(int, v))
        g = lambda n: v[col[n]]
        gpu_done = g("GpuCompleted") if "GpuCompleted" in col else 0
        gpu = gpu_done - g("SwapBuffers") if gpu_done > 0 else 0
        done = max(g("FrameCompleted"), gpu_done)
        rows.append(((done - g("IntendedVsync")) / 1e6, (g("SyncQueued") - g("IntendedVsync")) / 1e6,
                     (g("SwapBuffers") - g("SyncStart")) / 1e6, gpu / 1e6))
    return rows


def scroll_run(name: str, swipes: int, hz: float) -> dict:
    activity, extras = SCROLL[name]
    launch(activity, extras)
    time.sleep(4)
    w, h = screen_size()
    # gfxinfo picks a process by name: the native twin runs in PKG:native.
    proc = PKG + (":native" if name == "native" else "")
    shell("dumpsys", "gfxinfo", proc, "reset")
    for _ in range(swipes):
        swipe(w // 2, int(h * 0.8), int(h * 0.3), 300)
        swipe(w // 2, int(h * 0.3), int(h * 0.8), 300)
    out = shell("dumpsys", "gfxinfo", proc, "framestats")
    rows = framestats(out)
    pct = lambda p: float(re.search(rf"{p}th percentile: (\d+)ms", out).group(1))
    return {
        "frames": int(re.search(r"Total frames rendered: (\d+)", out).group(1)),
        "total": median([r[0] for r in rows]),
        "ui": median([r[1] for r in rows]),
        "rt": median([r[2] for r in rows]),
        "gpu": median([r[3] for r in rows]),
        "over": sum(1 for r in rows if r[0] > 1000 / hz) * 100 / max(len(rows), 1),
        "jank": float(re.search(r"Janky frames: \d+ \(([\d.]+)%\)", out).group(1)),
        "p90": pct(90),
        "p99": pct(99),
    }


def scroll(args) -> None:
    keys = ["frames", "total", "ui", "rt", "gpu", "over", "jank", "p90", "p99"]
    legend = "frames | median ms: frame-to-GPU UI RT GPU | % over a vsync (last 120) | jank % | p90 p99 ms"
    results = defaultdict(list)
    if args.bare:
        SCROLL["orbit"] = (".MainActivity", ["--es", "mode", "list-bare"])
        SCROLL["native"] = (".NativeBaseline", ["--es", "screen", "list", "--es", "drop", "header"])
    if args.native_extras:
        SCROLL["native"] = (SCROLL["native"][0], SCROLL["native"][1] + args.native_extras.split())
    if args.mode:
        SCROLL["orbit"] = (".MainActivity", ["--es", "mode", args.mode])
    if args.cards:
        for name in SCROLL:
            SCROLL[name] = (SCROLL[name][0], SCROLL[name][1] + ["--ei", "cards", str(args.cards)])
    for r in range(args.runs):
        for name in SCROLL:
            res = scroll_run(name, args.swipes, args.hz)
            results[name].append(res)
            print(f"run {r + 1} {name:7}", " ".join(f"{res[k]:.2f}" for k in keys), flush=True)
    print(legend)
    for name, rs in results.items():
        print(f"MEDIAN {name:7}", " ".join(f"{median([x[k] for x in rs]):.2f}" for k in keys))


# --- startup ----------------------------------------------------------------


def device_epoch() -> float:
    return float(shell("date", "+%s.%N").strip() or 0)


def fully_drawn(activity: str, since: float) -> float:
    """ms from the launch to reportFullyDrawn, from logcat."""
    for _ in range(40):
        log = adb("logcat", "-d", "-v", "epoch", "-s", "ActivityTaskManager:I")
        for line in reversed(log.splitlines()):
            m = re.match(r"\s*([\d.]+).*Fully drawn " + re.escape(component(activity)) + r": \+(?:(\d+)s)?(\d+)ms", line)
            if m and float(m.group(1)) >= since:
                return int(m.group(2) or 0) * 1000 + int(m.group(3))
        time.sleep(0.25)
    return float("nan")


def startup(args) -> None:
    results = defaultdict(lambda: defaultdict(list))
    for r in range(args.runs):
        for name, (activity, extras) in STARTUP.items():
            shell("am", "force-stop", PKG)
            time.sleep(1.5)
            since = device_epoch()
            out = launch(activity, extras, wait=True)
            total = re.search(r"TotalTime: (\d+)", out)
            first = float(total.group(1)) if total else float("nan")
            drawn = fully_drawn(activity, since)
            results[name]["first"].append(first)
            results[name]["drawn"].append(drawn)
            print(f"run {r + 1} {name:14} first frame {first:.0f} ms, content drawn {drawn:.0f} ms", flush=True)
            time.sleep(1)
    print("ms from `am start` (process killed): first frame (TotalTime) | first frame with content (reportFullyDrawn)")
    for name, rs in results.items():
        print(f"MEDIAN {name:14} {median(rs['first']):.0f} {median(rs['drawn']):.0f}")


# --- tap --------------------------------------------------------------------


def find_text(text: str) -> tuple:
    """Center of the first node whose text or description is `text` (uiautomator)."""
    shell("uiautomator", "dump", "/data/local/tmp/orbit-perf-ui.xml")
    xml = shell("cat", "/data/local/tmp/orbit-perf-ui.xml")
    shell("rm", "-f", "/data/local/tmp/orbit-perf-ui.xml")
    for m in re.finditer(r"<node [^>]*>", xml):
        node = m.group(0)
        t = re.search(r' text="([^"]*)"', node)
        d = re.search(r' content-desc="([^"]*)"', node)
        if text in ((t.group(1) if t else ""), (d.group(1) if d else "")):
            b = list(map(int, re.findall(r"\d+", re.search(r'bounds="([^"]+)"', node).group(1))))
            return (b[0] + b[2]) // 2, (b[1] + b[3]) // 2
    raise Stop(f"no '{text}' on screen (uiautomator)")


MARK = re.compile(r"^\s*(.+)-(\d+)\s+\(\s*(\d+|-+)\)\s+\[\d+\]\s+\S+\s+([\d.]+): tracing_mark_write: ([BEC])\|(\d+)(?:\|(.*))?$")
MARK_NO_TGID = re.compile(r"^\s*(.+)-(\d+)\s+\[\d+\]\s+\S+\s+([\d.]+): tracing_mark_write: ([BEC])\|(\d+)(?:\|(.*))?$")


def slices(trace: str, pid: int):
    """Slices and counters of one process: [(thread name, tid, name, start, end)], {name: [(t, value)]}."""
    stacks = defaultdict(list)
    out = []
    counters = defaultdict(list)
    for line in trace.splitlines():
        m = MARK.match(line)
        if m:
            comm, tid, _, ts, kind, p, rest = m.groups()
        else:
            m = MARK_NO_TGID.match(line)
            if not m:
                continue
            comm, tid, ts, kind, p, rest = m.groups()
        if int(p) != pid:
            continue
        tid, ts = int(tid), float(ts)
        if kind == "B":
            stacks[tid].append((rest or "", ts, comm))
        elif kind == "E":
            if stacks[tid]:
                name, start, c = stacks[tid].pop()
                out.append((c.strip(), tid, name, start, ts))
        elif kind == "C" and rest:
            name, _, value = rest.partition("|")
            counters[name].append((ts, float(value.split("|")[0])))
    out.sort(key=lambda s: s[3])
    return out, counters


def tap_latencies(trace: str, pid: int, anchor: str) -> list:
    """For each tap: the stages from the UP's delivery to the end of the frame showing the change."""
    s, counters = slices(trace, pid)
    main = [x for x in s if x[1] == pid]
    inputs = [x for x in main if x[2].startswith("deliverInputEvent")]
    frames = [x for x in main if x[2].startswith("Choreographer#doFrame")]
    queues = [x for x in s if x[0] == "RenderThread" and x[2].startswith("queueBuffer")]
    anchors = [x for x in s if x[2] == anchor]
    # Taps: a DOWN and an UP a few ms apart; the UP is the later one.
    taps = []
    for x in inputs:
        if taps and x[3] - taps[-1][-1][3] < 0.15:
            taps[-1].append(x)
        else:
            taps.append([x])
    found = []
    for k, group in enumerate(taps):
        up = group[-1]
        until = taps[k + 1][0][3] if k + 1 < len(taps) else up[3] + 1.5
        hits = [a for a in anchors if up[3] <= a[3] < until]
        if not hits:
            continue
        change = hits[-1]
        frame = next((f for f in frames if f[3] >= change[4]), None)
        if not frame:
            continue
        queue = next((q for q in queues if q[3] >= frame[4]), None)
        if not queue:
            continue
        stages = {"total": (queue[4] - up[3]) * 1e3, "applies": len(hits)}
        if anchor == "orbit.apply":
            event = next((e for e in s if e[2] == "orbit.event" and up[3] <= e[3] <= up[4]), None)
            commit = next((c for c in reversed(s) if c[2] == "orbit.commit" and c[4] <= change[3] and c[3] >= up[3]), None)
            if event and commit:
                stages.update({
                    "touch": (event[3] - up[3]) * 1e3,
                    "js": (commit[3] - event[4]) * 1e3,
                    "commit": (commit[4] - commit[3]) * 1e3,
                    "hop": (change[3] - commit[4]) * 1e3,
                    "apply": (change[4] - change[3]) * 1e3,
                    "frame": (queue[4] - change[4]) * 1e3,
                })
                measures = [m for m in s if m[2] == "orbit.measure" and commit[3] <= m[3] <= commit[4]]
                stages["measures"] = len(measures)
                stages["measure"] = sum(m[4] - m[3] for m in measures) * 1e3
                for c in ("parseUs", "layoutUs", "diffUs"):
                    vals = [v for t, v in counters.get(f"orbit.{c}", []) if commit[3] <= t <= commit[4] + 0.001]
                    if vals:
                        stages[c] = vals[-1] / 1e3
        else:
            stages.update({"touch": (change[3] - up[3]) * 1e3, "apply": (change[4] - change[3]) * 1e3,
                           "frame": (queue[4] - change[4]) * 1e3})
        found.append(stages)
    return found


def pid_of(process: str) -> int:
    for _ in range(20):
        out = shell("pidof", process).split()
        if out:
            return int(out[0])
        time.sleep(0.25)
    raise Stop(f"{process} is not running")


def tap_run(screens: dict, name: str, taps: int, at: tuple) -> list:
    activity, extras = screens[name]
    launch(activity, extras)
    time.sleep(4)
    require_focus()
    x, y = at
    pid = pid_of(PKG + (":native" if name == "native" else ""))
    shell("atrace", "--async_start", "-b", "16384", "-a", PKG + "*", "gfx", "view", "input")
    try:
        time.sleep(0.5)
        for _ in range(taps):
            tap(x, y)
            time.sleep(0.8)
    finally:
        trace = adb("exec-out", "atrace", "--async_stop")
    return tap_latencies(trace, pid, "orbit.apply" if name == "orbit" else "native.click")


def tap_cmd(args) -> None:
    keys = ["total", "touch", "js", "commit", "parseUs", "layoutUs", "measure", "measures", "diffUs", "hop", "apply", "frame"]
    results = defaultdict(list)
    # orbit's texts are not in the accessibility tree (uiautomator sees no
    # "+1"): the button is found in the native twin, laid out the same.
    screens, button = TAPS[args.screen]
    launch(*screens["native"])
    time.sleep(3)
    at = find_text(button)
    print(f"{button} at {at[0]},{at[1]} px", flush=True)
    for r in range(args.runs):
        for name in screens:
            got = tap_run(screens, name, args.taps, at)
            results[name].extend(got)
            print(f"run {r + 1} {name:7} {len(got)}/{args.taps} taps, median total {median([g['total'] for g in got]):.1f} ms", flush=True)
    print(f"ms, median over taps ({args.screen}): from the UP's delivery to the end of the frame showing the change")
    print("  touch: UP delivered -> event sent to JS (orbit) / onClick (native); js: -> orbit.commit;")
    print("  commit: orbit-host (parse, layout, diff); measure: the part of layout spent in the platform's text")
    print("  measuring (measures: how many texts); hop: -> UI thread; apply: the views; frame: -> queueBuffer done")
    for name, rs in results.items():
        cells = [f"{k} {median([g[k] for g in rs if k in g]):.2f}" for k in keys if any(k in g for g in rs)]
        print(f"MEDIAN {name:7} n={len(rs)} " + " | ".join(cells))


# --- widget -----------------------------------------------------------------


def nanmedian(xs: list) -> float:
    xs = [x for x in xs if x == x]
    return median(xs) if xs else float("nan")


def widget(args) -> None:
    """labs/rn-jsi-spike's bench (widget id -1, nothing placed on the home screen)."""
    if not shell("pm", "path", WIDGET_PKG).strip():
        raise Stop(f"{WIDGET_PKG} is not installed")
    adb("reverse", "tcp:3334", "tcp:3334")
    action = ["am", "broadcast", "-a", "com.rnjsispike.WIDGET_REFRESH", "-n", f"{WIDGET_PKG}/.widget.OrbitWidgetProvider",
              "--ez", "bench", "true", "--es", "theme", "auto"]
    if args.prefetch:
        action += ["--ez", "prefetch", "true" if args.prefetch == "on" else "false"]
    if args.early:
        action += ["--ez", "early", "true" if args.early == "on" else "false"]

    def one(reason: str) -> dict:
        since = device_epoch()
        shell(*action, "--es", "reason", reason)
        for _ in range(60):
            for line in reversed(adb("logcat", "-d", "-v", "epoch", "-s", "OrbitWidget:I").splitlines()):
                m = re.match(r"\s*([\d.]+).*WIDGET_DRAWN (\{.*\})", line)
                if m and float(m.group(1)) >= since:
                    return json.loads(m.group(2))
            time.sleep(0.5)
        raise Stop("no WIDGET_DRAWN in logcat")

    def row(d: dict) -> dict:
        js = d.get("js", {})
        if js.get("version") == "offline":
            sys.exit("stopped: the widget drew its offline page (is widget-server.mjs running, with adb reverse?)")
        marks = d.get("marks", {})
        nan = float("nan")
        return {"total": d["totalMs"], "process": d.get("processMs", nan), "host": marks.get("host", nan),
                "task": marks.get("task", nan), "fetch": js.get("fetchMs", nan),
                "kotlinFetch": d.get("kotlinFetchMs", nan), "tries": marks.get("fetchTries", nan), "layout": js.get("layoutMs", nan),
                "draw": d["drawMs"], "remoteViews": d["remoteViewsMs"]}

    cold = []
    for r in range(args.cold):
        shell("am", "force-stop", WIDGET_PKG)
        time.sleep(1.5)
        cold.append(row(one("bench-cold")))
        print(f"cold {r + 1}", json.dumps(cold[-1]), flush=True)
    warm = []
    for r in range(args.runs):
        warm.append(row(one("bench-warm")))
        time.sleep(0.5)
    print("ms, median: total (update() -> RemoteViews ready) | process (fork -> update(), cold only) | host ready"
          " and task started (since update()) | the task's wait for the page object | Kotlin's fetch (prefetch on)"
          " | first variant's layout | sd.rs drawing | RemoteViews")
    for label, rs in (("cold", cold), ("warm", warm)):
        print(f"MEDIAN {label} n={len(rs)} " + " | ".join(f"{k} {nanmedian([x[k] for x in rs]):.1f}" for k in rs[0]))


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("axis", choices=["scroll", "startup", "tap", "widget"])
    p.add_argument("--runs", type=int, help="alternated runs per variant (widget: warm updates)")
    p.add_argument("--swipes", type=int, default=6, help="scroll: down-and-up swipes per run")
    p.add_argument("--hz", type=float, default=90, help="scroll: the display's refresh rate")
    p.add_argument("--taps", type=int, default=10, help="tap: taps per run")
    p.add_argument("--screen", choices=list(TAPS), default="counter",
                   help="tap: the counter (+1, a small update) or 100 rows replaced at once (a large one)")
    p.add_argument("--cold", type=int, default=3, help="widget: cold updates")
    p.add_argument("--bare", action="store_true",
                   help="scroll: the list without its translucent header, which makes both variants GPU-bound")
    p.add_argument("--prefetch", choices=["on", "off"],
                   help="widget: fetch the page object from Kotlin while React starts (rn-jsi-spike's default: on)")
    p.add_argument("--early", choices=["on", "off"],
                   help="widget: start React before loading the fonts, both at once (rn-jsi-spike's default: on)")
    p.add_argument("--cards", type=int, help="scroll: cards in both lists (default 40)")
    p.add_argument("--mode", help="scroll: the orbit mode measured (default glass-plain), e.g. glass")
    p.add_argument("--native-extras", help="extras added to the native twin's intent, e.g. '--es drop header'")
    p.add_argument("--no-compile", action="store_true", help="skip `cmd package compile -m speed`")
    args = p.parse_args()
    args.runs = args.runs or {"scroll": 3, "startup": 5, "tap": 3, "widget": 15}[args.axis]
    try:
        prepare(args)
        {"scroll": scroll, "startup": startup, "tap": tap_cmd, "widget": widget}[args.axis](args)
    except Stop as e:
        print(f"stopped: {e}", file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
