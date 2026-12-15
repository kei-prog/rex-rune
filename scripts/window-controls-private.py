#!/usr/bin/env python3
"""Check the window buttons Rex draws from the desktop's button layout (#229) with real input.

Everything is private: a session bus of its own, a stand-in Settings portal on it that
answers `org.gnome.desktop.wm.preferences` `button-layout` and signals changes (GNOME's key,
without GNOME), a Rex server on a scratch socket, and two desktops in turn:

- X11: Xvfb and Openbox. The layout puts Minimize, Maximize and Close at the right. A click
  on Maximize maximizes and the next restores, a double click on the toolbar's drag space
  does the same, and a click on Minimize iconifies. The portal then signals a layout at the
  left: the buttons move without a restart, Maximize works there, and Close ends the client.
- Wayland: headless sway, a tiling compositor that offers a window full screen and nothing
  else (`xdg_toplevel.wm_capabilities`). The layout names all three buttons; Rex leaves out
  the two sway cannot do, so a screenshot shows Close alone with the toolbar's own buttons
  beside it, and a click in the window's corner ends the client.

Requires rex, Xvfb, openbox, xdotool, xprop, sway, grim, ImageMagick, dbus-daemon, xkbcli,
python-gobject, a built client and a built vptr. `--x11` or `--wayland` runs one desktop;
`--captures DIR` keeps a screenshot of each state.
Environment:
  REX_BIN    the client to test (default target/debug/rex-rune).
  REX_VPTR   the virtual input helper (default tools/vptr/target/release/vptr).
Nothing reaches the person's desktop, server, bus or settings: every process gets its own
HOME, XDG directories, runtime directory and bus, and the folder is removed at the end. The
runtime directory, which holds the bus, the Rex server's socket and sway's, moves to a short
folder of its own under /tmp when the scratch folder is too deep for a Unix socket
(scripts/private_sockets.py).
"""
import argparse
import contextlib
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import tempfile
import time

SCRIPTS = Path(__file__).resolve().parent
if str(SCRIPTS) not in sys.path:
    sys.path.insert(0, str(SCRIPTS))
from private_sockets import SWAY, exit_on_sigterm, ignore_sigterm, socket_dir
from private_xvfb import start_xvfb

ROOT = SCRIPTS.parent
BINARY = os.environ.get("REX_BIN", str(ROOT / "target/debug/rex-rune"))
VPTR = os.environ.get("REX_VPTR", str(ROOT / "tools/vptr/target/release/vptr"))

# The sockets this fixture makes in its runtime directory.
SOCKETS = ("bus", "rex.sock", *SWAY)

# The end window button extends to the corner. App buttons have their own pitch.
BAR, BUTTON, EDGE, DIVIDER = 40, 36, 44, 13
APP_BUTTON, GAP = 34, 6
RIGHT = "appmenu:minimize,maximize,close"
LEFT = "close,minimize,maximize:appmenu"

