#!/usr/bin/env python3
"""Check that two Rex Rune clients keep their own active tabs on one session (#237).

Starts a disposable Rex server (by default /usr/bin/rex) on a private socket, with its own
HOME, XDG folders, state folder and empty config under a fresh folder in TMPDIR, and drives
two production host workers through `examples/independent_tabs_probe.rs` against it. The
person's own Rex server, socket, settings and sessions are never touched. Everything the run
made is removed when it ends, and the run fails if any process it started is still alive.

    python3 scripts/independent-tabs-private.py [--rex PATH] [--probe PATH]

Use --transfer 21, 22 or 41 to check tab transfers between two sessions instead.
The server must support the requested revision. Each invocation starts fresh.

Without --probe, builds the example with `cargo build --locked --no-default-features`.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parent.parent


def build_probe():
    command = [
        "cargo", "build", "--locked", "--no-default-features",
        "--example", "independent_tabs_probe", "--message-format=json",
    ]
    if shutil.which("nice"):
        command = ["nice", "-n", "19", *command]
    built = subprocess.run(command, cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True)
    for line in built.stdout.splitlines():
        message = json.loads(line)
        if (message.get("reason") == "compiler-artifact"
                and message.get("target", {}).get("name") == "independent_tabs_probe"
                and message.get("executable")):
            return Path(message["executable"])
    raise RuntimeError("cargo did not report the probe executable")


def processes_in(root):
    """Processes whose working folder is inside the run's folder."""
    found = []
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit() or int(entry.name) == os.getpid():
            continue
        try:
            cwd = os.readlink(entry / "cwd")
        except OSError:
            continue
        if cwd == str(root) or cwd.startswith(f"{root}/"):
            found.append(int(entry.name))
    return found


def run(probe, rex, parent, transfer=None):
    root = Path(tempfile.mkdtemp(prefix="rex-independent-tabs-", dir=parent)).resolve()
    server = None
    try:
        socket = root / "rex.sock"
        endpoint = f"unix://{socket}"
        env = {
            key: value for key, value in os.environ.items()
            if not key.startswith(("REX_", "XDG_"))
            and key not in ("DISPLAY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "SSH_AUTH_SOCK")
        }
        for key in ("HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME", "XDG_RUNTIME_DIR", "TMPDIR"):
            folder = root / key.lower()
            folder.mkdir(mode=0o700)
            env[key] = str(folder)
        config = root / "empty.lua"
        config.touch()
        log = root / "server.log"
        with log.open("w") as out:
            server = subprocess.Popen([
                str(rex), "server", "run", "--listen", endpoint, "--restore=false",
                "--config", str(config), "--state-dir", str(root / "rex-state"),
            ], cwd=root, env=env, stdout=out, stderr=subprocess.STDOUT, start_new_session=True)
        deadline = time.monotonic() + 10
        while not socket.is_socket():
            if server.poll() is not None or time.monotonic() >= deadline:
                raise RuntimeError("the private server did not start")
            time.sleep(0.05)
        try:
            command = [str(probe), endpoint]
            if transfer is not None:
                command.extend(["--transfer", str(transfer)])
            subprocess.run(command, cwd=root, env=env, check=True, timeout=120)
        except Exception:
            print(log.read_text())
            raise
    finally:
        if server is not None and server.poll() is None:
            server.terminate()
            try:
                server.wait(timeout=10)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait()
        # The server's own process group: its shells, if any outlived it.
        if server is not None:
            try:
                os.killpg(server.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        deadline = time.monotonic() + 5
        while processes_in(root) and time.monotonic() < deadline:
            time.sleep(0.1)
        leftover = processes_in(root)
        for pid in leftover:
            try:
                os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        shutil.rmtree(root, ignore_errors=True)
    if leftover:
        raise RuntimeError(f"processes outlived the run: {leftover}")
    if root.exists():
        raise RuntimeError(f"{root} was not removed")
    print(f"removed {root}; no process left")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--rex", type=Path, default=Path("/usr/bin/rex"),
                        help="the Rex executable to run a disposable server from")
    parser.add_argument("--probe", type=Path, help="a built independent_tabs_probe")
    parser.add_argument("--transfer", type=int, choices=(21, 22, 41),
                        help="exercise transfers on this negotiated revision")
    parser.add_argument("--tmp", type=Path, default=Path(tempfile.gettempdir()),
                        help="where the run's private folder goes (default: TMPDIR)")
    args = parser.parse_args()
    probe = args.probe.resolve(strict=True) if args.probe else build_probe()
    run(probe, args.rex.resolve(strict=True), args.tmp.resolve(strict=True), args.transfer)
