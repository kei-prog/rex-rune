#!/usr/bin/env python3
"""Real X11 event/clipboard regression, isolated from the user's desktop.

Requires Xvfb, xdotool, xclip, rex and a built native binary (REX_BIN selects it, default
target/debug/rex-rune). REX_SERVER must explicitly name a disposable server; autostart is disabled
and the script exits without it. Creates/destroys only its own Rex session. The client runs with
its own HOME and XDG directories, no update check and a `tailscale` that finds no tailnet.
This validates XKB dead-key composition, not Wayland or a full input method editor.
Pastes wait until the private display's CLIPBOARD holds what was copied (read with xclip), so a
copy still on its way to the clipboard worker is never pasted early.
"""
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
import tempfile
import time

SCRIPTS = Path(__file__).resolve().parent
if str(SCRIPTS) not in sys.path:
    sys.path.insert(0, str(SCRIPTS))
from private_xvfb import start_xvfb

ROOT = SCRIPTS.parent
# Layout the pointer steps assume, pinned into the client's private workspace.json rather than
# inherited from its defaults: a single pane is full-bleed with no header
# row (pinned; by default it has one), and the grid
# starts PANE_PADDING in from the left and below the toolbar.
# At scale 1, 11.25 pt renders at 15 px and gives 9 x 21 px cells.
PANE_PADDING, TOOLBAR, FONT_SIZE, CELL = 8, 40, 11.25, (9, 21)


def cell_point(column, row, fx=0.5, fy=0.5):
    """Window pixel `fx`/`fy` of the way across a cell of the single-pane grid."""
    return (round(PANE_PADDING + (column + fx) * CELL[0]),
            round(TOOLBAR + PANE_PADDING + (row + fy) * CELL[1]))


def api(method, **payload):
    return json.loads(subprocess.check_output(
        ["rex", "--autostart=false", "--server", os.environ["REX_SERVER"],
         "api", "call", method, json.dumps(payload)], text=True, timeout=15))


def wait_for(predicate, message, timeout=5):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return
        time.sleep(0.05)
    raise AssertionError(message)


def screen(sid):
    block = api("session.view", session_id=sid)["windows"][0]["focused_block_id"]
    return api("com.superlogical.terminal.format", session_id=sid, block_id=block,
               args={"format": "text", "trim": True, "unwrap": True})["content"]


