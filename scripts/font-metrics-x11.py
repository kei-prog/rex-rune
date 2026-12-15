#!/usr/bin/env python3
"""M2.6 live metrics and size-ownership acceptance on a private Rex server/Xvfb.

Requires rex (API 13), Xvfb, openbox, xdotool and ImageMagick import. REX_BIN selects
an already-built client. No inherited server, display, clipboard, HOME or XDG state
is used. Creates one disposable session; artifacts stay under TMPDIR, or in
~/.cache/agent-ws without one.
Reuses the private-desktop and observable control helpers, not their test runs.

A terminal font chosen in Settings reaches the open pane without a relaunch (#358): the
grid the server and the PTY are told is the one a launch with that family gets. Bundled
Inter is always tried; an installed monospaced family too where fc-list finds one.
"""
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
BINARY = os.environ.get("REX_BIN", str(ROOT / "target/release/rex-rune"))
work = Path(tempfile.mkdtemp(prefix="rex-m26-x11-", dir=os.environ.get("TMPDIR") or Path.home() / ".cache/agent-ws")).resolve()
for tool in ("rex", "Xvfb", "openbox", "xdotool", "import"):
    assert shutil.which(tool), f"{tool} required"
for name in ("home", "config", "state", "runtime", "cache", "captures"):
    (work / name).mkdir(mode=0o700)
for name in list(os.environ):
    if name.startswith(("REX_", "HERDR_")) or name in ("DISPLAY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS"):
        del os.environ[name]
os.environ.update(HOME=str(work / "home"), XDG_CONFIG_HOME=str(work / "config"),
                  XDG_STATE_HOME=str(work / "state"), XDG_RUNTIME_DIR=str(work / "runtime"),
                  XDG_CACHE_HOME=str(work / "cache"), REX_BIN=BINARY,
                  REX_CAPTURE_OUT=str(work / "captures"), REX_SERVER="unix://" + str(work / "rex.sock"))


def module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    result = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(result)
    return result


accept = module("accept", ROOT / "scripts/rune-acceptance-x11.py")
contract = module("contract", ROOT / "scripts/download-contract.py")
contract.SOCK = str(work / "rex.sock")


def wait(predicate, description, timeout=12):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return
        time.sleep(.08)
    raise AssertionError(description)


def click(x, y):
    desk.x("mousemove", "--window", window, x, y)
    desk.x("click", 1)
    time.sleep(.2)


def pref():
    return json.loads(config.read_text()).get("terminal", {}).get("font", {})


def size():
    return accept.api("com.superlogical.terminal.size", session_id=sid, block_id=block)


def grid():
    reply = size()
    return reply["columns"], reply["rows"]


def launch_grid(family):
    """The grid a launch with `family` saved gives the session's pane."""
    saved = accept.pin_layout(work / "launch.json", sidebar_open=False, font_family=family)
    previous = size().get("owner")
    with (work / "launch.log").open("a") as out:
        launched, _ = desk.launch(sid, saved, size="1024x700", log=out)
    try:
        wait(lambda: size().get("owner") not in (None, previous), f"a launch with {family} did not size the pane")
        told, settled = grid(), time.monotonic() + 1
        while time.monotonic() < settled:
            time.sleep(.2)
            if grid() != told:
                told, settled = grid(), time.monotonic() + 1
        return told
    finally:
        accept.stop_owned(launched)
        desk.apps.remove(launched)


def choose_font(family):
    """Choose the terminal font in Settings by keyboard, from All fonts, and close Settings."""
    desk.key("ctrl+comma")
    click(210, 92)  # Search Settings, in the pinned 1024×700 window.
    desk.key("ctrl+a")
    desk.type("Terminal font")
    desk.key("Return")
    time.sleep(.3)
    click(851, 252)  # Choose…, on the Terminal font row at the top of its page.
    desk.key("Tab")  # All fonts: Inter is not monospaced.
    desk.type(family)
    time.sleep(.3)
    desk.capture(window, "font-picker-" + family.replace(" ", "-"))
    desk.key("Return")
    wait(lambda: json.loads(config.read_text())["font_family"] == family, f"{family} was not saved")
    desk.key("Escape", "Escape")  # The search, then Settings: a third would reach the shell.


