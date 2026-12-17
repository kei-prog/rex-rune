#!/usr/bin/env python3
"""Check that ELF files need no glibc newer than a floor, and no C++ runtime.

Run: python3 scripts/elf_floor.py --max-glibc 2.35 FILE...
Requires readelf (binutils). Reads every entry of each file's version needs
(`.gnu.version_r`), weak ones included: the aarch64 linker records the weak references
Rust's standard library makes as required, and catalog checks such as AppImageHub's read
every entry either way. Fails for a GLIBC_ version above the floor (GLIBC_ABI_DT_RELR counts
as 2.36), any other GLIBC_ version that is not a number, any GLIBCXX_ or CXXABI_ version and
a libstdc++ in the dynamic section.
package-release.py --max-glibc runs the same check on the AppImage's binary and libraries.
"""

import argparse
import os
from pathlib import Path
import re
import subprocess


def version_needs(text):
    """(file, version name, flags) for each entry of readelf -V's version needs section."""
    entries = []
    inside = False
    library = None
    for line in text.splitlines():
        if line.startswith("Version needs section"):
            inside = True
            continue
        if line.startswith("Version "):
            inside = False
            continue
        if not inside:
            continue
        if match := re.search(r"\bFile: (\S+)", line):
            library = match.group(1)
        elif match := re.search(r"\bName: (\S+)\s+Flags: (\S+)", line):
            entries.append((library, match.group(1), match.group(2)))
    return entries


def needed(text):
    """The DT_NEEDED libraries in readelf -d's output."""
    return re.findall(r"\(NEEDED\).*?\[([^]]+)\]", text)


def floor(value):
    match = re.fullmatch(r"([0-9]+)\.([0-9]+)", value)
    if not match:
        raise ValueError(f"not a MAJOR.MINOR glibc version: {value!r}")
    return int(match.group(1)), int(match.group(2))


# Versions that name a glibc feature rather than a release, with the release that added it.
ABI_MARKERS = {"GLIBC_ABI_DT_RELR": (2, 36)}


def problems(name, versions, libraries, max_glibc):
    """What makes one file fail the floor, given its version needs and DT_NEEDED list."""
    limit = floor(max_glibc)
    found = []
    for library, version, flags in versions:
        if version.startswith(("GLIBCXX_", "CXXABI_")):
            found.append(f"{name}: needs the C++ runtime ({version} from {library})")
        elif version.startswith("GLIBC_"):
            match = re.fullmatch(r"GLIBC_([0-9]+)\.([0-9]+)(?:\.[0-9]+)?", version)
            if version in ABI_MARKERS:
                if ABI_MARKERS[version] > limit:
                    found.append(f"{name}: needs {version} (glibc {'.'.join(map(str, ABI_MARKERS[version]))}) "
                                 f"from {library}, above glibc {max_glibc}")
            elif not match:
                found.append(f"{name}: needs {version} from {library}")
            elif (int(match.group(1)), int(match.group(2))) > limit:
                found.append(f"{name}: needs {version} from {library} (flags: {flags}), above glibc {max_glibc}")
    for library in libraries:
        if library.startswith("libstdc++"):
            found.append(f"{name}: links {library}")
    return found


def readelf(*args):
    return subprocess.run(["readelf", *args], check=True, capture_output=True, text=True,
                          env={**os.environ, "LC_ALL": "C"}).stdout


def check(paths, max_glibc):
    """Every problem across `paths`; also prints each file's newest GLIBC_ version."""
    found = []
    for path in paths:
        versions = version_needs(readelf("-W", "-V", str(path)))
        libraries = needed(readelf("-W", "-d", str(path)))
        glibc = [tuple(map(int, m.groups())) for _, v, _ in versions
                 if (m := re.fullmatch(r"GLIBC_([0-9]+)\.([0-9]+)(?:\.[0-9]+)?", v))]
        newest = "GLIBC_%d.%d" % max(glibc) if glibc else "no GLIBC_ version"
        print(f"{path}: {newest}; needs {', '.join(libraries) or 'nothing'}")
        found += problems(str(path), versions, libraries, max_glibc)
    return found


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--max-glibc", required=True)
    parser.add_argument("files", nargs="+", type=Path)
    args = parser.parse_args()
    floor(args.max_glibc)
    if found := check(args.files, args.max_glibc):
        raise SystemExit("\n".join(found))


if __name__ == "__main__":
    main()
