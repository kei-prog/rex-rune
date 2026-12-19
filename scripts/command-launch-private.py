#!/usr/bin/env python3
"""Verify command launching (#311) through the production host worker on a disposable server.

Build `cargo build --locked --no-default-features --example command_launch_probe`, then run
`scripts/command-launch-private.py <probe> <rex>`. The Rex executable runs as a private server
(`server run --listen unix://… --restore=false`, an empty config, its own state folder) under
a private HOME and XDG folders in TMPDIR, with nothing else from the environment but PATH.
Every query names that socket with `--autostart=false`. The server is stopped by its PID and
the folder removed. No default Rex, socket, session or display is used.

Checked: a held `--exec` with `--title` and a relative `--dir` runs its arguments word for
word in that folder and keeps its terminal after it exits; without `--hold` the terminal and
tab close and the empty session stays (the probe drives the host worker alone, which never
closes that session; Rex Rune's UI does, see #454), and a title's control characters become
spaces; a missing `--dir` falls back to home; each launch creates exactly one session, also
across a reconnect.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time


class Server:
    def __init__(self, rex, root):
        self.rex = rex
        self.root = root
        self.socket = root / "rex.sock"
        self.endpoint = f"unix://{self.socket}"
        self.env = {"PATH": os.environ.get("PATH", "/usr/bin:/bin")}
        for key in ("HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME",
                    "XDG_RUNTIME_DIR", "TMPDIR"):
            folder = root / key.lower()
            folder.mkdir(mode=0o700)
            self.env[key] = str(folder)
        config = root / "empty.lua"
        config.touch()
        self.log = root / "server.log"
        with self.log.open("w") as out:
            self.process = subprocess.Popen([
                rex, "server", "run", "--listen", self.endpoint, "--restore=false",
                "--config", str(config), "--state-dir", str(root / "rex-state"),
            ], cwd=root, env=self.env, stdout=out, stderr=subprocess.STDOUT)
        deadline = time.monotonic() + 10
        while not self.socket.is_socket():
            if self.process.poll() is not None or time.monotonic() >= deadline:
                # Never leave it running: the caller has no handle on it yet.
                self.stop()
                print(self.log.read_text())
                raise RuntimeError("the private server did not start")
            time.sleep(0.05)

    def rex_cli(self, *args):
        result = subprocess.run(
            [self.rex, "--autostart=false", "-S", self.endpoint, *args],
            cwd=self.root, env=self.env, check=True, capture_output=True, text=True, timeout=20,
        )
        return result.stdout

    def call(self, method, session=None, payload=None):
        args = ["api", "call", method]
        if session:
            args += ["-s", session]
        if payload is not None:
            args.append(json.dumps(payload))
        return json.loads(self.rex_cli(*args))

    def sessions(self):
        listed = json.loads(self.rex_cli("ls", "--json", "--short=false"))
        if isinstance(listed, dict):
            listed = listed.get("sessions", [])
        return {s.get("session_id") or s["id"]: s["label"] for s in listed or []}

    def stop(self):
        if self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()


def launch(probe, server, cwd, *args):
    before = server.sessions()
    out = subprocess.run([probe, server.endpoint, *args], cwd=cwd, env=server.env, check=True,
                         capture_output=True, text=True, timeout=60).stdout
    report = json.loads(out.strip().splitlines()[-1])
    after = server.sessions()
    created = set(after) - set(before)
    assert created == {report["session_id"]}, (before, after, report)
    assert report["sessions_before_reconnect"] == report["sessions_after_reconnect"] == len(after), report
    print(f"API {report['api_revision']}: created and selected {report['label']!r}, once across a reconnect: {args}")
    return report


def until(what, check, timeout=10):
    deadline = time.monotonic() + timeout
    while True:
        value = check()
        if value:
            return value
        if time.monotonic() >= deadline:
            raise AssertionError(f"timed out waiting for {what}")
        time.sleep(0.1)


def windows(server, session):
    return server.call("session.view", session).get("windows") or []


def capture(server, session):
    return server.rex_cli("capture", "-s", session)


def run(probe, rex):
    root = Path(tempfile.mkdtemp(prefix="rex-command-launch-")).resolve()
    server = None
    try:
        server = Server(rex, root)
        work = root / "work dir"
        work.mkdir()
        script = 'printf "pwd:%s\\n" "$(/bin/pwd -P)"; for a in "$@"; do printf "arg:%s\\n" "$a"; done; echo done'

        held = launch(probe, server, root, "--title=Launch Test", "--dir=work dir", "--hold",
                      "-e", "sh", "-c", script, "sh", "a b", "--", "--x")
        assert held["label"] == "Launch Test", held
        sid = held["session_id"]
        text = until("the held command's output", lambda: (t := capture(server, sid)) and "done" in t and t)
        for line in (f"pwd:{work}", "arg:a b", "arg:--", "arg:--x", "done"):
            assert line in text.splitlines(), (line, text)
        time.sleep(1)
        view = windows(server, sid)
        assert len(view) == 1 and view[0].get("label") == "Launch Test", view
        print(f"held: ran in {work} with its arguments word for word; tab 'Launch Test' kept after exit")

        quick = launch(probe, server, root, f"--dir={work}", "--title=a\nb\tc", "-e", "sh", "-c", "echo bye")
        assert quick["label"] == "a b c", quick
        qid = quick["session_id"]
        until("the unheld terminal to close", lambda: windows(server, qid) == [])
        assert qid in server.sessions()
        print("title with control characters sent as 'a b c'; unheld: terminal and tab closed after exit; the session stays, empty (the worker alone never closes it; the UI does, see #454)")

        home = server.env["HOME"]
        missing = launch(probe, server, root, "--title", "Fallback", "--hold",
                         "--dir", str(root / "missing"), "-e", "sh", "-c", script)
        mid = missing["session_id"]
        text = until("the fallback output", lambda: (t := capture(server, mid)) and "done" in t and t)
        assert f"pwd:{Path(home).resolve()}" in text.splitlines(), text
        print("missing --dir: started in the private home")
    except Exception:
        if server:
            print(server.log.read_text())
        raise
    finally:
        if server:
            server.stop()
        shutil.rmtree(root)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("probe", type=Path)
    parser.add_argument("rex", type=Path)
    args = parser.parse_args()
    run(args.probe.resolve(strict=True), args.rex.resolve(strict=True))
