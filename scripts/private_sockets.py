"""A short enough folder for the Unix sockets a private fixture creates.

Linux keeps a socket's path in `sockaddr_un.sun_path`: 108 bytes with the terminating NUL, so
107 bytes of path. A fixture rooted in a deeply nested private HOME or TMPDIR goes past that:
dbus-daemon stops with "Socket name too long" and sway crashes. `socket_dir` keeps the
fixture's own folder when every socket it will make there fits, and otherwise makes a short
folder of its own under /tmp, following docs/test-fixtures.md: an exclusive new name
(`tempfile.mkdtemp`), never a folder already on disk, removed when the block ends, on a
failure too. Python skips `with` blocks, `finally` and `atexit` when SIGTERM ends it, so a
script calls `exit_on_sigterm` before it takes the folder.
"""

import contextlib
import os
from pathlib import Path
import signal
import tempfile

# sun_path's size on Linux, the terminating NUL included.
SUN_PATH = 108
SHORT_BASE = Path("/tmp")
# What mkdtemp adds to its prefix.
RANDOM = "X" * 8


def fits(path):
    """Whether a socket can be bound or connected at `path`."""
    return len(os.fsencode(path)) < SUN_PATH


def _pid_digits():
    try:
        return len(Path("/proc/sys/kernel/pid_max").read_text().strip())
    except OSError:
        return 7


# The sockets a headless sway makes in XDG_RUNTIME_DIR: its display (the first free of
# wayland-1 to wayland-32) and its IPC socket, sway-ipc.<uid>.<pid>.sock.
SWAY = ("wayland-32", f"sway-ipc.{os.getuid()}.{'9' * _pid_digits()}.sock")


def exit_on_sigterm():
    """End the run on SIGTERM (as GNU timeout sends) with SystemExit, so its cleanup runs."""
    def stop(signum, _frame):
        raise SystemExit(128 + signum)

    signal.signal(signal.SIGTERM, stop)


def ignore_sigterm():
    """Ignore SIGTERM from here on, so a teardown always stops every child and removes its
    folder. Returns the handler it replaced."""
    return signal.signal(signal.SIGTERM, signal.SIG_IGN)


@contextlib.contextmanager
def socket_dir(preferred, names, prefix="rex-"):
    """The folder to make the sockets `names` (paths relative to it) in.

    `preferred` when every name fits under it: it is created here (mode 0700, exclusively)
    and left for its parent's owner to remove, as before. Otherwise a new short folder under
    /tmp, removed when the block ends. Stops the run with a clear message when even that
    would be too long."""
    preferred = Path(preferred)
    if all(fits(preferred / name) for name in names):
        preferred.mkdir(mode=0o700)
        yield preferred
        return
    probe = SHORT_BASE / (prefix + RANDOM)
    too_long = [name for name in names if not fits(probe / name)]
    if too_long:
        raise SystemExit(f"socket paths too long even under {SHORT_BASE}: "
                         + ", ".join(str(probe / name) for name in too_long))
    with tempfile.TemporaryDirectory(prefix=prefix, dir=SHORT_BASE) as short:
        print(f"sockets: {preferred} is too deep for a Unix socket; using {short}", flush=True)
        yield Path(short)
