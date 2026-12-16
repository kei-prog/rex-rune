#!/usr/bin/env python3
"""Check Background opacity (#392) on private desktops, by pixel.

Each leg starts its own Rex server on a scratch socket, a desktop nobody else uses with a
magenta backdrop, and the built client with `interface.background_opacity` at 0.5, then reads
an empty stretch of the terminal's background from a screenshot of the whole desktop:

- x11: Xvfb and Openbox, with no compositing manager. Nothing behind the window can show, so
  the background must be the opaque ground, neither darkened nor magenta.
- x11-composited: Xvfb and xfwm4 with its compositor on. The background is half ground, half
  magenta.
- sway: headless sway, the window floating over a magenta window: half and half again.

The fixture (private server, HOME, XDG and runtime folders under TMPDIR, removed at the end)
is window-corners-private.py's. Requires what that script's legs require. `--only LEG` runs
one leg and `--captures DIR` keeps the screenshots. REX_BIN names the client (default
target/release/rex-rune). Nothing reaches the person's desktop, server or settings.
"""
import argparse
import importlib.util
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
from PIL import Image

SCRIPTS = Path(__file__).resolve().parent
if str(SCRIPTS) not in sys.path:
    sys.path.insert(0, str(SCRIPTS))
from private_xvfb import start_xvfb

_spec = importlib.util.spec_from_file_location("window_corners", SCRIPTS / "window-corners-private.py")
corners = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(corners)
Fixture, GROUND, wait, near = corners.Fixture, corners.GROUND, corners.wait, corners.near

OPACITY = 0.5
MAGENTA = (255, 0, 255)


def configure(fixture):
    fixture.config.write_text(json.dumps({
        "hosts": [{"label": "private", "endpoint": fixture.endpoint}],
        "interface": {"background_opacity": OPACITY}}))


def background(shot, rect):
    """An empty stretch of the terminal's background: low in the window, past its middle."""
    x, y, w, h = rect
    return Image.open(shot).convert("RGB").getpixel((x + int(w * 0.6), y + h - 40))


def judge(name, shot, rect, see_through):
    seen = background(shot, rect)
    if see_through:
        want = tuple(round(g * OPACITY + m * (1 - OPACITY)) for g, m in zip(GROUND, MAGENTA))
    else:
        want = GROUND
    ok = near(seen, want, 10)
    print(f"{'PASS' if ok else 'FAIL'} {name}: background {seen}, expected {want}", flush=True)
    return ok


def x11(work, captures, composited):
    name = "x11-composited" if composited else "x11"
    with Fixture(work) as fixture:
        configure(fixture)
        env = fixture.env
        server, display = start_xvfb("1600x1000x24", env=dict(env), stdout=subprocess.DEVNULL,
                                     stderr=subprocess.DEVNULL)
        fixture.processes.append(server)
        env["DISPLAY"] = display
        manager = ["dbus-run-session", "--", "xfwm4", "--compositor=on"] if composited else ["openbox"]
        fixture.spawn(manager, "wm", {"GIO_USE_VFS": "local", "GTK_A11Y": "none"})
        time.sleep(3.0 if composited else 1.5)
        subprocess.run(["xsetroot", "-solid", "#ff00ff"], env=env, check=True)
        if composited:
            fixture.spawn(["xmessage", "-buttons", "", "-bg", "#ff00ff", "-fg", "#ff00ff",
                           "-geometry", "1300x800+40+40", "desktop"], "backdrop")
            time.sleep(1.0)

        def x(*args):
            return subprocess.check_output(["xdotool", *map(str, args)], env=env, text=True, timeout=15).strip()

        client = fixture.client()
        window = None

        def found():
            nonlocal window
            ids = subprocess.run(["xdotool", "search", "--onlyvisible", "--pid", str(client.pid)], env=env,
                                 capture_output=True, text=True).stdout.split()
            window = ids[0] if ids else None
            return window is not None

        wait(found, lambda: (work / "client.log").read_text(errors="replace")[-2000:], 30)
        x("windowmove", window, 120, 120)
        x("windowraise", window)
        x("windowfocus", window)
        time.sleep(2.5)
        g = dict(l.split("=") for l in x("getwindowgeometry", "--shell", window).splitlines() if "=" in l)
        rect = int(g["X"]), int(g["Y"]), int(g["WIDTH"]), int(g["HEIGHT"])
        x("mousemove", 1500, 950)
        time.sleep(0.5)
        shot = (captures or work) / f"opacity-{name}.png"
        subprocess.run(["import", "-window", "root", str(shot)], env=env, check=True)
        opaque = "transparency unavailable" in (work / "client.log").read_text(errors="replace")
        if opaque:
            print(f"NOTE {name}: this GPU driver has no transparent X11 surface", flush=True)
        result = judge(name, shot, rect, composited and not opaque)
        assert client.poll() is None, "the client ended"
    return [result]


