#!/usr/bin/env python3
"""M3.3 Server settings and confirmed Stop on two private Rex servers/private Xvfb.

Requires built REX_BIN, Rex API 13, Xvfb, openbox, xdotool, ImageMagick, zbarimg, dbus-daemon,
at-spi2-core (at-spi-bus-launcher, at-spi2-registryd), PyGObject with Atspi 2.0 and Pillow (the
shared acceptance helper imports it). No native copy, personal display/server/clipboard, or
network Tailscale. Artifacts stay under ~/.cache/agent-ws. Observer API call counts are NOT
client wire request counts.

What the page says is read from the client's own accessibility tree, on an AT-SPI bus started
on this run's private session bus, never from OCR: a fact is the exact text of the row value
after its label, so a PID or a version is compared whole, digit for digit. Captures are kept
beside each read as evidence, with the tree that was read.

The private buses and both Rex servers listen in the run's runtime directory, which moves to a
short folder of its own under /tmp, removed at the end, when the run's folder is too deep for
a Unix socket (scripts/private_sockets.py).
"""
import argparse
import atexit
import collections
import contextlib
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--controls-only", action="store_true", help="run Stop/uptime acceptance without the older build/process tour")
controls_only = parser.parse_args().controls_only

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
from private_sockets import exit_on_sigterm, ignore_sigterm, socket_dir
BINARY = os.environ.get("REX_BIN", str(ROOT / "target/release/rex-rune"))
evidence = Path.home() / ".cache/agent-ws/rex-m33-controls"
evidence.mkdir(parents=True, exist_ok=True)
work = Path(tempfile.mkdtemp(prefix="native-", dir=evidence))
for tool in ("rex", "Xvfb", "openbox", "xdotool", "import", "zbarimg", "dbus-daemon", "dbus-send"):
    assert shutil.which(tool), f"{tool} required"


def libexec(name):
    """An at-spi2-core helper, which distributions keep outside PATH."""
    for folder in ("/usr/libexec", "/usr/lib", "/usr/lib/at-spi2-core", "/usr/lib/at-spi2"):
        if os.access(Path(folder) / name, os.X_OK):
            return str(Path(folder) / name)
    found = shutil.which(name)
    assert found, f"{name} required (at-spi2-core)"
    return found


A11Y_HELPERS = [libexec("at-spi-bus-launcher"), libexec("at-spi2-registryd")]
assert subprocess.run([sys.executable, "-c", "import gi; gi.require_version('Atspi', '2.0')"]).returncode == 0, \
    "PyGObject with Atspi 2.0 required"
# Reads the client's accessible nodes in document order, one JSON object a line: its role, its
# name (a row's label or value) and its rectangle in window points. Run as its own process for
# each read, so no AT-SPI cache outlives the frame it describes.
A11Y_DUMP = r"""
import json, sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi
pid = int(sys.argv[1])
def walk(node):
    try:
        name, role = node.get_name(), node.get_role_name()
    except Exception:
        return
    # The application node has no rectangle; everything in its window does.
    component = node.get_component_iface()
    if name and component is not None:
        box = component.get_extents(Atspi.CoordType.WINDOW)
        rect = [box.x, box.y, box.width, box.height]
        print(json.dumps({"role": role, "name": name, "rect": rect}))
    for index in range(node.get_child_count()):
        walk(node.get_child_at_index(index))
desktop = Atspi.get_desktop(0)
for index in range(desktop.get_child_count()):
    app = desktop.get_child_at_index(index)
    if app is not None and app.get_process_id() == pid:
        walk(app)
"""
for name in ("home", "config", "state", "cache", "captures"):
    (work / name).mkdir(mode=0o700)
# The session bus, the AT-SPI bus its launcher starts and the two Rex servers. Closed at exit,
# after the `finally` below has stopped every process.
folders = contextlib.ExitStack()


def close_folders():
    ignore_sigterm()
    folders.close()


atexit.register(close_folders)
exit_on_sigterm()
runtime = folders.enter_context(socket_dir(
    work / "runtime", ("bus", "server-0.sock", "server-1.sock", "at-spi/bus_999"), "rex-m33-"))