def pty_grid():
    """What the pane's own PTY says its size is, asked of the shell in it."""
    answer = work / "stty-size"
    answer.unlink(missing_ok=True)
    desk.key("ctrl+c")  # A clean prompt, whatever was typed at it.
    accept.api("block.event", session_id=sid, block_id=block,
               event={"type": "paste", "payload": {"text": f"stty size > {answer}.tmp && mv {answer}.tmp {answer}"}})
    desk.key("Return")
    wait(answer.exists, "the shell did not report its PTY size")
    rows, columns = map(int, answer.read_text().split())
    return columns, rows


def installed_mono():
    """An installed monospaced family that is not the launch font, if fc-list knows one."""
    if not shutil.which("fc-list"):
        return None
    listed = subprocess.run(["fc-list", ":", "family"], capture_output=True, text=True).stdout
    names = {name.strip() for line in listed.splitlines() for name in line.split(",")}
    for family in ("DejaVu Sans Mono", "CaskaydiaMono Nerd Font Mono", "Liberation Mono", "Noto Sans Mono"):
        if family in names:
            return family
    return None


def advanced():
    desk.key("ctrl+comma")
    click(210, 92)  # Search Settings, in the pinned 1024×700 window.
    desk.type("Advanced font settings")
    desk.key("Return")
    time.sleep(.3)