def sway(work, captures):
    with Fixture(work) as fixture:
        configure(fixture)
        env = fixture.env
        extra = {"WLR_BACKENDS": "headless", "WLR_LIBINPUT_NO_DEVICES": "1", "WLR_RENDERER": "pixman"}
        (work / "sway.conf").write_text("output HEADLESS-1 resolution 1280x800\ndefault_border none\n")
        fixture.spawn(["sway", "-c", str(work / "sway.conf")], "sway", extra)
        sockets = lambda: [p.name for p in fixture.runtime.iterdir()
                           if p.name.startswith("wayland-") and not p.name.endswith(".lock")]
        wait(sockets, "headless sway did not start")
        env["WAYLAND_DISPLAY"] = sockets()[0]
        client = fixture.client()
        ipc = lambda: [p for p in fixture.runtime.iterdir() if p.name.startswith("sway-ipc.")]
        wait(ipc, "sway has no IPC socket")
        env["SWAYSOCK"] = str(ipc()[0])

        def msg(*command):
            return subprocess.check_output(["swaymsg", *command], env=env, text=True, timeout=10)

        def window():
            def find(node):
                if node.get("pid") == client.pid:
                    return node
                for child in node.get("nodes", []) + node.get("floating_nodes", []):
                    hit = find(child)
                    if hit:
                        return hit
            return find(json.loads(msg("-t", "get_tree")))

        wait(window, lambda: (work / "client.log").read_text(errors="replace")[-2000:], 30)
        msg("floating", "enable")
        fixture.spawn(["foot", "-o", "colors-dark.background=ff00ff", "-o", "colors-dark.foreground=ff00ff",
                       "sh", "-c", "sleep 600"], "backdrop")
        wait(lambda: msg("-t", "get_tree").count('"app_id": "foot"'), "the backdrop did not open")
        msg(f"[pid={client.pid}]", "focus")
        msg("resize", "set", "900", "600")
        msg("move", "position", "40", "30")
        time.sleep(2.0)
        shot = (captures or work) / "opacity-sway.png"
        subprocess.run(["grim", str(shot)], env=env, check=True)
        r = window()["rect"]
        result = judge("sway floating", shot, (r["x"], r["y"], r["width"], r["height"]), True)
        assert client.poll() is None, "the client ended"
    return [result]


LEGS = {
    "x11": (lambda w, c: x11(w, c, False), ["Xvfb", "openbox", "xdotool", "xsetroot", "import"]),
    "x11-composited": (lambda w, c: x11(w, c, True),
                       ["Xvfb", "xfwm4", "dbus-run-session", "xmessage", "xdotool", "xsetroot", "import"]),
    "sway": (sway, ["sway", "swaymsg", "grim", "foot"]),
}


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--only", choices=LEGS)
    parser.add_argument("--captures", type=Path)
    args = parser.parse_args()
    if args.captures:
        args.captures.mkdir(parents=True, exist_ok=True)
    assert shutil.which("rex"), "rex required"
    results = []
    for name, (leg, tools) in LEGS.items():
        if args.only not in (None, name):
            continue
        missing = [tool for tool in tools if not shutil.which(tool)]
        if missing:
            print(f"SKIP {name}: {', '.join(missing)} not installed", flush=True)
            continue
        with tempfile.TemporaryDirectory(prefix=f"rex-opacity-{name}-") as directory:
            results += leg(Path(directory).resolve(), args.captures)
    assert results and all(results), "a background opacity check failed"
    print("PASS")