for name in list(os.environ):
    # AccessKit and libatspi try AT_SPI_BUS_ADDRESS before the session bus, and NO_AT_BRIDGE
    # turns the bridge off: neither may lead away from this run's private buses.
    if name.startswith(("REX_", "HERDR_")) or name in ("DISPLAY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS",
                                                        "AT_SPI_BUS_ADDRESS", "NO_AT_BRIDGE"):
        del os.environ[name]
endpoints = ["unix://" + str(runtime / f"server-{i}.sock") for i in range(2)]
os.environ.update(HOME=str(work / "home"), XDG_CONFIG_HOME=str(work / "config"),
                  XDG_STATE_HOME=str(work / "state"), XDG_RUNTIME_DIR=str(runtime),
                  XDG_CACHE_HOME=str(work / "cache"), REX_BIN=BINARY,
                  REX_CAPTURE_OUT=str(work / "captures"), REX_SERVER=endpoints[0], TMPDIR=str(work))
spec = importlib.util.spec_from_file_location("accept", ROOT / "scripts/rune-acceptance-x11.py")
accept = importlib.util.module_from_spec(spec)
spec.loader.exec_module(accept)
counts = collections.Counter()


def private_endpoint(endpoint):
    if not endpoint.startswith("unix://"):
        raise RuntimeError("only an owned private Unix endpoint is allowed")
    path = Path(endpoint.removeprefix("unix://")).resolve()
    if not path.is_relative_to(runtime.resolve()):
        raise RuntimeError("endpoint must be inside this run's runtime directory")


def api(index, method, **payload):
    private_endpoint(endpoints[index])
    assert method != "server.stop", "Stop must come from the confirmed UI, not the observer"
    counts[f"{index}:{method}"] += 1
    return json.loads(subprocess.check_output([
        "rex", "--autostart=false", "--server", endpoints[index], "api", "call", method,
        json.dumps(payload)], text=True, timeout=30))


def wait(predicate, description, timeout=15):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if predicate():
            return
        time.sleep(.08)
    raise AssertionError(description)


def click(x, y):
    desk.x("mousemove", "--window", window, x, y)
    desk.x("click", 1)
    time.sleep(.3)


def accessible(page=True):
    """The client's accessible nodes, in document order. On a Settings page only the page's own
    (from its Back button rightwards), so the section list beside it never answers for it."""
    output = subprocess.run([sys.executable, "-c", A11Y_DUMP, str(app.pid)], capture_output=True,
                            text=True, timeout=30, check=True).stdout
    nodes = [json.loads(line) for line in output.splitlines()]
    if page:
        back = [node["rect"][0] for node in nodes if node["role"] == "button" and node["name"] == "Back"]
        # No Back button: Settings is not open, or the tree is not published yet.
        nodes = [node for node in nodes if back and node["rect"][0] >= back[0]]
    return nodes


def fact(nodes, label):
    """The exact text of the value after the row labelled `label`."""
    names = [node["name"] for node in nodes]
    assert label in names[:-1], (label, names)
    return names[names.index(label) + 1]


def text(nodes):
    """What the nodes say, one accessible name a line."""
    return "\n".join(node["name"] for node in nodes)


def settled(page, want, seconds):
    """The accessible nodes once two reads in a row agree and hold every text in `want`, or as
    they are after `seconds`."""
    end = time.monotonic() + seconds
    nodes = accessible(page)
    while time.monotonic() < end:
        time.sleep(.2)
        again = accessible(page)
        if again == nodes and nodes and all(part in text(nodes) for part in want):
            break
        nodes = again
    return nodes


def accessibility(enabled):
    """Turn the private bus's accessibility off or on, as an assistive technology would."""
    subprocess.run(["dbus-send", "--session", "--print-reply", "--dest=org.a11y.Bus", "/org/a11y/bus",
                    "org.freedesktop.DBus.Properties.Set", "string:org.a11y.Status", "string:IsEnabled",
                    f"variant:boolean:{'true' if enabled else 'false'}"], check=True, capture_output=True)


