#!/usr/bin/env python3
"""Local release tests. Requires minisign, dpkg-deb, squashfs-tools, desktop-file-utils and readelf.

Run: python3 scripts/test-release.py
No GitHub access, production signing keys, or servers are used.
"""

import hashlib
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock


SCRIPTS = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("manifest", SCRIPTS / "release-manifest.py")
manifest = importlib.util.module_from_spec(spec)
spec.loader.exec_module(manifest)
spec = importlib.util.spec_from_file_location("minisign_compat", SCRIPTS / "minisign-compat.py")
minisign_compat = importlib.util.module_from_spec(spec)
spec.loader.exec_module(minisign_compat)
VERSION = "0.8.0"
PUBLISHED = "2026-11-20T10:00:00-08:00"
TARGETS = {"x86_64-linux-gnu": "amd64", "aarch64-linux-gnu": "arm64"}


def fixtures(dist):
    packages = {}
    for target, arch in TARGETS.items():
        cpu = target.split("-linux-")[0]
        for name in (f"rex-rune-{VERSION}-{target}.tar.gz", f"rex-linux-{VERSION}-{target}.tar.gz",
                     f"rex-rune_{VERSION}_{arch}.deb", f"rex-rune-bin-{VERSION}-1-{cpu}.pkg.tar.zst",
                     f"rex-rune-{VERSION}-1.{cpu}.rpm", f"rex-rune-{VERSION}-{cpu}.AppImage"):
            packages[name] = (name + "\nfixture package\n").encode()
            (dist / name).write_bytes(packages[name])
    (dist / "SHA256SUMS").write_text("".join(
        f"{hashlib.sha256(data).hexdigest()}  {name}\n" for name, data in sorted(packages.items())
    ))
    (dist / "install.sh").write_bytes((SCRIPTS.parent / "packaging/install/install.sh").read_bytes())
    return packages


class MinisignCompatTests(unittest.TestCase):
    # Real `minisign -h` text. 0.11 and 0.12 exit 2, print it on stderr, have
    # no -E and refuse the flag.
    HELP_0_12 = """Usage:
minisign -G [-f] [-p pubkey_file] [-s seckey_file] [-W]
minisign -R [-s seckey_file] [-p pubkey_file]
minisign -C [-s seckey_file] [-W]
minisign -S [-l] [-x sig_file] [-s seckey_file] [-c untrusted_comment]
            [-t trusted_comment] -m file [file ...]
minisign -V [-H] [-x sig_file] [-p pubkey_file | -P pubkey] [-o] [-q] -m file

-G                generate a new key pair
-R                recreate a public key file from a secret key file
-C                change/remove the password of the secret key
-S                sign files
-V                verify that a signature is valid for a given file
-H                require input to be prehashed
-l                sign using the legacy format
-m <file>         file to sign/verify
-o                combined with -V, output the file content after verification
-p <pubkey_file>  public key file (default: ./minisign.pub)
-P <pubkey>       public key, as a base64 string
-s <seckey_file>  secret key file (default: ~/.minisign/minisign.key)
-W                do not encrypt/decrypt the secret key with a password
-x <sigfile>      signature file (default: <file>.minisig)
-c <comment>      add a one-line untrusted comment
-t <comment>      add a one-line trusted comment
-q                quiet mode, suppress output
-Q                pretty quiet mode, only print the trusted comment
-f                force. Combined with -G, overwrite a previous key pair
-v                display version number
"""
    # 2.0.0 adds -E, which keeps the Ed25519 keys these fixtures expect; its
    # default is SLH-DSA and its default signature name is <file>.minisig2.
    HELP_2_0 = """Usage:
minisign -G [-E] [-f] [-p pubkey_file] [-s seckey_file] [-W]
minisign -R [-E | -s seckey_file] [-p pubkey_file]
minisign -C [-E | -s seckey_file] [-W]
minisign -S [-l] [-x sig_file] [-E | -s seckey_file] [-c untrusted_comment]
            [-t trusted_comment] -m file [file ...]
minisign -V [-H] [-x sig_file] [-p pubkey_file | -P pubkey] [-o] [-q] [-Q]
            -m file

-G                generate a new key pair
-R                recreate a public key file from a secret key file
-C                change/remove the password of the secret key
-S                sign files
-E                use an Ed25519 key instead of an SLH-DSA key
-V                verify that a signature is valid for a given file
-H                require input to be prehashed
-l                sign using the legacy format
-m <file>         file to sign/verify
-o                combined with -V, output the file content after verification
-p <pubkey_file>  public key file (default: ./minisign2.pub or ./minisign.pub)
-P <pubkey>       public key, as a base64 string
-s <seckey_file>  secret key file (default: ~/.minisign/minisign2.key or
                  ~/.minisign/minisign.key)
-W                do not encrypt/decrypt the secret key with a password
-x <sigfile>      signature file (default: <file>.minisig2 or <file>.minisig)
-c <comment>      add a one-line untrusted comment
-t <comment>      add a one-line trusted comment
-q                quiet mode, suppress output
-Q                pretty quiet mode, only print the trusted comment
-f                force. Combined with -G, overwrite a previous key pair
-v                display version number
"""

    def test_ed25519_flag_detection(self):
        self.assertFalse(minisign_compat.ed25519_flag(self.HELP_0_12))
        self.assertTrue(minisign_compat.ed25519_flag(self.HELP_2_0))

    def test_ed25519_flag_matches_this_minisign(self):
        version = subprocess.run(["minisign", "-v"], capture_output=True, text=True).stdout
        major = int(version.split()[1].split(".")[0])
        help_text = subprocess.run(["minisign", "-h"], capture_output=True, text=True)
        self.assertEqual(
            minisign_compat.ed25519_flag(help_text.stdout + help_text.stderr), major >= 2,
            version,
        )
        self.assertEqual(minisign_compat.generate_args(), ["-E"] if major >= 2 else [])