server = subprocess.Popen(["rex", "server", "run", "--listen", os.environ["REX_SERVER"],
                           "--restore=false", "--config", "/dev/null", "--state-dir", str(work / "server")],
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
desk = peer = None
try:
    print("Artifacts:", work, flush=True)
    wait(lambda: (work / "rex.sock").exists(), "private server did not start")
    sid, block = accept.session("M2.6 private metrics")
    desk = accept.Desktop()
    # What a launch with each family tells the server, before the window under test opens.
    families = [family for family in ("Inter", installed_mono()) if family]
    launched = {family: launch_grid(family) for family in families}
    print("Launch grids:", launched, flush=True)
    config = accept.pin_layout(work / "workspace.json", sidebar_open=False, font_family="IBM Plex Mono",
                              terminal={"cursor_style": "bar", "cursor_force": True})
    log = (work / "client.log").open("w")
    app, window = desk.launch(sid, config, size="1024x700", log=log)
    wait(lambda: size()["columns"] == 112, "default IBM Plex grid was not 112 columns")
    plain = size()
    assert plain["rows"] == 30, plain
    print("PASS default grid", plain, flush=True)
    assert pty_grid() == (112, 30), pty_grid()
    for family in families:
        assert launched[family] != (112, 30), f"{family} has IBM Plex Mono's grid: nothing to tell apart"
        choose_font(family)
        wait(lambda: grid() == launched[family],
             f"the open pane was not told the grid a launch with {family} gets: {grid()} for {launched[family]}")
        assert size()["owner"] == plain["owner"], "the font change moved size ownership"
        assert pty_grid() == launched[family], (pty_grid(), launched[family])
        desk.capture(window, "live-family-" + family.replace(" ", "-"))
        print("PASS live font change reaches the open pane and its PTY", family, launched[family], flush=True)
        choose_font("IBM Plex Mono")
        wait(lambda: grid() == (112, 30), f"returning to IBM Plex Mono left {grid()}")
        assert pty_grid() == (112, 30), pty_grid()
    print("PASS live font change back to IBM Plex Mono restores the launch grid", flush=True)
    advanced()
    desk.capture(window, "advanced-before")
    click(876, 246)  # Line height +; Return keeps using the focused control as it moves.
    desk.key("Return", "Return", "Return")
    wait(lambda: pref().get("line_height") == 20, "line height control did not save +20%")
    wait(lambda: size()["rows"] == 24, "owned terminal did not resize to 24 rows")
    tall = size()
    assert tall["columns"] == plain["columns"], tall
    print("PASS live +20% height changes owned rows only", tall, flush=True)
    # The % segment beside the spacing value, 15 pt lower because the preview has taller rows.
    click(743, 310)
    wait(lambda: pref().get("spacing_unit") == "percent", "spacing unit did not become Percent")
    click(876, 310)
    desk.key("Return", "Return", "Return")
    wait(lambda: pref().get("spacing") == 20, "spacing control did not save +20%")
    wait(lambda: size()["columns"] == 93, "owned terminal did not resize to 93 columns")
    wide = size()
    assert wide["rows"] == 24, wide
    desk.capture(window, "advanced-metrics-20")
    print("PASS live +20% spacing changes owned columns", wide, flush=True)

    # A second, persistent control client takes ownership. The window never loses/gains
    # focus, and Settings input is not terminal typing: changing a preference cannot claim it.
    peer = contract.Control(name="m26-other-owner", log_requests=False)
    for method, payload in [
        ("session.attach", {"session_id": sid}),
        ("session.own_block", {"session_id": sid, "block_id": block}),
    ]:
        reply = peer.call(method, payload)
        assert "error" not in reply, reply
    time.sleep(.3)
    unowned = size()
    assert unowned["owner"] != wide["owner"], "peer did not take ownership"
    click(876, 261)  # Line height + to 25%, while another client owns the pane.
    wait(lambda: pref().get("line_height") == 25, "unowned local preference did not save")
    time.sleep(.6)
    assert size() == unowned, (size(), unowned)
    print("PASS unowned preference changes do not resize or reclaim ownership", flush=True)
    desk.capture(window, "advanced-unowned")
    (work / "results.json").write_text(json.dumps({"default": plain, "height20": tall, "spacing20": wide,
                                                   "unowned": size(), "preferences": pref()}, indent=2))
    # Restore +20% locally, then close Settings. Only explicit PTY input reclaims ownership.
    click(784, 264)
    wait(lambda: pref().get("line_height") == 20, "restore +20% failed")
    desk.key("Escape", "Escape", "Escape")
    ready, received = work / "raw-ready", work / "mouse.bin"
    program = work / "mouse.py"
    program.write_text("import sys,tty,termios,select,time\n"
                      "old=termios.tcgetattr(0); tty.setraw(0)\n"
                      "print('\\x1b[2J\\x1b[H┌─────────┐ ██\\r\\n│ 世界 é  │\\r\\n└─────────┘\\r\\n\\x1b[2 q\\x1b[?1000h\\x1b[?1006h',end='',flush=True)\n"
                      + f"open({str(ready)!r},'w').close()\n"
                      "data=b''; until=time.monotonic()+3\n"
                      "while time.monotonic()<until:\n"
                      " if select.select([0],[],[],.05)[0]: data+=__import__('os').read(0,4096)\n"
                      "print('\\x1b[?1000l\\x1b[?1006l',end='',flush=True)\n"
                      "termios.tcsetattr(0,termios.TCSANOW,old)\n"
                      + f"open({str(received)!r},'wb').write(data)\n")
    accept.api("block.event", session_id=sid, block_id=block,
               event={"type": "paste", "payload": {"text": "python3 " + str(program)}})
    desk.key("Return")
    wait(ready.exists, "raw program did not start")
    wait(lambda: size()["owner"] == wide["owner"], "explicit input did not reclaim ownership")
    x0, y0 = accept.grid_origin()
    desk.x("mousemove", "--window", window, round(x0 + 20.5 * 10.8), round(y0 + 3.5 * 26))
    desk.x("click", 1)
    desk.capture(window, "grid-metrics-20-forced-bar")
    wait(received.exists, "raw program did not finish")
    assert received.read_bytes() == b"\x1b[<0;21;4M\x1b[<0;21;4m", received.read_bytes()
    print("PASS real PTY mouse reports use the adjusted cell geometry", flush=True)
    # Selection uses those same cells; copy-on-selection/PRIMARY stay off.
    desk.x("mousemove", "--window", window, round(x0 + 2.1 * 10.8), round(y0 + 1.5 * 26))
    desk.x("mousedown", 1)
    desk.x("mousemove", "--window", window, round(x0 + 5 * 10.8), round(y0 + 1.5 * 26))
    desk.x("mousemove", "--window", window, round(x0 + 9.8 * 10.8), round(y0 + 1.5 * 26))
    desk.x("mouseup", 1)
    desk.capture(window, "grid-metrics-20-selection")
    # The real installed-font catalog, not the headless list fixture. No choice is saved.
    desk.key("ctrl+comma")
    click(210, 92)
    desk.type("Terminal font")
    desk.key("Return", "Tab", "Tab", "Return")
    desk.capture(window, "font-picker-real-normal")
    desk.key("Tab")  # All fonts
    desk.capture(window, "font-picker-real-all")
    desk.x("windowsize", window, 640, 480)
    time.sleep(.4)
    desk.key("Escape", "Return")  # Reopen anchored to the minimum-size control.
    desk.capture(window, "font-picker-real-minimum")
    desk.key("Escape")
    assert json.loads(config.read_text())["font_family"] == "IBM Plex Mono"
    print("PASS native font picker captured at normal and minimum sizes without saving a choice", flush=True)
finally:
    if peer:
        peer.close()
    if desk:
        desk.close()
    server.terminate()
    server.wait(timeout=8)
