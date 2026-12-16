#!/usr/bin/env python3
"""The pinned AppImage type 2 runtime, and how an AppImage is made from it.

Run: python3 scripts/appimage_runtime.py --arch x86_64 --output runtime-x86_64
Downloads the static runtime for one architecture from its pinned release and checks it
against the SHA-256 below before writing it. scripts/package-release.py --appimage checks
the same digest again before it uses a runtime, so a file from anywhere else is refused.

The runtime is AppImage/type2-runtime's static build: it needs no libfuse on the host,
mounts with FUSE 3 (falling back to FUSE 2), and supports --appimage-extract and
--appimage-extract-and-run where FUSE is not available. To move the pin, change the tag
and both digests together; the digests are the ones GitHub reports for the release's
assets (`gh release view TAG -R AppImage/type2-runtime --json assets`), and refresh
packaging/appimage/LICENSE-type2-runtime from that tag. The AppImage carries that license
under usr/share/doc/rex-rune/licenses/.
"""

import argparse
import hashlib
import http.client
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import urllib.request


RUNTIME_REPOSITORY = "https://github.com/AppImage/type2-runtime"
RUNTIME_TAG = "20251108"
RUNTIME_SHA256 = {
    "x86_64": "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d",
    "aarch64": "00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444",
}
MAX_RUNTIME_BYTES = 8 * 1024 * 1024


def url(arch):
    return f"{RUNTIME_REPOSITORY}/releases/download/{RUNTIME_TAG}/runtime-{arch}"


def check(arch, data):
    """Raise unless `data` is the pinned runtime for `arch`."""
    if arch not in RUNTIME_SHA256:
        raise ValueError(f"no pinned AppImage runtime for {arch!r}")
    digest = hashlib.sha256(data).hexdigest()
    if digest != RUNTIME_SHA256[arch]:
        raise ValueError(f"AppImage runtime for {arch} has SHA-256 {digest}, expected {RUNTIME_SHA256[arch]}")
    # An ELF header with the type 2 magic ("AI" and 2) at offset 8.
    if data[:4] != b"\x7fELF" or data[8:11] != b"AI\x02":
        raise ValueError(f"AppImage runtime for {arch} is not a type 2 runtime")


def squashfs(appdir, output, epoch):
    """A reproducible SquashFS image of `appdir`: owned by root, every time `epoch`.

    The times are given as options; mksquashfs refuses them alongside SOURCE_DATE_EPOCH,
    which would only clamp newer file times rather than set every one.
    """
    env = {key: value for key, value in os.environ.items() if key != "SOURCE_DATE_EPOCH"}
    subprocess.run([
        "mksquashfs", str(appdir), str(output),
        "-noappend", "-all-root", "-no-xattrs", "-quiet", "-no-progress",
        "-comp", "zstd", "-b", "1M",
        "-mkfs-time", str(epoch), "-all-time", str(epoch),
    ], check=True, stdout=subprocess.DEVNULL, env=env)


def build(appdir, runtime, arch, output, epoch):
    """Write the runtime followed by the AppDir's SquashFS image to `output`."""
    data = Path(runtime).read_bytes()
    check(arch, data)
    with tempfile.TemporaryDirectory(prefix="rex-appimage-", dir=Path(output).parent) as temp:
        image = Path(temp) / "image.squashfs"
        squashfs(appdir, image, epoch)
        partial = Path(temp) / Path(output).name
        with partial.open("wb") as appimage:
            appimage.write(data)
            with image.open("rb") as source:
                while chunk := source.read(1 << 20):
                    appimage.write(chunk)
        partial.chmod(0o755)
        partial.replace(output)


def fetch(arch, output):
    with urllib.request.urlopen(url(arch), timeout=60) as response:
        data = response.read(MAX_RUNTIME_BYTES + 1)
    if len(data) > MAX_RUNTIME_BYTES:
        raise ValueError(f"AppImage runtime for {arch} is larger than {MAX_RUNTIME_BYTES} bytes")
    check(arch, data)
    partial = Path(f"{output}.partial")
    partial.write_bytes(data)
    partial.replace(output)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--arch", required=True, choices=sorted(RUNTIME_SHA256))
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--attempts", type=int, default=5)
    args = parser.parse_args()
    for attempt in range(1, args.attempts + 1):
        try:
            fetch(args.arch, args.output)
            print(f"{args.output}: {RUNTIME_TAG} runtime-{args.arch} {RUNTIME_SHA256[args.arch]}")
            return
        except ValueError as error:
            # A wrong digest is not a dropped connection: never retry it.
            sys.exit(f"appimage runtime: {error}")
        except (OSError, http.client.HTTPException) as error:
            print(f"appimage runtime: attempt {attempt} failed: {error}", file=sys.stderr)
            if attempt < args.attempts:
                time.sleep(min(2 * attempt, 10))
    sys.exit(f"appimage runtime: could not download {url(args.arch)}")


if __name__ == "__main__":
    main()