PORTAL = r'''
import sys, threading
import gi
gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib

XML = """<node><interface name="org.freedesktop.portal.Settings">
<method name="ReadAll"><arg type="as" direction="in"/><arg type="a{sa{sv}}" direction="out"/></method>
<method name="Read"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/></method>
<method name="ReadOne"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/></method>
<signal name="SettingChanged"><arg type="s"/><arg type="s"/><arg type="v"/></signal>
<property name="version" type="u" access="read"/>
</interface></node>"""
WM, KEY = "org.gnome.desktop.wm.preferences", "button-layout"
settings = {("org.freedesktop.appearance", "color-scheme"): GLib.Variant("u", 1),
            (WM, KEY): GLib.Variant("s", sys.argv[1])}
loop = GLib.MainLoop()

def call(conn, sender, path, iface, method, args, invocation):
    if method == "ReadAll":
        out = {}
        for (namespace, key), value in settings.items():
            out.setdefault(namespace, {})[key] = value
        invocation.return_value(GLib.Variant("(a{sa{sv}})", (out,)))
        return
    value = settings.get(tuple(args.unpack()))
    if value is None:
        invocation.return_dbus_error("org.freedesktop.portal.Error.NotFound", "Requested setting not found")
    elif method == "ReadOne":
        invocation.return_value(GLib.Variant("(v)", (value,)))
    else:
        invocation.return_value(GLib.Variant("(v)", (GLib.Variant("v", value),)))

def prop(conn, sender, path, iface, name):
    return GLib.Variant("u", 2)

def acquired(conn, name):
    node = Gio.DBusNodeInfo.new_for_xml(XML)
    conn.register_object("/org/freedesktop/portal/desktop", node.interfaces[0], call, prop, None)
    print("ready", flush=True)

    def change(layout):
        settings[(WM, KEY)] = GLib.Variant("s", layout)
        conn.emit_signal(None, "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Settings",
                         "SettingChanged", GLib.Variant("(ssv)", (WM, KEY, settings[(WM, KEY)])))
        print("changed", flush=True)
        return False

    def lines():
        for line in sys.stdin:
            GLib.idle_add(change, line.strip())
        GLib.idle_add(loop.quit)

    threading.Thread(target=lines, daemon=True).start()

Gio.bus_own_name(Gio.BusType.SESSION, "org.freedesktop.portal.Desktop", Gio.BusNameOwnerFlags.NONE,
                 acquired, None, lambda *_: loop.quit())
loop.run()
'''


def wait(predicate, message, seconds=10):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if predicate():
            return
        time.sleep(0.05)
    raise AssertionError(message() if callable(message) else message)