class InstallerKeyTests(unittest.TestCase):
    def test_embedded_keys_match_registry(self):
        script = (SCRIPTS.parent / "packaging/install/install.sh").read_text()
        for constant, name in (("CI_KEY", "release.pub"), ("BACKUP_KEY", "release-backup.pub")):
            key = (SCRIPTS.parent / "packaging/keys" / name).read_text().splitlines()[1]
            self.assertEqual(script.count(f"{constant}=\'{key}\'"), 1)


def load_elf_floor():
    spec = importlib.util.spec_from_file_location("elf_floor", SCRIPTS / "elf_floor.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


# readelf -W -V's version needs, as the 0.22.0 binaries built on Ubuntu 24.04 have them: on
# x86_64 the linker marks Rust's pidfd references weak, on aarch64 it does not.
VERSION_NEEDS = """Version symbols section '.gnu.version' contains 230 entries:
 Addr: 0x0000000000001234  Offset: 0x00001234  Link: 6 (.dynsym)
  000:   0 (*local*)       2 (GLIBC_2.2.5)   3 (GLIBC_2.39)
Version needs section '.gnu.version_r' contains 3 entries:
 Addr: 0x0000000000001500  Offset: 0x00001500  Link: 7 (.dynstr)
  000000: Version: 1  File: libgcc_s.so.1  Cnt: 1
  0x0010:   Name: GCC_4.2.0  Flags: none  Version: 4
  0x0020: Version: 1  File: libm.so.6  Cnt: 1
  0x0030:   Name: GLIBC_2.35  Flags: none  Version: 5
  0x0040: Version: 1  File: libc.so.6  Cnt: 3
  0x0050:   Name: GLIBC_2.34  Flags: none  Version: 6
  0x0060:   Name: GLIBC_2.39  Flags: {flags}  Version: 7
  0x0070:   Name: GLIBC_2.3.4  Flags: none  Version: 8
"""


class ElfFloorTests(unittest.TestCase):
    def test_every_version_need_counts_weak_or_not(self):
        floor = load_elf_floor()
        for flags in ("WEAK", "none"):
            with self.subTest(flags=flags):
                versions = floor.version_needs(VERSION_NEEDS.format(flags=flags))
                self.assertEqual(versions, [("libgcc_s.so.1", "GCC_4.2.0", "none"), ("libm.so.6", "GLIBC_2.35", "none"),
                                            ("libc.so.6", "GLIBC_2.34", "none"), ("libc.so.6", "GLIBC_2.39", flags),
                                            ("libc.so.6", "GLIBC_2.3.4", "none")])
                [problem] = floor.problems("rex-rune", versions, ["libc.so.6"], "2.35")
                self.assertIn("GLIBC_2.39 from libc.so.6", problem)
                self.assertEqual(floor.problems("rex-rune", versions, ["libc.so.6"], "2.39"), [])

    def test_the_floor_is_numeric_and_cxx_is_refused(self):
        floor = load_elf_floor()
        ok = [("libc.so.6", "GLIBC_2.35", "none"), ("libc.so.6", "GLIBC_2.9", "none")]
        self.assertEqual(floor.problems("lib", ok, ["libc.so.6"], "2.35"), [])
        self.assertEqual(len(floor.problems("lib", [("libc.so.6", "GLIBC_2.36", "none")], [], "2.35")), 1)
        self.assertEqual(len(floor.problems("lib", [("libc.so.6", "GLIBC_PRIVATE", "none")], [], "2.35")), 1)
        relr = [("libc.so.6", "GLIBC_ABI_DT_RELR", "none")]
        self.assertEqual(len(floor.problems("lib", relr, [], "2.35")), 1)
        self.assertEqual(floor.problems("lib", relr, [], "2.36"), [])
        self.assertEqual(len(floor.problems("lib", [("libstdc++.so.6", "GLIBCXX_3.4", "none")], [], "2.35")), 1)
        self.assertEqual(len(floor.problems("lib", [("libstdc++.so.6", "CXXABI_1.3", "none")], [], "2.35")), 1)
        self.assertEqual(len(floor.problems("lib", [], ["libstdc++.so.6"], "2.35")), 1)
        for value in ("2", "2.35.1", "two", ""):
            with self.subTest(value=value), self.assertRaises(ValueError):
                floor.floor(value)

    def test_real_readelf_output_parses(self):
        floor = load_elf_floor()
        shell = Path(subprocess.run(["sh", "-c", "command -v sh"], capture_output=True, text=True, check=True).stdout.strip()).resolve()
        versions = floor.version_needs(floor.readelf("-W", "-V", str(shell)))
        self.assertTrue(any(version.startswith("GLIBC_") for _, version, _ in versions), versions)
        self.assertEqual(floor.check([shell], "99.0"), [])
        self.assertNotEqual(floor.check([shell], "2.0"), [])


def fixture_libraries(directory, packager):
    """Stand-ins for the AppImage's libraries, each a soname linked to a versioned file."""
    directory.mkdir(exist_ok=True)
    for name in packager.APPIMAGE_LIBRARIES:
        (directory / f"{name}.0.0").write_text(f"fixture {name}\n")
        (directory / f"{name}.0.0").chmod(0o755)
        if not (directory / name).is_symlink():
            (directory / name).symlink_to(f"{name}.0.0")
    return directory


def load_packager():
    spec = importlib.util.spec_from_file_location("package_release", SCRIPTS / "package-release.py")
    packager = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(packager)
    # Loaded from this checkout before the tests point the packager at a fixture root.
    packager.appimage_tools()
    return packager


class PackagingTests(unittest.TestCase):
    def package(self, root, packager, *formats, env=None):
        """Run package-release.py in a fixture checkout under `root` with a stand-in binary."""
        previous_umask = os.umask(0o022)
        self.addCleanup(os.umask, previous_umask)
        run_tool = packager.run
        if not (root / "Cargo.toml").exists():
            for name in ("resources", "packaging", "scripts", "vendor", "LICENSE", "README.md", "CHANGELOG.md"):
                (root / name).symlink_to(SCRIPTS.parent / name)
            (root / "Cargo.toml").write_text(f'[package]\nversion = "{VERSION}"\n')
            binary = root / "target/release/rex-rune"
            binary.parent.mkdir(parents=True)
            binary.write_text(f'#!/bin/sh\nprintf "%s {VERSION}\\n" "${{0##*/}}"\n')
            binary.chmod(0o755)
        tool_output = {
            "git": "1",
            "cargo": '{"packages":[]}',
            "rustc": "rustc fixture",
            "zig": "fixture",
            "readelf": "(NEEDED) Shared library: [libc.so.6]",
            "dpkg-shlibdeps": "shlibs:Depends=libc6",
        }

        def run_fixture_tool(*args, **kwargs):
            if args[0] == "nfpm":
                config = Path(args[args.index("--config") + 1])
                self.assertEqual(json.loads(config.read_text())["name"], "rex-rune")
                Path(args[-1]).write_text("fixture rpm\n")
                return ""
            if args[0] in tool_output:
                return tool_output[args[0]]
            return run_tool(*args, **kwargs)

        libraries = fixture_libraries(root / "fixture-libs", packager)
        with mock.patch.object(packager, "__file__", root / "fixture-scripts/package-release.py"), \
                mock.patch.object(packager, "run", side_effect=run_fixture_tool), \
                mock.patch.object(sys, "argv", ["package-release.py", *formats]), \
                mock.patch.dict(os.environ, {"REX_APPIMAGE_LIB_DIR": str(libraries), **(env or {})}):
            packager.main()

    def test_building_both_formats_keeps_rpm_files_out_of_the_deb(self):
        packager = load_packager()
        with tempfile.TemporaryDirectory(prefix="rex-package-test-") as temp:
            root = Path(temp)
            self.package(root, packager, "--deb", "--rpm")
            self.assertEqual(len(list((root / "dist").glob("*.rpm"))), 1)
            [deb] = (root / "dist").glob("*.deb")
            extracted = root / "deb"
            packager.run("dpkg-deb", "--extract", str(deb), str(extracted))
            self.assertEqual(sorted(path.name for path in extracted.iterdir()), ["usr"])
            self.assertTrue((extracted / "usr/bin/rex-rune").is_file())

    def test_appimage_only_makes_the_appimage(self):
        packager = load_packager()
        arch = {"x86_64": "x86_64", "aarch64": "aarch64"}[os.uname().machine]
        runtime_bytes = b"\x7fELF\x02\x01\x01\x00AI\x02" + b"\x00" * 4085
        with tempfile.TemporaryDirectory(prefix="rex-appimage-only-test-") as temp:
            root = Path(temp)
            runtime = root / "runtime"
            runtime.write_bytes(runtime_bytes)
            pinned = {arch: hashlib.sha256(runtime_bytes).hexdigest()}
            with mock.patch.dict(packager.appimage_tools().RUNTIME_SHA256, pinned):
                checked = []

                def check(paths, max_glibc):
                    checked.append(([Path(path).relative_to(Path(path).parents[2]).as_posix() for path in paths], max_glibc))
                    return []

                with mock.patch.object(packager.elf_floor(), "check", side_effect=check):
                    self.package(root, packager, "--appimage-only", "--appimage-runtime", str(runtime), "--max-glibc", "2.35")
                self.assertEqual(sorted(path.name for path in (root / "dist").iterdir()), [f"rex-rune-{VERSION}-{arch}.AppImage"])
                self.assertEqual(checked, [(["usr/bin/rex-rune", *(f"usr/lib/{name}" for name in sorted(packager.APPIMAGE_LIBRARIES))], "2.35")])
                # A binary or library above the floor stops the build.
                with mock.patch.object(packager.elf_floor(), "check", return_value=["usr/bin/rex-rune: needs GLIBC_2.39"]), \
                        self.assertRaisesRegex(SystemExit, "GLIBC_2.39"):
                    self.package(root, packager, "--appimage-only", "--appimage-runtime", str(runtime), "--max-glibc", "2.35")
                # A missing fallback library stops it too.
                partial = fixture_libraries(root / "partial-libs", packager)
                (partial / "libXcursor.so.1").unlink()
                with self.assertRaisesRegex(SystemExit, "libXcursor.so.1 is not in"):
                    self.package(root, packager, "--appimage-only", "--appimage-runtime", str(runtime),
                                 env={"REX_APPIMAGE_LIB_DIR": str(partial)})
            for args in (["--appimage-only", "--deb"], ["--appimage-only", "--rpm"], ["--max-glibc", "2.35"]):
                with self.subTest(args=args), self.assertRaises(SystemExit), \
                        mock.patch("sys.stderr"):
                    self.package(root, packager, *args, "--appimage-runtime", str(runtime))

    def test_only_the_allowed_libraries_as_files_in_usr_lib(self):
        packager = load_packager()
        with tempfile.TemporaryDirectory(prefix="rex-appimage-libs-test-") as temp:
            appdir = Path(temp)
            (appdir / "usr/lib").mkdir(parents=True)
            for name in packager.APPIMAGE_LIBRARIES:
                (appdir / "usr/lib" / name).write_text(name)
            packager.check_appimage_libraries(appdir)
            for extra in ("usr/lib/libGL.so.1", "usr/lib/libc.so.6", "usr/bin/libxkbcommon.so.0", "lib/libxcb.so.1"):
                with self.subTest(extra=extra):
                    path = appdir / extra
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_text("extra")
                    with self.assertRaisesRegex(SystemExit, "exactly"):
                        packager.check_appimage_libraries(appdir)
                    path.unlink()
            missing = appdir / "usr/lib/libxcb-xkb.so.1"
            missing.unlink()
            with self.assertRaisesRegex(SystemExit, "exactly"):
                packager.check_appimage_libraries(appdir)
            missing.symlink_to("libxkbcommon.so.0")
            with self.assertRaisesRegex(SystemExit, "not links"):
                packager.check_appimage_libraries(appdir)

    def test_appimage_holds_the_client_its_launcher_and_its_fallback_libraries(self):
        packager = load_packager()
        arch = {"x86_64": "x86_64", "aarch64": "aarch64"}[os.uname().machine]
        # A stand-in runtime: an ELF header with the type 2 magic, pinned for this test only.
        runtime_bytes = b"\x7fELF\x02\x01\x01\x00AI\x02" + b"\x00" * 4085
        with tempfile.TemporaryDirectory(prefix="rex-appimage-test-") as temp:
            root = Path(temp)
            runtime = root / "runtime"
            runtime.write_bytes(runtime_bytes)
            pinned = {arch: hashlib.sha256(runtime_bytes).hexdigest()}
            with mock.patch.dict(packager.appimage_tools().RUNTIME_SHA256, pinned):
                self.package(root, packager, "--appimage", "--appimage-runtime", str(runtime))
                [appimage] = (root / "dist").glob("*.AppImage")
                first = appimage.read_bytes()
                # Packaging the same commit again gives the same bytes.
                self.package(root, packager, "--appimage", env={"REX_APPIMAGE_RUNTIME": str(runtime)})
                self.assertEqual(appimage.read_bytes(), first)
                # Any other runtime is refused, whatever its name.
                runtime.write_bytes(runtime_bytes + b"changed")
                with self.assertRaisesRegex(ValueError, "SHA-256"):
                    self.package(root, packager, "--appimage", "--appimage-runtime", str(runtime))
            self.assertEqual(appimage.name, f"rex-rune-{VERSION}-{arch}.AppImage")
            self.assertTrue(os.access(appimage, os.X_OK))
            self.assertEqual(first[:len(runtime_bytes)], runtime_bytes)
            extracted = root / "extracted"
            subprocess.run(["unsquashfs", "-q", "-no-progress", "-o", str(len(runtime_bytes)),
                            "-d", str(extracted), str(appimage)], check=True, capture_output=True)
            self.assertEqual((extracted / "usr/share/rex-rune/channel").read_text(), "channel=appimage\n")
            self.assertEqual(os.readlink(extracted / "usr/bin/rex-linux"), "rex-rune")
            self.assertEqual(subprocess.run([extracted / "AppRun", "--version"], capture_output=True, text=True,
                                            check=True, env={**os.environ, "APPDIR": "/nonexistent"}).stdout,
                             f"rex-rune {VERSION}\n")
            # AppRun hands every argument over unchanged, empty ones and spaces included, and
            # puts its own usr/lib after any directory LD_LIBRARY_PATH already names.
            echo = extracted / "usr/bin/rex-rune"
            echo.unlink()
            echo.write_text('#!/bin/sh\nprintf "<%s>\\n" "$LD_LIBRARY_PATH"\nfor arg in "$@"; do printf "[%s]\\n" "$arg"; done\n')
            echo.chmod(0o755)
            argv = ["a b", "", "it's", "$HOME", "--title=x  y", "*"]
            own = str(extracted.resolve() / "usr/lib")
            unset = {k: v for k, v in os.environ.items() if k != "LD_LIBRARY_PATH"}
            for env, path in ((unset, own), ({**unset, "LD_LIBRARY_PATH": ""}, own),
                              ({**unset, "LD_LIBRARY_PATH": "/host/lib"}, f"/host/lib:{own}"),
                              ({**unset, "LD_LIBRARY_PATH": "/a:/b c"}, f"/a:/b c:{own}"),
                              ({**unset, "APPDIR": "/nonexistent"}, own)):
                with self.subTest(env=env.get("LD_LIBRARY_PATH")):
                    self.assertEqual(subprocess.run([extracted / "AppRun", *argv], capture_output=True, text=True,
                                                    check=True, env=env).stdout,
                                     f"<{path}>\n" + "".join(f"[{arg}]\n" for arg in argv))
            # Started through a link, as an AppImage manager's launcher may, it still finds itself.
            link = root / "link-to-AppRun"
            link.symlink_to(extracted / "AppRun")
            self.assertEqual(subprocess.run([link], capture_output=True, text=True, check=True, env=unset).stdout, f"<{own}>\n")
            launcher = (extracted / "dev.shuv.rex-rune.desktop").read_text()
            self.assertEqual(launcher, (extracted / "usr/share/applications/dev.shuv.rex-rune.desktop").read_text())
            self.assertIn("Exec=rex-rune %u\n", launcher)
            self.assertIn("MimeType=x-scheme-handler/rex;\n", launcher)
            self.assertIn(f"X-AppImage-Version={VERSION}\n", launcher)
            self.assertNotIn("TryExec=", launcher)
            subprocess.run(["desktop-file-validate", str(extracted / "dev.shuv.rex-rune.desktop")], check=True)
            for size in (32, 128, 256):
                self.assertTrue((extracted / f"usr/share/icons/hicolor/{size}x{size}/apps/dev.shuv.rex-rune.png").is_file())
            self.assertEqual((extracted / "dev.shuv.rex-rune.png").read_bytes(),
                             (SCRIPTS.parent / "resources/icons/256x256/apps/dev.shuv.rex-rune.png").read_bytes())
            self.assertEqual(os.readlink(extracted / ".DirIcon"), "dev.shuv.rex-rune.png")
            for name in ("LICENSE", "README.md", "CHANGELOG.md", "BUILD-INFO"):
                self.assertTrue((extracted / "usr/share/doc/rex-rune" / name).is_file(), name)
            self.assertEqual((extracted / "usr/share/doc/rex-rune/licenses/AppImage-type2-runtime-LICENSE").read_bytes(),
                             (SCRIPTS.parent / "packaging/appimage/LICENSE-type2-runtime").read_bytes())
            # Only the fallback libraries, as plain files under their sonames, with their copyrights.
            self.assertEqual(sorted(p.relative_to(extracted).as_posix() for p in extracted.rglob("*.so*")),
                             sorted(f"usr/lib/{name}" for name in packager.APPIMAGE_LIBRARIES))
            for name in packager.APPIMAGE_LIBRARIES:
                library = extracted / "usr/lib" / name
                self.assertFalse(library.is_symlink(), name)
                self.assertEqual(library.read_text(), f"fixture {name}\n")
                self.assertEqual(library.stat().st_mode & 0o777, 0o644, name)
            for name in ("libxkbcommon", "libxcb", "libXcursor"):
                self.assertEqual((extracted / f"usr/share/doc/rex-rune/licenses/{name}-copyright").read_bytes(),
                                 (SCRIPTS.parent / f"packaging/appimage/LICENSE-{name}").read_bytes())
            # Nothing else: no host libraries, launchers for other formats or install scripts.
            self.assertEqual(sorted(p.name for p in extracted.iterdir()),
                             [".DirIcon", "AppRun", "dev.shuv.rex-rune.desktop", "dev.shuv.rex-rune.png", "usr"])
            self.assertEqual(sorted(p.name for p in (extracted / "usr").iterdir()), ["bin", "lib", "share"])

    @unittest.skipUnless(os.environ.get("REX_APPIMAGE_RUNTIME"), "set REX_APPIMAGE_RUNTIME to the fetched pinned runtime")
    def test_appimage_starts_through_the_pinned_runtime_without_fuse(self):
        packager = load_packager()
        arch = os.uname().machine
        runtime = Path(os.environ["REX_APPIMAGE_RUNTIME"])
        with tempfile.TemporaryDirectory(prefix="rex-appimage-run-test-") as temp:
            root = Path(temp)
            self.package(root, packager, "--appimage", "--appimage-runtime", str(runtime))
            appimage = root / "dist" / f"rex-rune-{VERSION}-{arch}.AppImage"
            home = root / "home"
            (home / "tmp").mkdir(parents=True)
            # APPIMAGELAUNCHER_DISABLE: where AppImageLauncher has claimed AppImages through
            # binfmt_misc, start this one directly instead of opening its integration dialog.
            env = {**os.environ, "HOME": str(home), "TMPDIR": str(home / "tmp"), "XDG_CACHE_HOME": str(home / ".cache"),
                   "APPIMAGELAUNCHER_DISABLE": "1"}
            for args, expected in ((["--appimage-extract-and-run", "--version"], f"rex-rune {VERSION}\n"),
                                   (["--appimage-version"], None)):
                with self.subTest(args=args):
                    result = subprocess.run([str(appimage), *args], env=env, capture_output=True, text=True, timeout=60)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    if expected:
                        self.assertEqual(result.stdout, expected)
            subprocess.run([str(appimage), "--appimage-extract", "usr/share/rex-rune/channel"],
                           cwd=home, env=env, check=True, capture_output=True, timeout=60)
            self.assertEqual((home / "squashfs-root/usr/share/rex-rune/channel").read_text(), "channel=appimage\n")


class ManifestTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="rex-manifest-test-")
        self.addCleanup(self.temp.cleanup)
        self.dist = Path(self.temp.name)
        self.packages = fixtures(self.dist)

    def generate(self, **kwargs):
        return manifest.generate(self.dist, **{
            "version": VERSION, "update_from": "0.4.2", "published": PUBLISHED, **kwargs,
        })

    def test_schema_and_both_architectures(self):
        value = self.generate()
        self.assertEqual(set(value), {"schema", "product", "version", "tag", "published", "notes_url", "update_from", "targets"})
        self.assertEqual(value["schema"], 1)
        # The id every published 0.7.x updater requires; it did not change with the rename.
        self.assertEqual(value["product"], "rex-linux")
        self.assertEqual(value["version"], VERSION)
        self.assertEqual(value["tag"], f"v{VERSION}")
        self.assertEqual(value["published"], PUBLISHED)
        self.assertEqual(value["update_from"], "0.4.2")
        self.assertEqual(value["notes_url"], f"{manifest.RELEASE_URL}/tag/v{VERSION}")
        self.assertEqual(set(value["targets"]), set(TARGETS))
        for target, arch in TARGETS.items():
            entry = value["targets"][target]
            self.assertEqual(set(entry), {"min_glibc", "tarball", "archive", "deb", "pacman", "rpm", "appimage"})
            self.assertEqual(set(entry["tarball"]), {"url", "size", "sha256"})
            self.assertEqual(set(entry["archive"]), {"url", "size", "sha256"})
            self.assertEqual(set(entry["deb"]), {"name", "size", "sha256"})
            self.assertEqual(set(entry["pacman"]), {"name", "size", "sha256"})
            self.assertEqual(set(entry["rpm"]), {"name", "size", "sha256"})
            self.assertEqual(set(entry["appimage"]), {"name", "size", "sha256"})
            self.assertEqual(entry["min_glibc"], "2.39")
            cpu = target.split("-linux-")[0]
            # `tarball` is what the 0.7.x updater downloads: the bridge under the old name.
            for kind, name in (("tarball", f"rex-linux-{VERSION}-{target}.tar.gz"),
                               ("archive", f"rex-rune-{VERSION}-{target}.tar.gz"),
                               ("deb", f"rex-rune_{VERSION}_{arch}.deb"),
                               ("pacman", f"rex-rune-bin-{VERSION}-1-{cpu}.pkg.tar.zst"),
                               ("rpm", f"rex-rune-{VERSION}-1.{cpu}.rpm"),
                               ("appimage", f"rex-rune-{VERSION}-{cpu}.AppImage")):
                package = entry[kind]
                self.assertEqual(package["size"], len(self.packages[name]))
                self.assertEqual(package["sha256"], hashlib.sha256(self.packages[name]).hexdigest())
                if kind in ("tarball", "archive"):
                    self.assertEqual(package["url"], f"{manifest.RELEASE_URL}/download/v{VERSION}/{name}")
                else:
                    self.assertEqual(package["name"], name)

    def test_stable_cli_output(self):
        command = [sys.executable, str(SCRIPTS / "release-manifest.py"), "--dist", str(self.dist),
                   "--version", VERSION, "--update-from", "0.4.2", "--published", PUBLISHED]
        subprocess.run(command, check=True, capture_output=True)
        first = (self.dist / "latest.json").read_bytes()
        subprocess.run(command, check=True, capture_output=True)
        self.assertEqual(first, (self.dist / "latest.json").read_bytes())
        self.assertEqual(json.loads(first), self.generate())

    def test_bad_versions_and_floor(self):
        for field in ("version", "update_from"):
            for value in ("v0.8.0", "0.8", "01.8.0", "0.8.0-rc.1", "0.8.0+build", "../0.8.0"):
                with self.subTest(field=field, value=value), self.assertRaises(ValueError):
                    self.generate(**{field: value})
        with self.assertRaises(ValueError):
            self.generate(update_from="0.9.0")
        self.assertEqual(self.generate(update_from=VERSION)["update_from"], VERSION)
        # Numeric ordering, not lexicographic: 0.10 is newer than 0.8.
        with self.assertRaises(ValueError):
            self.generate(update_from="0.10.0")

    def test_bad_timestamp_and_glibc(self):
        for value in ("yesterday", "2026-11-20T10:00:00", "2026-02-30T10:00:00Z"):
            with self.subTest(value=value), self.assertRaises(ValueError):
                self.generate(published=value)
        with self.assertRaises(ValueError):
            self.generate(min_glibc="invalid")

    def test_checksums_reject_missing_extra_duplicate_and_malformed_entries(self):
        path = self.dist / "SHA256SUMS"
        original = path.read_text()
        for content in (original.split("\n", 1)[1], original + "0" * 64 + "  extra.deb\n",
                        original + original.splitlines()[0] + "\n", "not a checksum\n"):
            with self.subTest(content=content), self.assertRaises(ValueError):
                path.write_text(content)
                self.generate()

    def test_changed_and_missing_package(self):
        path = self.dist / next(iter(self.packages))
        path.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "mismatch"):
            self.generate()
        path.unlink()
        with self.assertRaises(FileNotFoundError):
            self.generate()

    def test_empty_package(self):
        name = next(iter(self.packages))
        (self.dist / name).write_bytes(b"")
        sums = self.dist / "SHA256SUMS"
        sums.write_text(sums.read_text().replace(hashlib.sha256(self.packages[name]).hexdigest(), hashlib.sha256(b"").hexdigest()))
        with self.assertRaisesRegex(ValueError, "empty package"):
            self.generate()


class SigningTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory(prefix="rex-sign-test-")
        cls.addClassCleanup(cls.temp.cleanup)
        cls.root = Path(cls.temp.name)
        cls.password = "throwaway-test-password-not-a-secret"
        # Use encrypted keys to exercise the same password input as CI. minisign
        # 2.0.0 needs -E for the Ed25519 keys these fixtures sign with.
        for name in ("release", "release-backup"):
            subprocess.run(
                ["minisign", "-G", *minisign_compat.generate_args(),
                 "-p", str(cls.root / f"{name}.pub"), "-s", str(cls.root / f"{name}.key")],
                input=f"{cls.password}\n{cls.password}\n", text=True, check=True, capture_output=True,
            )

    def setUp(self):
        self.temp_dist = tempfile.TemporaryDirectory(dir=self.root)
        self.addCleanup(self.temp_dist.cleanup)
        self.dist = Path(self.temp_dist.name)
        fixtures(self.dist)
        (self.dist / "latest.json").write_text(json.dumps(manifest.generate(self.dist, VERSION, "0.4.2", PUBLISHED)))
        self.env = {k: v for k, v in os.environ.items() if k not in ("RELEASE_MINISIGN_KEY", "RELEASE_MINISIGN_PASSWORD")}
        self.env.update(TMPDIR=str(self.dist), RELEASE_MINISIGN_KEY=(self.root / "release.key").read_text(),
                        RELEASE_MINISIGN_PASSWORD=self.password)

    def run_sign(self, *args):
        result = subprocess.run(
            [sys.executable, str(SCRIPTS / "sign-release.py"), "--dist", str(self.dist),
             "--keys-dir", str(self.root), "--tag", f"v{VERSION}", *args],
            env=self.env, text=True, capture_output=True,
        )
        self.assertEqual(list(self.dist.glob("rex-release-sign-*")), [], "temporary secret key was not removed")
        self.assertNotIn(self.password, result.stdout + result.stderr)
        return result

    def test_sign_verify_and_trusted_comments_with_either_key(self):
        for key in ("release", "release-backup"):
            with self.subTest(key=key):
                self.env["RELEASE_MINISIGN_KEY"] = (self.root / f"{key}.key").read_text()
                result = self.run_sign()
                self.assertEqual(result.returncode, 0, result.stderr)
                for name in ("latest.json", "SHA256SUMS", "install.sh"):
                    # The signing product id is the pre-rename name, as published clients check.
                    self.assertIn(f"trusted comment: rex-linux v{VERSION} {name}", (self.dist / f"{name}.minisig").read_text())
                self.assertEqual(self.run_sign("--verify-only").returncode, 0)

    def test_verify_only_needs_no_secrets_and_rejects_missing_signature(self):
        self.assertEqual(self.run_sign().returncode, 0)
        del self.env["RELEASE_MINISIGN_KEY"]
        del self.env["RELEASE_MINISIGN_PASSWORD"]
        self.assertEqual(self.run_sign("--verify-only").returncode, 0)
        (self.dist / "latest.json.minisig").unlink()
        self.assertNotEqual(self.run_sign("--verify-only").returncode, 0)

    def test_tampering_either_file_fails(self):
        self.assertEqual(self.run_sign().returncode, 0)
        for name in ("latest.json", "SHA256SUMS", "install.sh"):
            path = self.dist / name
            original = path.read_bytes()
            path.write_bytes(original + b"tampered")
            self.assertNotEqual(self.run_sign("--verify-only").returncode, 0)
            path.write_bytes(original)

    def test_wrong_trusted_comment_fails(self):
        for name in ("latest.json", "SHA256SUMS", "install.sh"):
            with self.subTest(name=name):
                self.assertEqual(self.run_sign().returncode, 0)
                # A cryptographically valid signature must still bind the exact tag/file.
                subprocess.run(
                    ["minisign", "-S", "-s", str(self.root / "release.key"),
                     "-m", str(self.dist / name), "-x", str(self.dist / f"{name}.minisig"),
                     "-t", f"rex-linux v0.4.2 {name}", "-q"],
                    input=self.password + "\n", text=True, check=True, capture_output=True,
                )
                result = self.run_sign("--verify-only")
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("trusted comment must be exactly", result.stderr)

    def test_package_changed_after_signing_fails(self):
        self.assertEqual(self.run_sign().returncode, 0)
        package = next(self.dist.glob("*.tar.gz"))
        package.write_bytes(package.read_bytes() + b"changed after signing")
        result = self.run_sign("--verify-only")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("SHA256SUMS mismatch", result.stderr)

    def test_signed_manifest_inconsistent_with_packages_fails(self):
        path = self.dist / "latest.json"
        value = json.loads(path.read_text())
        value["targets"]["x86_64-linux-gnu"]["tarball"]["size"] += 1
        path.write_text(json.dumps(value))
        # Signatures are valid, but neither signing nor verify-only may accept this.
        for args in ((), ("--verify-only",)):
            with self.subTest(args=args):
                result = self.run_sign(*args)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("latest.json does not match", result.stderr)

    def test_wrong_key_fails(self):
        # Signing key is valid but neither trusted public key matches it.
        with tempfile.TemporaryDirectory(dir=self.root) as temp:
            keys = Path(temp)
            for name in ("release.pub", "release-backup.pub"):
                (keys / name).write_bytes((self.root / "release-backup.pub").read_bytes())
            result = self.run_sign("--keys-dir", str(keys))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("did not verify", result.stderr)

    def test_wrong_password_and_missing_public_key_fail(self):
        self.env["RELEASE_MINISIGN_PASSWORD"] = "wrong-password"
        self.assertNotEqual(self.run_sign().returncode, 0)
        result = self.run_sign("--keys-dir", str(self.dist))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("missing public key", result.stderr)

    def test_absent_secrets_fail_closed(self):
        original = self.env.copy()
        for missing in (("RELEASE_MINISIGN_KEY",), ("RELEASE_MINISIGN_PASSWORD",),
                        ("RELEASE_MINISIGN_KEY", "RELEASE_MINISIGN_PASSWORD")):
            self.env = {k: v for k, v in original.items() if k not in missing}
            result = self.run_sign()
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("refusing unsigned release", result.stderr)
            self.assertEqual(list(self.dist.glob("*.minisig")), [])


if __name__ == "__main__":
    unittest.main(verbosity=2)
