#!/usr/bin/env python3
"""Check that this computer's Rex shortcuts, modes and actions apply to a session on another host (#379).

Starts two disposable Rex servers (by default from /usr/bin/rex) under a fresh folder in
TMPDIR, each with its own HOME, XDG folders, state folder and config:

  laptop  on the default socket of the run's private XDG_RUNTIME_DIR, so the built client
          finds it as this computer's server with no setting;
  devbox  on a second private socket, standing in for another host.

The built client (REX_BIN, default target/release/rex-rune) runs on a private Xvfb with a
private workspace.json naming both, showing a session that exists on devbox only. Real keys
are sent with xdotool and every result is read back from the servers:

  1. devbox has no config file: laptop's prefix sequence and exclusive mode work there,
     and laptop's custom actions run for devbox's session, by key and from Commands, with
     their calls made on devbox (a split, rex.exec.session, and a refused method that
     fails in Lua with a clear error);
  2. devbox gets a config, which the client reloads from Commands ("Reload devbox's Rex
     config"): its binding on a free key runs devbox's own action, a key both bind does what
     laptop's config says, and the built-in defaults still work. Copy config file path
     copies each server's reported path, by its own Commands row, and laptop's config is
     changed and reloaded from its own row ("Reload this computer's Rex config");
  3. laptop is stopped: devbox keeps its own keys, the client stays up and starts nothing;
     laptop is started again and its keys come back;
  4. with the switch off in workspace.json, devbox has only its own keys.

Throughout, laptop has no sessions and no server process appears that the run did not start.
The person's own Rex server, socket, settings and sessions are never touched. Everything the
run made is removed when it ends.

    python3 scripts/local-keymap-private.py [--rex PATH] [--tmp DIR] [--out DIR]

Requires Xvfb, openbox, xdotool, ImageMagick's import and Python's tkinter (to read the
private display's clipboard). --out keeps the log and captures.
"""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import tkinter

ROOT = Path(__file__).resolve().parent.parent
SHELL = {"block": {"flavor": "com.superlogical.terminal.shell"}}

LAPTOP = r"""
rex.bind("ctrl+a>c", "client.tab.new")
rex.bind("ctrl+g", "client.tab.new")
rex.bind("ctrl+shift+m", "client.mode.enter", {name="laptop"})
rex.mode("laptop", {exclusive=true})
rex.bind("laptop/n", "client.tab.new")

local function label(ctx, text)
  rex.call("session.set_label", {session_id=ctx.session_id, label=text})
end
local function words(err)
  if type(err) == "table" then return tostring(err.message or err.code) end
  return tostring(err)
end
rex.action{name="home_split", title="Home split", run=function(ctx)
  local _, err = rex.call("session.new_split", {session_id=ctx.session_id,
    anchor_id=ctx.block_id, direction="horizontal", side="after", focus=true,
    layout={block={flavor="com.superlogical.terminal.shell"}}})
  if err then error(words(err)) end
  label(ctx, "split-for-" .. tostring(ctx.server))
end}
rex.action{name="home_exec", title="Home exec", run=function(ctx)
  local r, err = rex.exec.session({"echo", "relayed"}, {block=ctx.block_id, timeout=6})
  label(ctx, "exec-" .. ((r and r.ok and r.output) or ("failed " .. words(err))))
end}
rex.action{name="home_refused", title="Home refused", run=function(ctx)
  local _, err = rex.call("hosts.remove", {host_id="nothing"})
  local clear = err ~= nil and string.find(words(err), "does not make hosts.remove", 1, true)
  label(ctx, clear and "refused-clearly" or ("refused-unclear " .. words(err)))
end}
rex.bind("ctrl+alt+s", "home_split")
rex.bind("ctrl+alt+x", "home_exec")
rex.bind("ctrl+alt+r", "home_refused")
"""

# What laptop's config gains before the client reloads it from Commands.
LAPTOP_RELOADED = LAPTOP + 'rex.bind("ctrl+alt+n", "client.tab.new")\n'

