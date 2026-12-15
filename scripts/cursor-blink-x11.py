#!/usr/bin/env python3
"""Cursor blink on a private Rex server, Xvfb and openbox: phases, the reset on typing, a
steady unfocused window and the idle CPU cost at Off and at Normal.

Requires rex, Xvfb, openbox, xdotool, xmessage, ImageMagick and Pillow. REX_BIN names an
already-built client (default target/release/rex-rune). Nothing here touches a personal
server, display or settings file: everything lives in one folder under TMPDIR.
`--seconds N` sets how long each CPU sample runs (default 30).
"""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
from PIL import Image

ROOT = Path(__file__).resolve().parents[1]
BINARY = os.environ.get("REX_BIN", str(ROOT / "target/release/rex-rune"))
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--seconds", type=float, default=30)
args = parser.parse_args()
for tool in ("rex", "Xvfb", "openbox", "xdotool", "xmessage", "import"):
    assert shutil.which(tool), f"{tool} required"
work = Path(tempfile.mkdtemp(prefix="rex-cursor-blink-")).resolve()
for name in ("home", "config", "state", "runtime", "cache", "data", "captures"):
    (work / name).mkdir(mode=0o700)
for name in list(os.environ):
    if name.startswith(("REX_", "HERDR_")) or name in ("DISPLAY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS"):
        del os.environ[name]
os.environ.update(HOME=str(work / "home"), XDG_CONFIG_HOME=str(work / "config"),
                  XDG_STATE_HOME=str(work / "state"), XDG_RUNTIME_DIR=str(work / "runtime"),
                  XDG_CACHE_HOME=str(work / "cache"), XDG_DATA_HOME=str(work / "data"), REX_BIN=BINARY,
                  REX_CAPTURE_OUT=str(work / "captures"), REX_SERVER="unix://" + str(work / "rex.sock"))
spec = importlib.util.spec_from_file_location("accept", ROOT / "scripts/rune-acceptance-x11.py")
accept = importlib.util.module_from_spec(spec)
spec.loader.exec_module(accept)
TICKS = os.sysconf("SC_CLK_TCK")
# Where the cursor rests after the fixture's five-character prompt.
COLUMN = 5


def wait(predicate, description, timeout=15):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if predicate():
            return
        time.sleep(.05)
    raise AssertionError(description)


def cpu_seconds(pid):
    """User and system time the process and its threads have used."""
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    return (int(fields[11]) + int(fields[12])) / TICKS


def cursor_drawn(desk, window, column):
    """Whether the cell at `column` of the first row holds anything but the background: a
    filled cursor, or the outline of a hollow one."""
    shot = work / "captures" / "cell.png"
    subprocess.run(["import", "-window", window, str(shot)], env=desk.env, check=True)
    picture = Image.open(shot).convert("RGB")
    left, top = accept.cell_point(column, 0, 0, 0)
    right, bottom = accept.cell_point(column + 1, 1, 0, 0)
    ground = picture.getpixel(accept.cell_point(column + 4, 0))
    cell = picture.crop((left, top, right, bottom))
    return any(colour != ground for _, colour in cell.getcolors(cell.width * cell.height))


def phases(desk, window, column, seconds):
    """The cursor cell sampled for `seconds`: [(drawn, how long it stayed so)]."""
    runs, end = [], time.monotonic() + seconds
    while time.monotonic() < end:
        at, drawn = time.monotonic(), cursor_drawn(desk, window, column)
        if runs and runs[-1][0] == drawn:
            runs[-1][2] = at
        else:
            runs.append([drawn, at, at])
    return [(drawn, round(last - first, 2)) for drawn, first, last in runs]