class Fixture:
    """One private desktop's processes and folders: a bus, the portal and a Rex server.

    A context manager: nothing is started before `with` enters, and whatever did start is
    stopped when the block leaves or when starting fails partway."""

    def __init__(self, work, layout):
        self.work = work
        self.layout = layout
        self.processes = []
        self.logs = []
        self.folders = contextlib.ExitStack()
        self.env = {k: v for k, v in os.environ.items()
                    if k in ("PATH", "LANG", "LC_ALL", "TMPDIR", "USER", "LOGNAME", "SHELL", "TERM")}

    def __enter__(self):
        try:
            self.start()
        except BaseException:
            self.close()
            raise
        return self

    def __exit__(self, *_):
        self.close()

    def start(self):
        work = self.work
        for name, folder in [("HOME", "home"), ("XDG_CONFIG_HOME", "config"),
                             ("XDG_STATE_HOME", "state"), ("XDG_CACHE_HOME", "cache"),
                             ("XDG_DATA_HOME", "data")]:
            path = work / folder
            path.mkdir(mode=0o700)
            self.env[name] = str(path)
        self.runtime = self.folders.enter_context(socket_dir(work / "runtime", SOCKETS, "rex-wb-"))
        self.env["XDG_RUNTIME_DIR"] = str(self.runtime)
        stub = work / "bin"
        stub.mkdir()
        (stub / "tailscale").write_text("#!/bin/sh\nexit 1\n")
        (stub / "tailscale").chmod(0o755)
        self.env["PATH"] = f"{stub}{os.pathsep}{self.env['PATH']}"
        self.env["REX_RUNE_NO_UPDATE_CHECK"] = "1"
        self.env["NO_AT_BRIDGE"] = "1"

        bus = self.runtime / "bus"
        (work / "bus.conf").write_text(
            '<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"'
            ' "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">'
            f"<busconfig><type>session</type><listen>unix:path={bus}</listen>"
            '<policy context="default"><allow send_destination="*" eavesdrop="true"/>'
            '<allow eavesdrop="true"/><allow own="*"/></policy>'
            "</busconfig>")
        self.spawn(["dbus-daemon", f"--config-file={work / 'bus.conf'}", "--nofork", "--nopidfile"], "bus")
        wait(bus.exists, "private bus did not start")
        self.env["DBUS_SESSION_BUS_ADDRESS"] = f"unix:path={bus}"

        (work / "portal.py").write_text(PORTAL)
        self.portal = self.own(subprocess.Popen(
            [sys.executable, str(work / "portal.py"), self.layout], env=self.env, text=True,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE))
        assert self.portal.stdout.readline().strip() == "ready", "the stand-in portal did not start"

        socket = self.runtime / "rex.sock"
        self.endpoint = f"unix://{socket}"
        self.spawn(["rex", "server", "run", "--listen", self.endpoint, "--restore=false",
                    "--config", "/dev/null", "--state-dir", str(work / "server")], "server")
        wait(socket.exists, "private Rex server did not start")
        self.session = json.loads(subprocess.check_output(
            ["rex", "--autostart=false", "--server", self.endpoint, "api", "call", "session.create",
             json.dumps({"label": "buttons", "initial_windows": [{"window_label": "shell", "layout": {
                 "block": {"flavor": "com.superlogical.terminal.shell"}}}]})],
            env=self.env, text=True, timeout=15))["session_id"]
        self.config = work / "workspace.json"
        self.config.write_text(json.dumps({"hosts": [{"label": "private", "endpoint": self.endpoint}]}))

    def own(self, process):
        """Registers a process this fixture stops, the moment it exists."""
        self.processes.append(process)
        return process

    def open_log(self, name):
        log = (self.work / f"{name}.log").open("w")
        self.logs.append(log)
        return log

    def spawn(self, args, name, extra=None, **kwargs):
        log = self.open_log(name)
        return self.own(subprocess.Popen(args, env=dict(self.env, **(extra or {})), stdout=log,
                                         stderr=subprocess.STDOUT, **kwargs))

    def lay_out(self, layout):
        self.portal.stdin.write(layout + "\n")
        self.portal.stdin.flush()
        assert self.portal.stdout.readline().strip() == "changed"
        time.sleep(1.0)

    def client(self, size, extra=None):
        return self.spawn([BINARY, "--session", self.session, "--config", str(self.config),
                           "--window-size", size], "client", extra)

    def close(self):
        # Back to the previous handler afterwards, for the next desktop.
        previous = ignore_sigterm()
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
        self.folders.close()
        signal.signal(signal.SIGTERM, previous)


def right_x(width, index, count):
    """The disc's centre of the `index`th of `count` buttons at the right end."""
    return width - EDGE - BUTTON * (count - 1 - index) + 17


def left_x(index):
    """The disc's centre of the `index`th button at the left end."""
    return (EDGE - 17 if index == 0 else EDGE + BUTTON * index - 17)