DEVBOX = r"""
local function label(name, text)
  rex.action{name=name, title=name, run=function(ctx)
    rex.call("session.set_label", {session_id=ctx.session_id, label=text})
  end}
end
label("devbox_free", "devbox-free")
label("devbox_shared", "devbox-shared")
rex.bind("ctrl+j", "devbox_free")
rex.bind("ctrl+g", "devbox_shared")
"""


def wait(predicate, description, timeout=12):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return
        time.sleep(0.1)
    raise AssertionError(description)


class Server:
    """One disposable Rex server with its own HOME, XDG folders, state and config."""

    def __init__(self, rex, root, name, socket):
        self.rex, self.name, self.socket = rex, name, socket
        self.base = root / name
        self.base.mkdir(mode=0o700)
        self.endpoint = f"unix://{socket}"
        self.config = self.base / "init.lua"
        self.env = {key: os.environ[key] for key in ("PATH", "LANG") if key in os.environ}
        for key in ("HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME",
                    "XDG_DATA_HOME", "XDG_RUNTIME_DIR"):
            folder = self.base / key.lower()
            folder.mkdir(mode=0o700)
            self.env[key] = str(folder)
        self.env["SHELL"] = "/bin/sh"
        self.env["PS1"] = "$ "
        self.process = None
        self.started = []

    def start(self):
        self.socket.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        log = (self.base / "server.log").open("a")
        self.process = subprocess.Popen([
            str(self.rex), "server", "run", "--listen", self.endpoint, "--restore=false",
            "--config", str(self.config), "--state-dir", str(self.base / "state"),
        ], cwd=self.base, env=self.env, stdout=log, stderr=subprocess.STDOUT,
            start_new_session=True)
        self.started.append(self.process.pid)
        wait(lambda: self.socket.is_socket() or self.process.poll() is not None,
             f"{self.name} did not start")
        assert self.process.poll() is None, f"{self.name} exited at start"

    def stop(self):
        if self.process is None:
            return
        if self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()
        try:
            os.killpg(self.process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        self.process = None

    def api(self, method, **payload):
        return json.loads(subprocess.check_output(
            [str(self.rex), "--autostart=false", "--server", self.endpoint, "api", "call",
             method, json.dumps(payload)], env=self.env, text=True, timeout=30))

    def sessions(self):
        return self.api("session.list").get("sessions") or []

    def app_clients(self):
        clients = self.api("client.list").get("clients") or []
        return [c for c in clients if (c.get("info") or {}).get("kind") == "app"
                and c.get("connection_state") != "lost"]


def servers_under(root):
    """Every process started from the run's folder that is a Rex server."""
    found = set()
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            words = (entry / "cmdline").read_bytes().split(b"\0")
        except OSError:
            continue
        if b"server" in words and b"run" in words and any(str(root).encode() in w for w in words):
            found.add(int(entry.name))
    return found


def run(rex, binary, parent, out):
    for tool in ("Xvfb", "openbox", "xdotool", "import"):
        assert shutil.which(tool), f"{tool} required"
    root = Path(tempfile.mkdtemp(prefix="rex-local-keymap-", dir=parent)).resolve()
    passed = []

    def ok(what):
        passed.append(what)
        print("PASS", what, flush=True)

    # The client's own private folders. Its XDG_RUNTIME_DIR decides which socket is "this
    # user's own": laptop listens exactly there.
    client = {}
    for key in ("HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME",
                "XDG_RUNTIME_DIR"):
        folder = root / "client" / key.lower()
        folder.mkdir(mode=0o700, parents=True)
        client[key] = str(folder)
    for name in list(os.environ):
        if name.startswith(("REX_", "HERDR_", "XDG_")) or name in (
                "DBUS_SESSION_BUS_ADDRESS", "DISPLAY", "WAYLAND_DISPLAY", "SSH_AUTH_SOCK"):
            del os.environ[name]
    os.environ.update(client, REX_CAPTURE_OUT=str(out or root / "captures"), REX_BIN=str(binary))
    spec = importlib.util.spec_from_file_location("accept", ROOT / "scripts/rune-acceptance-x11.py")
    accept = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(accept)

    laptop = Server(rex, root, "laptop", Path(client["XDG_RUNTIME_DIR"]) / "rex/server.sock")
    devbox = Server(rex, root, "devbox", root / "devbox/rex.sock")
    desk = None
    board = None
    window = None
    try:
        laptop.config.write_text(LAPTOP)
        # devbox has no config file at all: the issue's case.
        laptop.start()
        devbox.start()
        expected = {laptop.process.pid, devbox.process.pid}
        ids = [s.api("server.status").get("host_id") for s in (laptop, devbox)]
        print("Rex", laptop.api("server.version").get("rex_version"), flush=True)
        assert ids[0] and ids[0] != ids[1], f"the two servers must differ in host_id: {ids}"
        sid = devbox.api("session.create", label="remote",
                         initial_windows=[{"window_label": "Shell", "layout": SHELL}])["session_id"]

        def view():
            return devbox.api("session.view", session_id=sid)

        def tabs():
            return len(view()["windows"])

        def block():
            current = view()
            return next(w for w in current["windows"]
                        if w["window_id"] == current["active_window_id"])["focused_block_id"]

        def panes():
            current = view()
            window = next(w for w in current["windows"]
                          if w["window_id"] == current["active_window_id"])
            return sum(len(layer.get("blocks") or []) for layer in window.get("layers") or [])

        def text():
            return devbox.api("com.superlogical.terminal.format", session_id=sid, block_id=block(),
                              args={"format": "text", "trim": True, "unwrap": True})["content"]

        def new_tab(strokes, what):
            before = tabs()
            desk.key(*strokes)
            wait(lambda: tabs() == before + 1, what)
            ok(what)

        def no_new_tab(strokes, what):
            before = tabs()
            desk.key(*strokes)
            time.sleep(1.0)
            assert tabs() == before, what
            ok(what)

        def launch(off=False):
            settings = {
                "hosts": [{"label": "laptop", "endpoint": laptop.endpoint},
                          {"label": "devbox", "endpoint": devbox.endpoint}],
            }
            if off:
                settings["local_rex_config"] = False
            workspace = root / "workspace.json"
            workspace.write_text(json.dumps(settings))
            log = (root / "client.log").open("a")
            app = subprocess.Popen(
                [str(binary), "--endpoint", devbox.endpoint, "--session", sid,
                 "--config", str(workspace), "--window-size", "1200x800"],
                env=desk.env, stdout=log, stderr=subprocess.STDOUT)
            desk.apps.append(app)
            found = desk.x("search", "--sync", "--pid", app.pid)
            desk.x("windowmove", found, 0, 0)
            desk.x("windowfocus", found)
            wait(lambda: len(devbox.app_clients()) == 1, "the client did not attach to devbox")
            return app, found

        def command(words):
            """Choose the Commands row these words find first."""
            desk.key("ctrl+shift+p")
            time.sleep(0.8)
            desk.type(words)
            time.sleep(0.5)
            desk.key("Return")

        def clipboard():
            board.update()
            try:
                return board.selection_get(selection="CLIPBOARD")
            except tkinter.TclError:
                return None

        def quit_client(app):
            accept.stop_owned(app)
            wait(lambda: not devbox.app_clients(), "the client did not leave devbox")

        desk = accept.Desktop("1280x900")
        board = tkinter.Tk(screenName=desk.display)
        board.withdraw()
        app, window = launch()
        wait(lambda: len(laptop.app_clients()) == 1, "the client did not attach to laptop")
        time.sleep(1.5)

        # 1. The issue's case: devbox has no config, laptop's keys work in its session.
        new_tab(["ctrl+a", "c"], "laptop's prefix sequence makes a tab in devbox's session")
        desk.key("ctrl+shift+m")
        new_tab(["n"], "laptop's mode binds a key in devbox's session")
        desk.key("x", "Escape")
        desk.type("echo MARK")
        desk.key("Return")
        wait(lambda: "MARK" in text(), "the terminal did not take input after the mode")
        assert "xecho" not in text(), "an exclusive mode let an unbound key through"
        ok("laptop's exclusive mode takes unbound keys and Escape leaves it")
        desk.capture(window, "1-no-host-config")

        # 1b. laptop's custom actions run for devbox's session, their calls made on devbox.
        before = panes()
        desk.key("ctrl+alt+s")
        wait(lambda: panes() == before + 1, "laptop's action did not split devbox's pane")
        wait(lambda: view().get("label") == "split-for-devbox",
             f"the action did not see devbox as its server: {view().get('label')}")
        ok("laptop's custom action splits a pane in devbox's session")
        desk.key("ctrl+alt+x")
        wait(lambda: view().get("label") == "exec-relayed",
             f"rex.exec.session did not run on devbox: {view().get('label')}", 20)
        ok("rex.exec.session in laptop's action runs on devbox through the relay")
        desk.key("ctrl+alt+r")
        wait(lambda: view().get("label", "").startswith("refused-"),
             "the refused action did not finish")
        assert view().get("label") == "refused-clearly", view().get("label")
        ok("a refused method fails in Lua with a clear error")
        before = panes()
        desk.key("ctrl+shift+p")
        time.sleep(0.8)
        desk.type("Home split")
        time.sleep(0.5)
        desk.key("Return")
        wait(lambda: panes() == before + 1, "Commands did not run laptop's action")
        ok("Commands runs laptop's action for devbox's session")
        assert laptop.sessions() == [], "a session was created on laptop"
        ok("laptop's actions created no session on laptop")
        desk.capture(window, "1b-home-actions")

        # 2. devbox gets a config of its own, which the client asks devbox to reload. Until
        # it does, Ctrl J is the terminal's own key (a newline), so pressing it does no harm.
        devbox.config.write_text(DEVBOX)
        time.sleep(1.5)
        desk.key("ctrl+j")
        time.sleep(1.5)
        assert view().get("label") != "devbox-free", "devbox's config applied before a reload"
        command("Reload devbox's Rex config")
        # The client hears of the new config a moment later.
        for _ in range(5):
            time.sleep(1.0)
            desk.key("ctrl+j")
            time.sleep(0.5)
            if view().get("label") == "devbox-free":
                break
        assert view().get("label") == "devbox-free", \
            "devbox's own action did not run from its free key"
        ok("Reload devbox's Rex config, from Commands, reloads devbox's config")
        ok("devbox's binding on a free key runs devbox's own action on devbox")
        time.sleep(1.5)
        new_tab(["ctrl+g"], "a key both configs bind does what laptop's says")
        time.sleep(0.5)
        assert view().get("label") == "devbox-free", "devbox's binding also ran on the shared key"
        ok("devbox's binding on the shared key did not run")
        new_tab(["ctrl+a", "c"], "laptop's prefix sequence still works over devbox's config")
        new_tab(["ctrl+shift+t"], "a built-in default still works over both configs")
        before = panes()
        desk.key("ctrl+shift+d")
        wait(lambda: panes() == before + 1, "the built-in Split right did not split")
        ok("a built-in default with arguments still works over both configs")
        desk.capture(window, "2-host-config")

        # 2b. Copy config file path, for each server by its own row: the path it reported.
        for words, server in (("Copy devbox's config file path", devbox),
                              ("Copy this computer's config file path", laptop)):
            board.clipboard_clear()
            board.clipboard_append("unchanged")
            board.update()
            command(words)
            wait(lambda: clipboard() == str(server.config),
                 f"{words} copied {clipboard()!r}, not {server.config}")
            ok(f"{words} copies {server.name}'s reported config path")
        # Reload this computer's Rex config: laptop's new key works only after its row.
        laptop.config.write_text(LAPTOP_RELOADED)
        time.sleep(1.5)
        no_new_tab(["ctrl+alt+n"], "laptop's new key does nothing before a reload")
        command("Reload this computer's Rex config")
        before = tabs()
        for _ in range(5):
            time.sleep(1.0)
            desk.key("ctrl+alt+n")
            time.sleep(0.5)
            if tabs() > before:
                break
        assert tabs() == before + 1, "laptop's new key did not work after its reload"
        ok("Reload this computer's Rex config, from Commands, reloads laptop's config")
        assert laptop.sessions() == [], "a session was created on laptop"
        desk.capture(window, "2b-reload-and-copy")

        # 3. laptop stops: its keys go, devbox's stay, and nothing starts it again. Its
        # sessions are counted first: the restart below begins with none, whatever happened.
        assert laptop.sessions() == [], "a session was created on laptop"
        ok("laptop has no sessions before it is stopped")
        laptop.stop()
        time.sleep(1.0)
        desk.key("ctrl+g")
        wait(lambda: view().get("label") == "devbox-shared",
             "devbox's own binding did not take the shared key back")
        ok("with laptop stopped, the shared key is devbox's again")
        time.sleep(6.0)
        assert app.poll() is None, "the client exited when laptop stopped"
        assert servers_under(root) == {devbox.process.pid}, "something started a server"
        assert len(devbox.app_clients()) == 1, "the client left devbox"
        ok("the client stayed attached to devbox and started nothing")
        laptop.start()
        expected.add(laptop.process.pid)
        wait(lambda: len(laptop.app_clients()) == 1, "the client did not come back to laptop", 30)
        time.sleep(2.0)
        new_tab(["ctrl+a", "c"], "laptop's keys are back after it was started again")
        new_tab(["ctrl+g"], "and the shared key is laptop's again")
        assert laptop.sessions() == [], "a session was created on laptop"
        ok("laptop has no sessions")

        # 4. Off: devbox has only its own keys.
        quit_client(app)
        devbox.api("session.set_label", session_id=sid, label="remote")
        app, window = launch(off=True)
        wait(lambda: len(laptop.app_clients()) == 1, "the client did not attach to laptop")
        time.sleep(1.5)
        desk.type("cat -v")
        desk.key("Return")
        no_new_tab(["ctrl+a", "c"], "with the switch off, laptop's sequence is not a shortcut")
        wait(lambda: "^Ac" in text(), "the prefix did not reach the terminal as typed")
        ok("and its keys reach devbox's terminal")
        desk.key("ctrl+c")
        desk.key("ctrl+g")
        wait(lambda: view().get("label") == "devbox-shared",
             "devbox's own binding did not run with the switch off")
        ok("with the switch off, the shared key is devbox's")
        desk.capture(window, "4-switch-off")

        assert laptop.sessions() == [], "a session was created on laptop"
        assert [s["session_id"] for s in devbox.sessions()] == [sid], "devbox's sessions changed"
        assert servers_under(root) == {laptop.process.pid, devbox.process.pid}
        assert set(laptop.started + devbox.started) == expected
        ok("no session was created on laptop and no server was started by the client")
        print(f"PASS local keymap acceptance ({len(passed)} checks)", flush=True)
    except BaseException:
        if desk is not None and window is not None:
            try:
                desk.capture(window, "failure")
            except Exception:
                pass
        for name in ("client.log", "laptop/server.log", "devbox/server.log"):
            path = root / name
            if path.exists():
                print(f"--- {name}\n{path.read_text()[-3000:]}", file=sys.stderr)
        raise
    finally:
        if board is not None:
            board.destroy()
        if desk is not None:
            desk.close()
        laptop.stop()
        devbox.stop()
        shutil.rmtree(root, ignore_errors=True)
    assert not root.exists(), f"{root} was not removed"
    print(f"removed {root}", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--rex", type=Path, default=Path("/usr/bin/rex"),
                        help="the Rex executable to run the two disposable servers from")
    parser.add_argument("--tmp", type=Path, default=Path(tempfile.gettempdir()),
                        help="where the run's private folder goes (default: TMPDIR)")
    parser.add_argument("--out", type=Path, help="keep captures here")
    args = parser.parse_args()
    binary = Path(os.environ.get("REX_BIN", ROOT / "target/release/rex-rune")).resolve(strict=True)
    out = args.out.resolve() if args.out else None
    run(args.rex.resolve(strict=True), binary, args.tmp.resolve(strict=True), out)