server = subprocess.Popen(["rex", "server", "run", "--listen", os.environ["REX_SERVER"],
                           "--restore=false", "--config", "/dev/null", "--state-dir", str(work / "server")],
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
desk = other = None
failed = []
try:
    print("Artifacts:", work, flush=True)
    wait(lambda: (work / "rex.sock").exists(), "server did not start")
    sid, block = accept.session("Private cursor blink")
    desk = accept.Desktop()
    other = subprocess.Popen(["xmessage", "-title", "rex-blink-focus-target", "-geometry", "200x100+1200+800",
                              "private focus target"], env=desk.env,
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    other_window = desk.x("search", "--sync", "--name", "^rex-blink-focus-target$")
    size = lambda: accept.api("com.superlogical.terminal.size", session_id=sid, block_id=block)
    cost = {}
    for speed in ("off", "normal", "slow"):
        config = accept.pin_layout(work / f"workspace-{speed}.json", sidebar_open=False,
                                   font_family="IBM Plex Mono", terminal={"cursor_blink": speed})
        log = (work / f"client-{speed}.log").open("w")
        app, window = desk.launch(sid, config, size="1024x700", log=log)
        if speed == "off":
            # A prompt at a known cell that echoes what is typed: the cursor is at column 5.
            accept.api("block.event", session_id=sid, block_id=block,
                       event={"type": "paste", "payload": {"text": "clear; printf 'rex> '; read line"}})
            desk.key("Return")
            wait(lambda: accept.terminal_text(sid, block).lstrip().startswith("rex>"), "no prompt")
        time.sleep(3)
        initial = size()
        if speed != "slow":
            # Idle: a focused window, one pane at a prompt, nothing typed and no pointer motion.
            before = cpu_seconds(app.pid)
            time.sleep(args.seconds)
            cost[speed] = (cpu_seconds(app.pid) - before) / args.seconds * 100
            print(f"CPU blink={speed}: {cost[speed]:.2f}% of one core over {args.seconds:.0f} s idle", flush=True)
        seen = phases(desk, window, COLUMN, 4.5)
        print(f"phases blink={speed}: {seen}", flush=True)
        if speed == "off":
            ok = seen == [(True, seen[0][1])]
        else:
            # Whole phases only: the first and last runs are cut by the sampling window.
            half = {"normal": .6, "slow": .8}[speed]
            whole = seen[1:-1]
            ok = len(whole) >= 2 and all(abs(length - half) < .3 for _, length in whole) \
                and all(a[0] != b[0] for a, b in zip(seen, seen[1:]))
        if not ok:
            failed.append(f"phases at {speed}: {seen}")
        if speed == "slow":
            # Typing draws the cursor at once and holds it for half a cycle.
            wait(lambda: not cursor_drawn(desk, window, COLUMN), "no off phase", timeout=4)
            desk.x("key", "x")
            # The echo moves the cursor one cell on.
            time.sleep(.15)
            drawn_after = [cursor_drawn(desk, window, COLUMN + 1) for _ in range(3)]
            desk.x("key", "BackSpace")
            if not all(drawn_after):
                failed.append(f"typing did not draw the cursor: {drawn_after}")
            print(f"typing in the off phase draws the cursor: {drawn_after}", flush=True)
            # An unfocused window shows a steady hollow block and uses no blink timer.
            desk.x("windowfocus", other_window)
            time.sleep(.5)
            unfocused = phases(desk, window, COLUMN, 2.5)
            before = cpu_seconds(app.pid)
            time.sleep(min(args.seconds, 10))
            idle = (cpu_seconds(app.pid) - before) / min(args.seconds, 10) * 100
            print(f"unfocused blink={speed}: phases {unfocused}, CPU {idle:.2f}%", flush=True)
            if [drawn for drawn, _ in unfocused] != [True]:
                failed.append(f"an unfocused window blinked: {unfocused}")
            desk.x("windowfocus", window)
            time.sleep(.5)
        now = size()
        for key in ("columns", "rows", "owner"):
            if now[key] != initial[key]:
                failed.append(f"{speed}: {key} changed from {initial[key]} to {now[key]}")
        accept.stop_owned(app)
        desk.apps.remove(app)
    print(json.dumps({"cpu_percent": cost, "failed": failed}), flush=True)
    assert not failed, failed
    print("PASS cursor blink: steady at Off, phases at Normal and Slow, reset on typing, steady unfocused, "
          "no size or owner change", flush=True)
finally:
    for process in (other, server):
        if process is not None and process.poll() is None:
            process.terminate()
            process.wait(timeout=5)
    if desk is not None:
        desk.close()
    if failed or os.environ.get("REX_KEEP_ARTIFACTS"):
        print("Kept:", work, flush=True)
    else:
        shutil.rmtree(work, ignore_errors=True)
