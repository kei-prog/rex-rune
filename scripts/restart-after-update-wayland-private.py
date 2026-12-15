#!/usr/bin/env python3
"""Restart to finish on a private headless Wayland compositor (#256).

Run after `cargo build --locked --example restart_after_update`. Starts its own headless sway
(WLR_BACKENDS=headless, no input devices, pixman rendering) and runs the cases in
scripts/restart_after_update.py as native Wayland clients: Rune's fast exit releases the
window's surface and syncs with the compositor, then hands the installed binary to the
restart, which replaces the process. An orderly teardown there crashed in libwayland-client
on GNOME Wayland. Every case must end with its own status, never a signal, and sway must
still be running afterwards.

Requires sway and Mesa software rendering. REX_BIN can override the path to the native test
entry point. Nothing reaches the person's desktop or settings: sway and the client get their
own HOME, XDG directories and runtime directory, no X11 display and no Xwayland, and the folder is removed
at the end. The runtime directory moves to a short folder of its own under /tmp when the
scratch folder is too deep for sway's sockets (scripts/private_sockets.py).
"""

import os
import re
import subprocess
import tempfile
import time
from pathlib import Path

from private_sockets import SWAY, exit_on_sigterm, ignore_sigterm, socket_dir
from restart_after_update import base_env, binary, check_all

# One WAYLAND_DEBUG=client request line: "[time]  -> xdg_toplevel#45.destroy()".
TOPLEVEL_DESTROYED = re.compile(r"^\[[^\]]*\]\s+-> xdg_toplevel#\d+\.destroy\(\)$", re.MULTILINE)


def wait(predicate, message, seconds=10):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if predicate():
            return
        time.sleep(0.05)
    raise SystemExit(message)


def main():
    exit_on_sigterm()
    with (tempfile.TemporaryDirectory(prefix="rex-update-restart-wayland-") as scratch,
          socket_dir(Path(scratch) / "runtime", SWAY, "rex-wl-") as runtime):
        private = Path(scratch)
        env = base_env(private)
        for name, folder in [("XDG_CONFIG_HOME", "config"), ("XDG_STATE_HOME", "state"),
                             ("XDG_CACHE_HOME", "cache"), ("XDG_DATA_HOME", "data")]:
            path = private / folder
            path.mkdir(mode=0o700)
            env[name] = str(path)
        env["XDG_RUNTIME_DIR"] = str(runtime)
        # No Xwayland: it would reserve a display socket in the shared /tmp/.X11-unix.
        (private / "sway.conf").write_text(
            "xwayland disable\noutput HEADLESS-1 resolution 1280x800\n")
        sway = None
        try:
            with (private / "sway.log").open("w") as log:
                sway = subprocess.Popen(
                    ["sway", "-c", str(private / "sway.conf")],
                    env=dict(env, WLR_BACKENDS="headless", WLR_LIBINPUT_NO_DEVICES="1",
                             WLR_RENDERER="pixman"),
                    stdout=log, stderr=subprocess.STDOUT)

            def sockets():
                return [p.name for p in runtime.iterdir()
                        if p.name.startswith("wayland-") and not p.name.endswith(".lock")]

            wait(sockets, "headless sway did not start")
            env["WAYLAND_DISPLAY"] = sockets()[0]

            def run(args, extra):
                result = subprocess.run(
                    ["timeout", "--kill-after=5s", "30s", str(binary()), *args],
                    cwd=private,
                    env=dict(env, WAYLAND_DEBUG="client", **extra),
                    capture_output=True,
                    text=True,
                )
                if sway.poll() is not None:
                    raise SystemExit(f"sway ended (exit {sway.returncode}) during a case")
                # There is no X11 display: the client was a Wayland one, and it sent its
                # window's xdg_toplevel.destroy request before the process ended or was replaced.
                if not TOPLEVEL_DESTROYED.search(result.stderr):
                    raise SystemExit(f"no xdg_toplevel was destroyed:\n{result.stderr[-4000:]}")
                return result

            check_all(run, private, "wayland")
        finally:
            ignore_sigterm()
            if sway is not None:
                sway.terminate()
                try:
                    sway.wait(10)
                except subprocess.TimeoutExpired:
                    sway.kill()
                    sway.wait()


if __name__ == "__main__":
    main()