def read(name, page=True, want=()):
    """The accessible nodes on screen, with a capture for the record.

    A search's jump to its row is an animated scroll, so the tree is read until it holds every
    text in `want` and two reads in a row agree. The rows the scroll brings on screen reach
    AT-SPI as it moves (#271), so nothing asks the client to publish its tree again. Nothing is
    matched loosely: the caller still compares what it needs exactly, and a tree that never
    gets there is returned as it is, for the caller's assertion to report."""
    nodes = settled(page, want, 10)
    desk.capture(window, name)
    (work / "captures" / f"{name}.a11y.json").write_text(json.dumps(nodes, indent=1))
    return nodes


def capture(name, page=True, want=()):
    """What the page says, one accessible name a line (see `read`)."""
    return text(read(name, page, want))


def press_named(label, roles):
    nodes = settled(False, [label], 5)
    hits = [n["rect"] for n in nodes if n["name"] == label and n["role"] in roles]
    assert len(hits) == 1, (label, hits)
    left, top, width, height = hits[0]
    click(left + width // 2, top + height // 2)


def search(label):
    press_named("Search Settings", ("entry", "text"))
    desk.key("ctrl+a")
    desk.type(label)
    desk.key("Return")
    time.sleep(.4)


def terminal_size(index):
    return api(index, "com.superlogical.terminal.size", session_id=sessions[index], block_id=blocks[index])


servers, sessions, blocks, records = [], [], [], []
desk = None
bus = None
a11y = []
pair_results = []
try:
    # No standard service directories: desktop portal activation must not inherit the
    # owner's compositor environment, nor start unrelated daemons during this check.
    bus_config = work / "bus.conf"
    bus_config.write_text('<busconfig><type>session</type><listen>unix:path=' + str(runtime / "bus") +
        '</listen><auth>EXTERNAL</auth><policy context="default">'
        '<allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/>'
        '</policy></busconfig>')
    bus = subprocess.Popen(["dbus-daemon", "--config-file=" + str(bus_config), "--nofork", "--print-address"],
                           stdout=subprocess.PIPE, text=True)
    os.environ["DBUS_SESSION_BUS_ADDRESS"] = bus.stdout.readline().strip()
    assert os.environ["DBUS_SESSION_BUS_ADDRESS"]
    # The accessibility bus and its registry, on the private bus only, turned on before the
    # client starts so its tree is published. A memory settings backend keeps the launcher
    # from writing the owner's dconf.
    a11y_env = dict(os.environ, GSETTINGS_BACKEND="memory")
    a11y.append(subprocess.Popen([A11Y_HELPERS[0], "--launch-immediately"], env=a11y_env,
                                 stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
    wait(lambda: subprocess.run(["dbus-send", "--session", "--print-reply", "--dest=org.a11y.Bus",
                                 "/org/a11y/bus", "org.a11y.Bus.GetAddress"],
                                capture_output=True).returncode == 0, "private AT-SPI bus did not start")
    a11y.append(subprocess.Popen([A11Y_HELPERS[1]], env=a11y_env,
                                 stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
    accessibility(True)
    print("Artifacts:", work, flush=True)
    for i in range(2):
        private_endpoint(endpoints[i])
        servers.append(subprocess.Popen([
            "rex", "server", "run", "--listen", endpoints[i], "--restore=false", "--config", "/dev/null",
            "--state-dir", str(work / f"rex-state-{i}")], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
        wait(lambda: (runtime / f"server-{i}.sock").exists(), f"private server {i} did not start")
        sid = api(i, "session.create", label=["Alpha terminal", "Beta terminal"][i],
                  initial_windows=[{"window_label": "Shell", "layout": accept.SHELL}])["session_id"]
        sessions.append(sid)
        blocks.append(api(i, "session.view", session_id=sid)["windows"][0]["focused_block_id"])
        program = work / f"record-{i}.py"
        program.write_text("import os,tty,termios,select\nold=termios.tcgetattr(0); tty.setraw(0)\n"
                           + f"root={str(work)!r}; i={i}\n"
                           "print('Private Server settings test',flush=True)\n"
                           "open(root+f'/ready-{i}','w').close()\ndata=b''\n"
                           "while not os.path.exists(root+'/stop'):\n"
                           " if select.select([0],[],[],.05)[0]: data+=os.read(0,4096)\n"
                           "termios.tcsetattr(0,termios.TCSANOW,old)\n"
                           "open(root+f'/input-{i}','wb').write(data)\n")
        api(i, "block.event", session_id=sid, block_id=blocks[i],
            event={"type": "paste", "payload": {"text": f"python3 {program}"}})
        api(i, "block.event", session_id=sid, block_id=blocks[i],
            event={"type": "key", "payload": {"key": "enter", "action": "press", "mods": ""}})
        wait(lambda: (work / f"ready-{i}").exists(), f"recorder {i} did not start")
    # Distinct server-reported counts make active-host isolation observable.
    api(1, "session.create", label="Beta extra", initial_windows=[])
    config = work / "workspace.json"
    config.write_text(json.dumps({"font_family": "IBM Plex Mono", "pane_padding": 8,
        "hosts": [{"label": label, "endpoint": endpoint} for label, endpoint in zip(
            ["Alpha private", "Beta private"], endpoints)],
        "sessions": dict(zip(endpoints, sessions))}))
    desk = accept.Desktop()
    # Record and refuse every Rex CLI invocation by the client. Observer calls use the
    # original PATH. Attachment/stop need only the socket, never a server-starting CLI.
    rex_calls = work / "client-rex-calls"
    rex_stub = Path(desk.stub) / "rex"
    rex_stub.write_text("#!/bin/sh\nprintf '%s\\n' \"$*\" >> " + str(rex_calls) + "\nexit 1\n")
    rex_stub.chmod(0o755)
    app, window = desk.launch(sessions[0], config, size="1024x700", log=(work / "client.log").open("w"))
    if controls_only:
        desk.key("ctrl+k")
        desk.type("Beta terminal")
        desk.key("Return")
        time.sleep(1.)
    for i, label in ([] if controls_only else enumerate(["Alpha private", "Beta private"])):
        if i:
            desk.key("ctrl+k")
            desk.type("Beta terminal")
            desk.key("Return")
            time.sleep(1.)
        before = api(i, "server.status")
        version = api(i, "server.version")
        (work / f"expected-{i}.json").write_text(json.dumps({"status": before, "version": version}, indent=2))
        size_before = terminal_size(i)
        view_before = api(i, "session.view", session_id=sessions[i])
        desk.key("ctrl+comma")
        search("Server")
        words = capture(f"host-{i}-top", want=[label])
        assert label in words.splitlines(), words
        search("Server version")
        nodes = read(f"host-{i}-version", want=["Server version", version["rex_version"]])
        assert fact(nodes, "Server version") == version["rex_version"], nodes
        search("Process ID")
        nodes = read(f"host-{i}-process", want=["Process ID", "Session count"])
        assert fact(nodes, "Process ID") == str(before["pid"]), nodes
        assert fact(nodes, "Session count") == str(before["session_count"]), nodes
        search("Listeners")
        words = capture(f"host-{i}-listeners", want=["Listener 1"])
        assert "Listener 1" in words.splitlines(), words
        search("pair")
        words = capture(f"host-{i}-pair-row", want=["Pair device"])
        assert "Pair device" in words.splitlines(), words
        https = (before.get("tailscale") or {}).get("https") or {}
        if https.get("state") == "available" and str(https.get("url", "")).startswith("https://"):
            # Only a genuine server report can open the product dialog. No injected facts.
            from urllib.parse import urlsplit, urlunsplit
            parsed = urlsplit(https["url"])
            # The code holds the bare origin when the address has no path, as the app's
            # `pair_address` does; a path is kept.
            path_part = "" if parsed.path in ("", "/") else parsed.path
            expected = urlunsplit(("https", parsed.netloc.rsplit("@", 1)[-1], path_part, "", ""))
            buttons = [node["rect"] for node in read(f"host-{i}-pair-button")
                       if node["role"] == "button" and node["name"].startswith("Pair")]
            assert buttons, "no Pair button on the page"
            left, top, width, height = max(buttons)
            click(left + width // 2, top + height // 2)
            desk.capture(window, f"host-{i}-pair-dialog")
            decoded = subprocess.check_output(["zbarimg", "--quiet", "--raw", "--set", "*.binary=1",
                str(work / "captures" / f"host-{i}-pair-dialog.png")])
            assert decoded == expected.encode() + b"\n", decoded
            desk.key("Escape")
            pair_results.append({"host": label, "decoded": expected})
        else:
            assert "Not reported" in words, words
            pair_results.append({"host": label, "dialog_decode": "not exercised: private server reports no available Tailscale HTTPS"})
            print(f"PASS {label}: searchable Pair row; no available server HTTPS report, no Pair button/code. Native decoding NOT exercised.", flush=True)
        desk.key("Escape")  # Search -> section list, not out of Settings.
        press_named("Interface", ("page tab",))
        desk.key("alt+Left")
        assert "Server" in capture(f"host-{i}-back", want=["Server"]).splitlines()
        desk.key("alt+Right")
        assert "Interface" in capture(f"host-{i}-forward", want=["Interface"]).splitlines()
        desk.key("alt+Left", "Escape")
        after = api(i, "server.status")
        assert before["pid"] == after["pid"] and before["started_at"] == after["started_at"]
        assert before["session_count"] == after["session_count"] == i + 1
        assert before["listeners"] == after["listeners"]
        assert terminal_size(i) == size_before, "page use changed terminal size/owner"
        assert api(i, "session.view", session_id=sessions[i]) == view_before, "page use changed session"
        records.append({"host": label, "before": before, "after": after, "version": version,
                        "size_before": size_before, "size_after": terminal_size(i)})
        print(f"PASS {label}: actual version/PID/count/listener; history; unchanged session/size/owner", flush=True)
    desk.x("windowsize", window, 640, 480)
    time.sleep(.5)
    desk.key("ctrl+comma")
    search("Server")
    assert "Beta private" in capture("minimum-current-host", want=["Beta private"]).splitlines()
    search("Tailscale address")
    assert "Not reported" in capture("minimum-tailscale", want=["Not reported"]).splitlines()
    desk.key("Escape", "Escape")
    (work / "stop").touch()
    wait(lambda: all((work / f"input-{i}").exists() for i in range(2)), "recorders did not finish")
    received = [(work / f"input-{i}").read_bytes() for i in range(2)]
    assert received == [b"", b""], received
    # All pointers and keys still go to this run's private Xvfb. Never copy.
    # Refuse a non-private target before any destructive UI activation.
    private_endpoint(endpoints[1])
    desk.x("windowsize", window, 1024, 700)
    time.sleep(.5)
    desk.key("ctrl+comma")
    search("Running for")
    nodes = read("controls-uptime", want=["Running for"])
    assert re.fullmatch(r"now|[0-9]+[mhd]\b.*", fact(nodes, "Running for")), nodes
    status_before_stop = api(1, "server.status")
    view_before_stop = api(1, "session.view", session_id=sessions[1])

    def press_button(word, name):
        # Locate the exact button on the page or in the confirmation, and
        # check the destructive treatment within its actual bounds.
        from PIL import Image
        danger = "Stop server…" if "row" in name else "Stop server"
        nodes = read(name, page="row" in name, want=[danger, word])

        def bounds(label):
            hits = [n["rect"] for n in nodes if n["role"] == "button" and n["name"] == label]
            assert len(hits) == 1, (label, hits)
            return hits[0]

        x, y, w, h = bounds(danger)
        im = Image.open(work / "captures" / f"{name}.png").convert("RGB")
        assert 0 <= x < x + w <= im.width and 0 <= y < y + h <= im.height
        assert 70 <= w <= 120 and 20 <= h <= 40
        assert any(r > 90 and r > g * 1.3 and r > b * 1.1
                   for r, g, b in im.crop((x, y, x + w, y + h)).getdata()), "missing danger ink"
        x, y, w, h = bounds(word)
        click(x + w // 2, y + h // 2)

    search("Stop server")
    press_button("Stop server…", "controls-stop-row")
    phrases = ("Beta private", "Every program", "Other clients", "will not start it again")
    words = " ".join(capture("controls-confirm-cancel", page=False, want=phrases).split())
    for phrase in phrases:
        assert phrase in words, words
    press_button("Cancel", "controls-cancel-button")
    assert servers[1].poll() is None, "Cancel stopped the server"
    assert api(1, "server.status")["session_count"] == status_before_stop["session_count"]
    assert api(1, "session.view", session_id=sessions[1]) == view_before_stop
    press_button("Stop server…", "controls-stop-row-again")
    desk.key("Escape")
    assert servers[1].poll() is None, "Escape stopped the server"
    assert api(1, "session.view", session_id=sessions[1]) == view_before_stop
    press_button("Stop server…", "controls-stop-row-final")
    press_button("Stop server", "controls-confirm-stop")
    wait(lambda: servers[1].poll() is not None, "confirmed private server did not exit")
    # Observe beyond the maximum reconnect interval. Ordinary reconnect must not start Rex.
    time.sleep(10)
    assert not Path(endpoints[1].removeprefix("unix://")).exists()
    private_rex = []
    for proc in Path("/proc").iterdir():
        if not proc.name.isdigit():
            continue
        try:
            env = (proc / "environ").read_bytes().split(b"\0")
            cmd = (proc / "cmdline").read_bytes().split(b"\0")
            if f"HOME={work / 'home'}".encode() in env and b"server" in cmd and (b"run" in cmd or b"start" in cmd):
                private_rex.append(int(proc.name))
        except (FileNotFoundError, ProcessLookupError, PermissionError):
            pass
    assert private_rex == [servers[0].pid], private_rex
    assert not rex_calls.exists(), "the client attempted to invoke Rex CLI"
    assert api(0, "server.status")["session_count"] == 1, "other host changed"
    desk.key("Escape", "Escape")
    desk.x("windowsize", window, 640, 480)
    time.sleep(.5)
    desk.key("ctrl+comma")
    search("Server")
    nodes = read("minimum-disconnected", want=["Beta private", "disconnected"])
    assert fact(nodes, "Beta private") == "disconnected", nodes
    # Stop search still reaches the host summary. Offline it explains the
    # missing action, and offers neither Stop nor a running time.
    search("Stop server")
    explanation = "Available while this host is connected over its Unix socket or SSH."
    nodes = read("controls-no-uptime", want=["Beta private", explanation])
    names = [node["name"] for node in nodes]
    assert "Beta private" in names and explanation in names, names
    assert not any(n["role"] == "button" and n["name"].startswith("Stop server") for n in nodes)
    assert "Running for" not in names, names
    search("Server")
    words = capture("minimum-disconnected-final", want=["Disconnected:", "last reported"])
    print("PASS uptime; Cancel/Escape preserve private sessions; confirmed Stop exits Beta; disconnected; no replacement server; Alpha unchanged", flush=True)
    assert "Disconnected:" in words and "last reported" in words, words
    (work / "results.json").write_text(json.dumps({"controls_only": controls_only, "records": records,
        "observer_api_calls": dict(counts), "client_wire_requests": "not intercepted",
        "pair": pair_results,
        "stop": {"pid": servers[1].pid, "exit": servers[1].returncode,
                 "remaining_private_servers": private_rex, "cancel_sessions_unchanged": True,
                 "escape_sessions_unchanged": True, "client_rex_cli_invocations": 0,
                 "no_replacement_after_seconds": 10},
        "native_clipboard": "not used", "pty_input_hex": [data.hex() for data in received]}, indent=2))
    print("PASS 640x480 current host and disconnected last-reported facts; both PTYs empty; no native clipboard", flush=True)
finally:
    ignore_sigterm()
    (work / "stop").touch()
    if desk:
        desk.close()
        for process in [*desk.apps, desk.wm, desk.server]:
            process.wait(timeout=5)
    for server in servers:
        if server.poll() is None:
            server.terminate()
            server.wait(timeout=5)
    for helper in reversed(a11y):
        helper.terminate()
        helper.wait(timeout=5)
    if bus is not None:
        bus.terminate()
        bus.wait(timeout=5)