def run():
    if not os.environ.get("REX_SERVER"):
        raise SystemExit("Set REX_SERVER explicitly to a disposable Rex server")
    for tool in ("Xvfb", "xdotool", "xclip"):
        if not shutil.which(tool):
            raise SystemExit(f"{tool} required")
    label = f"rex-x11-smoke-{os.getpid()}"
    sid = api("session.create", label=label, initial_windows=[{
        "layout": {"block": {"flavor": "com.superlogical.terminal.shell"}}
    }])["session_id"]
    server = app = None
    try:
        with tempfile.TemporaryDirectory(prefix="rex-x11-") as directory:
            server, display = start_xvfb("1440x900x24", failure="Xvfb failed to start")
            env = dict(os.environ, DISPLAY=display, REX_RUNE_NO_UPDATE_CHECK="1")
            env.pop("WAYLAND_DISPLAY", None)
            for name in ("config", "state", "cache", "data"):
                env.pop(f"XDG_{name.upper()}_HOME", None)
            env["HOME"] = str(Path(directory) / "home")
            Path(env["HOME"]).mkdir()
            # Add host must not list, or check for Rex on, the machines of a real tailnet.
            stub = Path(directory) / "bin"
            stub.mkdir()
            (stub / "tailscale").write_text("#!/bin/sh\nexit 1\n")
            (stub / "tailscale").chmod(0o755)
            env["PATH"] = f"{stub}{os.pathsep}{env['PATH']}"
            config = Path(directory) / "workspace.json"
            config.write_text(json.dumps({"pane_padding": PANE_PADDING, "font_size": FONT_SIZE, "font_size_unit": "pt",
                                          "pane_header": "hidden"}))
            app = subprocess.Popen([
                os.environ.get("REX_BIN", str(ROOT / "target/debug/rex-rune")), "--session", sid,
                "--config", str(config), "--window-size", "1200x800"], env=env)

            def x(*args):
                return subprocess.check_output(["xdotool", *args], env=env, text=True, timeout=15).strip()

            window = x("search", "--sync", "--pid", str(app.pid))
            x("windowfocus", window)
            time.sleep(1)

            def key(stroke):
                # Rune samples modifier state at dispatch time. Keep modifiers
                # down until BOTH the terminal key press and release have been
                # dispatched, rather than xdotool's near-instant whole chord.
                *modifiers, leaf = stroke.split("+")
                held = "+".join(modifiers)
                if held:
                    x("keydown", held)
                    time.sleep(0.1)
                try:
                    x("keydown", leaf)
                    time.sleep(0.1)
                    x("keyup", leaf)
                    time.sleep(0.1)
                finally:
                    if held:
                        x("keyup", held)
                time.sleep(0.15)

            def text(value):
                x("type", "--clearmodifiers", "--delay", "8", value)
                time.sleep(0.15)

            def command(name):
                key("ctrl+shift+p")
                text(name)
                key("Return")

            def clipboard():
                # The private Xvfb's CLIPBOARD, never the desktop's. No owner yet reads as None.
                try:
                    result = subprocess.run(["xclip", "-selection", "clipboard", "-o"], env=env,
                                            capture_output=True, timeout=3)
                except subprocess.TimeoutExpired:
                    return None
                return result.stdout.decode(errors="replace") if result.returncode == 0 else None

            def copied(expected, message):
                # The app hands a copy to its clipboard worker; paste only once X11 has it.
                wait_for(lambda: clipboard() == expected, f"{message} (expected {expected!r})")

            text("echo X11_NATIVE_INPUT_OK")
            key("Return")
            text("echo X11_DEAD_KEY_")
            key("dead_tilde")
            key("space")
            text("_OK")
            key("Return")
            # Use a native field as a real X11 clipboard source, then paste into
            # the terminal. The rename is cancelled, so the session stays named.
            command("Rename session")
            key("ctrl+a")
            text("echo X11_CLIPBOARD_OK")
            key("ctrl+a")
            key("ctrl+c")
            copied("echo X11_CLIPBOARD_OK", "The rename field's copy never reached the clipboard")
            key("Escape")
            key("ctrl+shift+v")
            # The paste reads the clipboard on its own time: run the line only once it is whole.
            wait_for(lambda: any(line.endswith("echo X11_CLIPBOARD_OK") for line in screen(sid).splitlines()),
                     "The paste never reached the prompt")
            key("Return")
            wait_for(lambda: "X11_CLIPBOARD_OK" in screen(sid).splitlines(),
                     "The pasted command did not run")
            before_clear = screen(sid)
            assert "X11_NATIVE_INPUT_OK" in before_clear.splitlines(), before_clear
            assert "X11_DEAD_KEY_~_OK" in before_clear.splitlines(), before_clear
            assert "X11_CLIPBOARD_OK" in before_clear.splitlines(), before_clear
            key("ctrl+comma")  # Settings, focused on its section list
            original_size = json.loads(config.read_text())["font_size"]
            key("Down")
            key("Return")  # Terminal
            key("Tab")
            key("Tab")
            key("Tab")
            key("Tab")
            key("Tab")
            key("Tab")  # Back, Close, family picker, font style, font smaller, font larger
            key("Return")
            assert json.loads(config.read_text())["font_size"] == original_size + 1
            key("shift+Tab")
            key("Return")
            assert json.loads(config.read_text())["font_size"] == original_size
            key("Escape")
            command("Close pane")
            key("Return")  # Visible default is Keep running.
            assert api("session.view", session_id=sid)["windows"], "Default confirmation closed the terminal"
            text("printf '\\033[2J\\033[HPOINTER_COPY_OK!\\n'")
            key("Return")
            time.sleep(0.3)
            # A single pane is full-bleed, with 9 px cells at 11.25 pt (15 logical px). Ghostty starts a
            # selection in the cell under the pointer only before 60% of its width, and includes
            # a dragged-over cell only past that same threshold (5 px). Start 2 px into the
            # first column (P). End 3 px into the following ! (column 15), below its threshold,
            # so the exact pasted line includes K but not the ! sentinel.
            x("mousemove", "--window", window, *map(str, cell_point(0, 0, fx=2 / 9)))
            x("mousedown", "1")
            time.sleep(0.1)
            x("mousemove", "--window", window, *map(str, cell_point(15, 0, fx=3 / 9)))
            time.sleep(0.1)
            x("mouseup", "1")
            key("ctrl+shift+c")
            copied("POINTER_COPY_OK", "The pointer selection's copy never reached the clipboard")
            text("echo ")
            key("ctrl+shift+v")
            wait_for(lambda: any(line.endswith("echo POINTER_COPY_OK") for line in screen(sid).splitlines()),
                     "The pointer copy's paste never reached the prompt")
            key("Return")
            # With no tailnet to list, the only row is the endpoint form.
            command("Add host")
            time.sleep(0.5)
            key("Return")
            text("Unavailable test host")
            key("Tab")
            text(f"unix://{directory}/missing.sock")
            key("Return")
            wait_for(lambda: any(h["label"] == "Unavailable test host"
                                for h in json.loads(config.read_text())["hosts"]),
                     "Enter/Tab form submission failed")
            key("ctrl+shift+b")
            time.sleep(0.6)  # the sidebar slides in
            x("mousemove", "--window", window, "29", "152")
            x("click", "1")
            time.sleep(0.15)
            assert "Unavailable test host" in x("getwindowname", window), "Host disclosure changed the active host"
            x("click", "1")
            key("ctrl+k")
            text(label)
            key("Return")
            time.sleep(0.5)
            view = api("session.view", session_id=sid)
            block = view["windows"][0]["focused_block_id"]
            output = api("com.superlogical.terminal.format", session_id=sid,
                         block_id=block, args={"format": "text", "trim": True, "unwrap": True})["content"]
            lines = output.splitlines()
            assert lines.count("POINTER_COPY_OK!") == 1, "Pointer source missing or copied the ! sentinel:\n" + output
            assert lines.count("POINTER_COPY_OK") == 1, "Pointer selection/copy failed:\n" + output
            assert view["label"] == label, "Cancelled rename changed the session"
            # A raw PTY observer enables Kitty event reporting. The terminal key must include
            # its release, every key consumed by local UI must stay out of the PTY, and each
            # modified key must arrive distinct from its unmodified form.
            observer = ROOT / "tools/kitty-keys.py"
            result = Path(directory) / "keys.bin"
            ready = Path(directory) / "ready"
            text(f"python3 {shlex.quote(str(observer))} {shlex.quote(str(ready))} "
                 f"{shlex.quote(str(result))} 30")
            key("Return")
            wait_for(ready.exists, "Raw key observer did not start")
            key("a")  # terminal press and release
            command("Rename session")
            key("Escape")
            key("ctrl+shift+space")
            key("Escape")
            # Tab, Enter and Backspace report no release in this mode; bare modifiers send nothing.
            modified = [
                ("Tab", b"\t"),
                ("shift+Tab", b"\x1b[9;2u"),
                ("Return", b"\r"),
                ("shift+Return", b"\x1b[13;2u"),
                ("ctrl+Return", b"\x1b[13;5u"),
                ("alt+Return", b"\x1b[13;3u"),
                ("space", b" \x1b[32;1:3u"),
                ("shift+space", b"\x1b[32;2u\x1b[32;2:3u"),
                ("shift+Up", b"\x1b[1;2:1A\x1b[1;2:3A"),
                ("ctrl+Left", b"\x1b[1;5:1D\x1b[1;5:3D"),
                ("alt+Right", b"\x1b[1;3:1C\x1b[1;3:3C"),
                ("shift+Home", b"\x1b[1;2:1H\x1b[1;2:3H"),
                ("ctrl+End", b"\x1b[1;5:1F\x1b[1;5:3F"),
                ("shift+BackSpace", b"\x1b[127;2u"),
                ("ctrl+Delete", b"\x1b[3;5~\x1b[3;5:3~"),
                ("alt+Prior", b"\x1b[5;3~\x1b[5;3:3~"),
                ("shift+a", b"A\x1b[97;2:3u"),
            ]
            for stroke, _ in modified:
                key(stroke)
            key("ctrl+shift+Return")  # Zoom, a workspace shortcut
            key("shift+Prior")  # local scrollback
            wait_for(result.exists, "Raw key observer did not finish", timeout=35)
            keys = result.read_bytes()
            expected = b"a\x1b[97;1:3u" + b"".join(sent for _, sent in modified)

            def events(stream):
                return [b"\x1b" + part if i else part
                        for i, part in enumerate(stream.split(b"\x1b"))]
            assert keys == expected, ("Raw Kitty key stream differs:\n  expected "
                                      f"{events(expected)}\n  got      {events(keys)}")
            print("PASS X11 native Enter/Tab, terminal input, clipboard copy/paste, pointer selection/copy, dialog keyboard/default action, host disclosure, add-host form and session switcher")
            print("PASS terminal key releases arrive and local UI keys stay out of the raw Kitty-reporting PTY")
            print("PASS modified terminal keys stay distinct in the raw Kitty-reporting PTY")
    finally:
        for process in (app, server):
            if process:
                process.terminate()
                process.wait(timeout=10)
        api("session.destroy", session_id=sid)


if __name__ == "__main__":
    run()