def x11(work, captures):
    with Fixture(work, RIGHT) as fixture:
        env = fixture.env
        server, display = start_xvfb("1600x1000x24", env=dict(env), stdout=fixture.open_log("xvfb"),
                                     stderr=subprocess.STDOUT)
        fixture.own(server)
        env["DISPLAY"] = display
        fixture.spawn(["openbox"], "openbox")
        time.sleep(1.0)

        def x(*args):
            return subprocess.check_output(["xdotool", *map(str, args)], env=env, text=True, timeout=15).strip()

        client = fixture.client("1024x700")
        window = None

        def found():
            nonlocal window
            ids = subprocess.run(["xdotool", "search", "--pid", str(client.pid)], env=env,
                                 capture_output=True, text=True).stdout.split()
            window = ids[0] if ids else None
            return window is not None

        wait(found, lambda: (work / "client.log").read_text(errors="replace")[-2000:], 30)
        x("windowmove", window, 100, 80)
        x("windowfocus", window)
        time.sleep(2.0)

        def geometry():
            g = dict(l.split("=") for l in x("getwindowgeometry", "--shell", window).splitlines() if "=" in l)
            return int(g["X"]), int(g["Y"]), int(g["WIDTH"]), int(g["HEIGHT"])

        def state():
            return subprocess.check_output(["xprop", "-id", window, "_NET_WM_STATE", "WM_STATE"],
                                           env=env, text=True)

        def maximized():
            s = state()
            return "_NET_WM_STATE_MAXIMIZED_VERT" in s and "_NET_WM_STATE_MAXIMIZED_HORZ" in s

        def click(px, py=BAR // 2, repeat=1):
            x("mousemove", "--window", window, px, py)
            time.sleep(0.2)
            x("click", "--repeat", repeat, "--delay", 90, 1)

        def capture(name):
            if captures:
                x("mousemove", "--window", window, geometry()[2] // 2, geometry()[3] // 2)
                time.sleep(0.4)
                subprocess.run(["import", "-window", "root", str(captures / f"x11-{name}.png")],
                               env=env, check=True)

        frame = subprocess.check_output(["xprop", "-id", window, "_NET_FRAME_EXTENTS", "_MOTIF_WM_HINTS"],
                                        env=env, text=True)
        print("x11: window", geometry(), "|", " ".join(frame.split()))
        normal = geometry()
        assert normal[2:] == (1024, 700), f"the window opened at another size: {normal}"
        capture("right")

        width = normal[2]
        click(right_x(width, 1, 3))
        wait(maximized, lambda: f"Maximize did not maximize: {state()}")
        print("x11: Maximize at the right maximizes", geometry())
        capture("maximized")
        click(right_x(geometry()[2], 1, 3))
        wait(lambda: not maximized() and geometry()[2:] == normal[2:],
             lambda: f"the second press did not restore: {geometry()} {state()}")
        print("x11: the same button restores", geometry())

        # The toolbar's drag space ends one gap before Commands; a double click there maximizes
        # as the window's own title bar would.
        drag = width - EDGE - BUTTON * 2 - DIVIDER - APP_BUTTON * 3 - GAP - 24
        click(drag, repeat=2)
        wait(maximized, lambda: f"a double click on the drag space did not maximize: {state()}")
        drag = geometry()[2] - EDGE - BUTTON * 2 - DIVIDER - APP_BUTTON * 3 - GAP - 24
        time.sleep(0.6)
        click(drag, repeat=2)
        wait(lambda: not maximized(), "a second double click did not restore")
        print("x11: a double click on the toolbar's drag space maximizes and restores")

        click(right_x(width, 0, 3))
        wait(lambda: "Iconic" in state() or "_NET_WM_STATE_HIDDEN" in state(),
             lambda: f"Minimize did not iconify: {state()}")
        print("x11: Minimize iconifies")
        x("windowmap", window)
        x("windowactivate", window)
        wait(lambda: "Iconic" not in state(), "the window did not come back")
        time.sleep(1.0)

        # The desktop changes its layout while the client runs.
        fixture.lay_out(LEFT)
        capture("left")
        click(left_x(2))
        wait(maximized, lambda: f"Maximize at the left did not maximize: {state()}")
        click(left_x(2))
        wait(lambda: not maximized(), "Maximize at the left did not restore")
        print("x11: a layout change moves the buttons to the left without a restart")
        assert client.poll() is None
        click(left_x(0))
        wait(lambda: client.poll() is not None, "Close at the left did not end the client", 15)
        assert client.returncode == 0, f"the client exited with {client.returncode}"
        print("x11: Close ends the client")


def wayland(work, captures):
    with Fixture(work, RIGHT) as fixture:
        env = fixture.env
        (work / "sway.conf").write_text(
            "output HEADLESS-1 resolution 1280x800\ndefault_border none\n")
        fixture.spawn(["sway", "-c", str(work / "sway.conf")], "sway", {
            "WLR_BACKENDS": "headless", "WLR_LIBINPUT_NO_DEVICES": "1", "WLR_RENDERER": "pixman"})
        sockets = lambda: [p.name for p in fixture.runtime.iterdir()
                           if p.name.startswith("wayland-") and not p.name.endswith(".lock")]
        wait(sockets, "headless sway did not start")
        env["WAYLAND_DISPLAY"] = sockets()[0]
        keymap = work / "us.xkb"
        keymap.write_text(subprocess.check_output(
            ["xkbcli", "compile-keymap", "--layout", "us"], env=env, text=True))
        driver = fixture.own(subprocess.Popen(
            [VPTR, "1280", "800", str(keymap)], env=env, text=True,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE))
        assert driver.stdout.readline().strip() == "ready", "vptr did not start"

        def pointer(*lines):
            driver.stdin.write("".join(f"{line}\n" for line in lines))
            driver.stdin.flush()

        def click(px, py=BAR // 2):
            pointer(f"move {px} {py}")
            time.sleep(0.3)
            pointer("down 272")
            time.sleep(0.08)
            pointer("up 272")
            time.sleep(0.8)

        client = fixture.client("1024x700", {"WAYLAND_DEBUG": "client"})
        trace = work / "client.log"
        text = lambda: trace.read_text(errors="replace")
        capabilities = re.compile(r"xdg_toplevel#\d+\.wm_capabilities\(array\[(\d+)\]\)")
        wait(lambda: capabilities.search(text()), "sway sent no wm_capabilities", 30)
        time.sleep(3.0)
        # The array holds one 32-bit value per capability; sway's tiled window fills the output.
        allowed = int(capabilities.findall(text())[-1]) // 4
        sizes = re.findall(r"xdg_toplevel#\d+\.configure\((\d+), (\d+),", text())
        width = int(sizes[-1][0])
        print(f"wayland: sway allows {allowed} window capability; the window is {'x'.join(sizes[-1])}")
        assert allowed == 1, "this sway offers more than full screen: the check below no longer holds"
        shot = (captures or work) / "wayland-sway.png"
        subprocess.run(["grim", str(shot)], env=env, check=True)

        def ink(left, right):
            """How much the bar's pixels vary between two columns: 0 where nothing is drawn."""
            return float(subprocess.check_output(
                ["magick", str(shot), "-crop", f"{right - left}x30+{left}+{(BAR - 30) // 2}", "+repage",
                 "-format", "%[fx:standard_deviation]", "info:"], env=env, text=True))

        # With Close alone the toolbar's own three buttons end 13 pt before it, and the drag
        # space before them is bare; three window buttons would push Commands and New tab
        # 72 pt further left, into it.
        own = width - EDGE - DIVIDER - APP_BUTTON * 3
        assert ink(own, own + APP_BUTTON) > 0.01, "Commands is not where Close alone puts it"
        assert ink(own - 2 * BUTTON, own - 4) < 0.002, "more than Close is drawn at the right"
        assert ink(width - EDGE, width) > 0.01, "Close is not drawn in the corner"
        print("wayland: sway cannot minimize or maximize, so Close is drawn alone")
        assert client.poll() is None
        click(width - EDGE + 17)
        wait(lambda: client.poll() is not None, "Close in the corner did not end the client", 15)
        assert client.returncode == 0, f"the client exited with {client.returncode}"
        print("wayland: Close, in the window's corner, ends the client")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--x11", action="store_true")
    parser.add_argument("--wayland", action="store_true")
    parser.add_argument("--captures", type=Path)
    args = parser.parse_args()
    exit_on_sigterm()
    if args.captures:
        args.captures.mkdir(parents=True, exist_ok=True)
    legs = [leg for leg, chosen in ((x11, args.x11), (wayland, args.wayland))
            if chosen or not (args.x11 or args.wayland)]
    for leg in legs:
        with tempfile.TemporaryDirectory(prefix=f"rex-window-buttons-{leg.__name__}-") as directory:
            leg(Path(directory), args.captures)
    print("PASS")
