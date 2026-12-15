#!/usr/bin/env python3
"""Check Rounded window corners (#368) on private desktops, by pixel.

Each leg starts its own Rex server on a scratch socket, a desktop nobody else uses and the
built client with `interface.rounded_window_corners` on, then reads the window's four corners
from a screenshot of the whole desktop:

- x11: Xvfb and Openbox, with no compositing manager. Corners cannot be transparent there,
  so they must be square, in the window's own colour, with nothing black or stray.
- x11-composited: Xvfb and xfwm4 with its compositor on. Corners show the desktop behind
  them; a double click on the toolbar maximizes the window, which squares them, and a second
  restores it, which rounds them again.
- sway: headless sway. A tiled window is square. The same window floated over a magenta
  window is rounded at scale 1, 1.25 and 1.5, and square again in full screen.
- labwc: headless labwc, a stacking compositor. The window is rounded over a magenta one.

Requires rex, a built client, ImageMagick and Pillow, and per leg: Xvfb, openbox, xdotool and
xsetroot; xfwm4, dbus-run-session and xmessage; sway, swaymsg, grim and foot; labwc, grim and foot. A leg whose desktop is not installed is
reported as skipped. `--only LEG` runs one leg and `--captures DIR` keeps the screenshots.
REX_BIN names the client (default target/release/rex-rune). Nothing reaches the person's
desktop, server or settings: every process gets its own HOME, XDG and runtime directories
under TMPDIR, and the folder is removed at the end.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
from PIL import Image, ImageChops

SCRIPTS = Path(__file__).resolve().parent
if str(SCRIPTS) not in sys.path:
    sys.path.insert(0, str(SCRIPTS))
from private_xvfb import start_xvfb

ROOT = SCRIPTS.parent
BINARY = os.environ.get("REX_BIN", str(ROOT / "target/release/rex-rune"))
# Midnight's ground, the default palette's window colour.
GROUND = (0, 21, 40)


def wait(predicate, message, seconds=15):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if predicate():
            return
        time.sleep(0.05)
    raise AssertionError(message() if callable(message) else message)


class Fixture:
    """A private Rex server, its session and whatever else a leg starts, stopped on exit."""

    def __init__(self, work):
        self.work, self.processes, self.logs = work, [], []
        self.env = {k: v for k, v in os.environ.items()
                    if k in ("PATH", "LANG", "LC_ALL", "TMPDIR", "USER", "LOGNAME", "SHELL", "TERM",
                             "VK_DRIVER_FILES")}

    def __enter__(self):
        try:
            for name, folder in [("HOME", "home"), ("XDG_CONFIG_HOME", "config"), ("XDG_STATE_HOME", "state"),
                                 ("XDG_CACHE_HOME", "cache"), ("XDG_DATA_HOME", "data"),
                                 ("XDG_RUNTIME_DIR", "runtime")]:
                (self.work / folder).mkdir(mode=0o700)
                self.env[name] = str(self.work / folder)
            self.runtime = self.work / "runtime"
            self.env.update(REX_RUNE_NO_UPDATE_CHECK="1", NO_AT_BRIDGE="1")
            socket = self.work / "rex.sock"
            self.endpoint = f"unix://{socket}"
            self.spawn(["rex", "server", "run", "--listen", self.endpoint, "--restore=false",
                        "--config", "/dev/null", "--state-dir", str(self.work / "server")], "server")
            wait(socket.exists, "private Rex server did not start")
            self.session = json.loads(subprocess.check_output(
                ["rex", "--autostart=false", "--server", self.endpoint, "api", "call", "session.create",
                 json.dumps({"label": "corners", "initial_windows": [{"window_label": "shell", "layout": {
                     "block": {"flavor": "com.superlogical.terminal.shell"}}}]})],
                env=self.env, text=True, timeout=15))["session_id"]
            self.config = self.work / "workspace.json"
            self.config.write_text(json.dumps({
                "hosts": [{"label": "private", "endpoint": self.endpoint}],
                "interface": {"rounded_window_corners": True}}))
        except BaseException:
            self.close()
            raise
        return self

    def __exit__(self, *_):
        self.close()

    def spawn(self, args, name, extra=None):
        log = (self.work / f"{name}.log").open("w")
        self.logs.append(log)
        process = subprocess.Popen(args, env=dict(self.env, **(extra or {})), stdout=log, stderr=subprocess.STDOUT)
        self.processes.append(process)
        return process

    def client(self, size="900x600"):
        return self.spawn([BINARY, "--session", self.session, "--config", str(self.config),
                           "--window-size", size], "client")

    def close(self):
        for process in reversed(self.processes):
            if process.poll() is None:
                process.terminate()
        for process in reversed(self.processes):
            try:
                process.wait(timeout=8)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
        for log in self.logs:
            log.close()


def corners(shot, rect):
    """What a screenshot shows at the window's four corners: (the corner pixels, a pixel 14
    device pixels in from each, diagonally)."""
    picture = Image.open(shot).convert("RGB")
    x, y, w, h = rect
    ends = [(x, y), (x + w - 1, y), (x, y + h - 1), (x + w - 1, y + h - 1)]
    inner = [(x + 14, y + 14), (x + w - 15, y + 14), (x + 14, y + h - 15), (x + w - 15, y + h - 15)]
    return [picture.getpixel(p) for p in ends], [picture.getpixel(p) for p in inner]


def near(a, b, slack=6):
    return all(abs(p - q) <= slack for p, q in zip(a, b))


def judge(name, shot, rect, rounded, desktop):
    """A rounded window shows the desktop at each corner; a square one its own colour. Either
    way nothing else, such as black, is drawn there."""
    ends, inner = corners(shot, rect)
    if rounded:
        ok = all(near(end, desktop) for end in ends) and not any(near(i, desktop) for i in inner)
    else:
        ok = all(near(end, i) for end, i in zip(ends, inner))
    print(f"{'PASS' if ok else 'FAIL'} {name}: {'rounded' if rounded else 'square'} expected; corners {ends}, "
          f"inside {inner}, desktop {desktop}", flush=True)
    return ok


def x11(work, captures, composited):
    name = "x11-composited" if composited else "x11"
    results = []
    with Fixture(work) as fixture:
        env = fixture.env
        server, display = start_xvfb("1600x1000x24", env=dict(env), stdout=subprocess.DEVNULL,
                                     stderr=subprocess.DEVNULL)
        fixture.processes.append(server)
        env["DISPLAY"] = display
        # xfwm4 reads its settings from xfconf, which needs a session bus: a private one.
        manager = ["dbus-run-session", "--", "xfwm4", "--compositor=on"] if composited else ["openbox"]
        fixture.spawn(manager, "wm", {"GIO_USE_VFS": "local", "GTK_A11Y": "none"})
        time.sleep(3.0 if composited else 1.5)
        subprocess.run(["xsetroot", "-solid", "#ff00ff"], env=env, check=True)
        if composited:
            # xfwm4's compositor paints its own root, so a plain window stands in for the desktop.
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

        def geometry():
            g = dict(l.split("=") for l in x("getwindowgeometry", "--shell", window).splitlines() if "=" in l)
            return int(g["X"]), int(g["Y"]), int(g["WIDTH"]), int(g["HEIGHT"])

        def shoot(state):
            x("mousemove", 1500, 950)
            time.sleep(0.5)
            shot = (captures or work) / f"{name}-{state}.png"
            subprocess.run(["import", "-window", "root", str(shot)], env=env, check=True)
            return shot

        # A driver without an alpha surface on X11 draws an opaque window: Rune says so, and
        # the corners are square in the window's colour whatever the desktop.
        opaque = "transparency unavailable" in (work / "client.log").read_text(errors="replace")
        if opaque:
            print(f"NOTE {name}: this GPU driver has no transparent X11 surface, so corners stay square", flush=True)
        shot = shoot("floating")
        results.append(judge(f"{name} floating", shot, geometry(), composited and not opaque,
                             desktop_of(shot, geometry())))
        if composited and not opaque:
            def double_click_toolbar():
                # The toolbar's drag space, as a title bar: a double click maximizes or restores.
                x("mousemove", "--window", window, geometry()[2] - 260, 20)
                time.sleep(0.3)
                x("click", "--repeat", 2, "--delay", 90, 1)

            double_click_toolbar()
            wait(lambda: geometry()[2] > 1500 and geometry()[3] > 900,
                 lambda: f"the window did not maximize: {geometry()}")
            time.sleep(1.5)
            results.append(judge(f"{name} maximized", shoot("maximized"), geometry(), False, None))
            double_click_toolbar()
            wait(lambda: geometry()[2] < 1000, lambda: f"the window did not restore: {geometry()}")
            time.sleep(1.5)
            shot = shoot("restored")
            results.append(judge(f"{name} restored", shot, geometry(), True, desktop_of(shot, geometry())))
        assert client.poll() is None, "the client ended"
    return results


def wlroots(work, captures, compositor):
    results = []
    with Fixture(work) as fixture:
        env = fixture.env
        extra = {"WLR_BACKENDS": "headless", "WLR_LIBINPUT_NO_DEVICES": "1", "WLR_RENDERER": "pixman"}
        if compositor == "sway":
            (work / "sway.conf").write_text("output HEADLESS-1 resolution 1280x800\ndefault_border none\n")
            fixture.spawn(["sway", "-c", str(work / "sway.conf")], "sway", extra)
        else:
            (work / "config" / "labwc").mkdir(parents=True)
            (work / "config" / "labwc" / "rc.xml").write_text(
                "<labwc_config><core><decoration>client</decoration></core></labwc_config>")
            fixture.spawn(["labwc"], "labwc", extra)
        sockets = lambda: [p.name for p in fixture.runtime.iterdir()
                           if p.name.startswith("wayland-") and not p.name.endswith(".lock")]
        wait(sockets, f"headless {compositor} did not start")
        env["WAYLAND_DISPLAY"] = sockets()[0]
        backdrop = ["foot", "-o", "colors-dark.background=ff00ff", "-o", "colors-dark.foreground=ff00ff"]
        if compositor == "labwc":
            # A magenta window larger than the client, opened first so that it is behind it.
            fixture.spawn([*backdrop, "-w", "1200x700", "sh", "-c", "sleep 600"], "backdrop")
            time.sleep(2.0)
        client = fixture.client()

        def shoot(state):
            time.sleep(2.0)
            shot = (captures or work) / f"{compositor}-{state}.png"
            subprocess.run(["grim", str(shot)], env=env, check=True)
            return shot

        if compositor == "labwc":
            time.sleep(4.0)
            shot = shoot("floating")
            rect = bounds(shot)
            results.append(judge("labwc floating", shot, rect, True, desktop_of(shot, rect)))
            assert client.poll() is None, "the client ended"
            return results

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

        def rect(scale):
            r = window()["rect"]
            return tuple(round(r[k] * scale) for k in ("x", "y", "width", "height"))

        shot = shoot("tiled")
        results.append(judge("sway tiled", shot, rect(1), False, None))
        msg("floating", "enable")
        # A tiled magenta window fills the output behind the floating one: the desktop.
        fixture.spawn([*backdrop, "sh", "-c", "sleep 600"], "backdrop")
        wait(lambda: msg("-t", "get_tree").count('"app_id": "foot"'), "the backdrop did not open")
        msg(f"[pid={client.pid}]", "focus")
        for scale in (1, 1.25, 1.5):
            msg("output", "HEADLESS-1", "scale", str(scale))
            msg("resize", "set", "700", "450")
            msg("move", "position", "40", "30")
            shot = shoot(f"floating-{scale}")
            results.append(judge(f"sway floating at scale {scale}", shot, rect(scale), True,
                                 desktop_of(shot, rect(scale))))
        msg("fullscreen", "enable")
        shot = shoot("fullscreen")
        picture = Image.open(shot)
        results.append(judge("sway full screen at scale 1.5", shot, (0, 0, *picture.size), False, None))
        assert client.poll() is None, "the client ended"
    return results


def desktop_of(shot, rect):
    """The desktop's colour, read just outside the window's top left corner."""
    x, y = rect[0], rect[1]
    return Image.open(shot).convert("RGB").getpixel((max(x - 6, 0), max(y - 6, 0)))


def bounds(shot):
    """The client's rectangle in a screenshot: the extent of the default palette's ground,
    which runs along all four of its edges."""
    picture = Image.open(shot).convert("RGB")
    apart = ImageChops.difference(picture, Image.new("RGB", picture.size, GROUND)).convert("L")
    left, top, right, bottom = apart.point(lambda v: 255 if v == 0 else 0).getbbox()
    return left, top, right - left, bottom - top


LEGS = {
    "x11": (lambda w, c: x11(w, c, False), ["Xvfb", "openbox", "xdotool", "xsetroot", "import"]),
    "x11-composited": (lambda w, c: x11(w, c, True), ["Xvfb", "xfwm4", "dbus-run-session", "xmessage", "xdotool", "xsetroot", "import"]),
    "sway": (lambda w, c: wlroots(w, c, "sway"), ["sway", "swaymsg", "grim", "foot"]),
    "labwc": (lambda w, c: wlroots(w, c, "labwc"), ["labwc", "grim", "foot"]),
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
        with tempfile.TemporaryDirectory(prefix=f"rex-window-corners-{name}-") as directory:
            results += leg(Path(directory).resolve(), args.captures)
    assert results and all(results), "a corner check failed"
    print("PASS")
