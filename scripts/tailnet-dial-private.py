#!/usr/bin/env python3
"""Check Rex Rune's use of `/api/tailnet/dial` (#432) against a private disposable Rex server.

Starts its own `rex server run` on a private Unix socket with HOME, XDG folders and state
under a fresh folder (in TMPDIR, else /mnt/data/tmp, else the system temp folder), and removes
it all at the end. It never touches the person's own server, socket, settings or sessions, and
never turns on built-in Tailscale, so nothing joins a tailnet.

It checks, on the real server:
  1. `server.status` reports built-in Tailscale off with no `outbound` member.
  2. The route's own refusals, over plain HTTP on the socket: no host or port, no upgrade,
     a name that is not a tailnet name (`bad_request`), and a tailnet name that is not in the
     server's host list (403 `refused`).
  3. Rex Rune's request and classification (examples/tailnet_dial_probe.rs): a host outside the
     host list is `not_in_host_list` and never falls back; once the host is saved with
     `hosts.put`, Tailscale being off is 409, `unavailable`, and falls back; the API 32-33
     protocol name is refused by an API 34+ server and does not fall back; and a saved host's
     dial falls back to the machine's own network on 409.

Usage:
    python3 scripts/tailnet-dial-private.py [--probe PATH] [--rex PATH]
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time

SAVED = "studio.tail1234.ts.net"


def wait(predicate, what, timeout=10.0):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        result = predicate()
        if result:
            return result
        time.sleep(0.04)
    raise AssertionError(f"timed out waiting for {what}")


def stop_proc(proc):
    if proc is not None and proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=6)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=5)


def isolated_env(root: Path):
    env = {
        key: value
        for key, value in os.environ.items()
        if not key.startswith(("REX_", "XDG_", "TS_"))
        and key
        not in (
            "DISPLAY",
            "WAYLAND_DISPLAY",
            "DBUS_SESSION_BUS_ADDRESS",
            "SSH_AUTH_SOCK",
        )
    }
    for key in (
        "HOME",
        "TMPDIR",
        "XDG_CONFIG_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "XDG_RUNTIME_DIR",
        "XDG_DATA_HOME",
    ):
        folder = root / key.lower()
        folder.mkdir(mode=0o700, exist_ok=True)
        env[key] = str(folder)
    env["SHELL"] = "/bin/bash"
    return env


def ensure_probe(repo_root: Path, probe_arg):
    if probe_arg:
        probe = Path(probe_arg).resolve()
        if not probe.is_file():
            raise SystemExit(f"probe binary not found: {probe}")
        return probe
    build_env = os.environ.copy()
    build_env.setdefault("CARGO_BUILD_JOBS", "4")
    subprocess.run(
        [
            "nice",
            "-n",
            "19",
            "cargo",
            "build",
            "--locked",
            "--no-default-features",
            "--example",
            "tailnet_dial_probe",
        ],
        cwd=repo_root,
        env=build_env,
        check=True,
    )
    target = json.loads(
        subprocess.run(
            ["cargo", "metadata", "--format-version", "1", "--no-deps"],
            cwd=repo_root,
            capture_output=True,
            text=True,
            check=True,
        ).stdout
    )["target_directory"]
    return Path(target) / "debug" / "examples" / "tailnet_dial_probe"


def http(sock_path: Path, target: str, headers: dict) -> tuple:
    """One request on the private socket; returns (status, headers, body)."""
    lines = [f"GET {target} HTTP/1.1", "Host: localhost"]
    lines += [f"{name}: {value}" for name, value in headers.items()]
    request = ("\r\n".join(lines) + "\r\n\r\n").encode()
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
        s.settimeout(10)
        s.connect(str(sock_path))
        s.sendall(request)
        data = b""
        while b"\r\n\r\n" not in data:
            chunk = s.recv(4096)
            if not chunk:
                break
            data += chunk
        head, _, body = data.partition(b"\r\n\r\n")
        status_line, *header_lines = head.decode().split("\r\n")
        parsed = {}
        for line in header_lines:
            name, _, value = line.partition(":")
            parsed[name.strip().lower()] = value.strip()
        length = int(parsed.get("content-length", "0"))
        while len(body) < length:
            chunk = s.recv(4096)
            if not chunk:
                break
            body += chunk
    return int(status_line.split(" ")[1]), parsed, body[:length]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--probe", help="Path to a built tailnet_dial_probe example")
    parser.add_argument("--rex", default="/usr/bin/rex", help="Path to the rex server binary")
    args = parser.parse_args()

    repo_root = Path(__file__).resolve().parent.parent
    rex = Path(args.rex).resolve()
    if not rex.is_file():
        raise SystemExit(f"rex binary not found: {rex}")
    probe = ensure_probe(repo_root, args.probe)

    tmpdir_env = os.environ.get("TMPDIR")
    if tmpdir_env:
        tmp_base = Path(tmpdir_env)
    elif Path("/mnt/data/tmp").is_dir():
        tmp_base = Path("/mnt/data/tmp")
    else:
        tmp_base = Path(tempfile.gettempdir())
    root = Path(tempfile.mkdtemp(prefix="rex-tailnet-dial-", dir=tmp_base))
    proc = None
    try:
        env = isolated_env(root)
        sock = root / "rex.sock"
        config = root / "init.lua"
        config.touch()
        with (root / "server.log").open("a") as log:
            proc = subprocess.Popen(
                [
                    str(rex),
                    "server",
                    "run",
                    "--listen",
                    f"unix://{sock}",
                    "--state-dir",
                    str(root / "rex-state"),
                    "--restore=false",
                    "--config",
                    str(config),
                ],
                cwd=root,
                env=env,
                stdin=subprocess.DEVNULL,
                stdout=log,
                stderr=subprocess.STDOUT,
            )
        wait(lambda: proc.poll() is None and sock.is_socket(), "private Rex server socket")
        endpoint = f"unix://{sock}"

        def run_probe(phase):
            result = subprocess.run(
                [str(probe), endpoint, phase],
                cwd=root,
                env=env,
                capture_output=True,
                text=True,
                timeout=30,
            )
            if result.returncode != 0:
                raise AssertionError(f"probe {phase} failed:\n{result.stderr}\n{result.stdout}")
            return json.loads(result.stdout.strip().splitlines()[-1])

        def rex_call(method, payload):
            return subprocess.run(
                [str(rex), "--autostart=false", "-S", endpoint, "api", "call", method, json.dumps(payload)],
                cwd=root,
                env=env,
                capture_output=True,
                text=True,
                timeout=10,
                check=True,
            ).stdout

        version = json.loads(rex_call("server.version", {}))
        print(f"private Rex {version.get('rex_version')} API {version.get('api_revision')}")

        # 1. Status: off, and no `outbound` while off.
        status = run_probe("status")
        tailscale = status["tailscale"]
        assert status["api_revision"] >= 32, status
        assert tailscale["state"] in ("disabled", "off"), tailscale
        assert "outbound" not in tailscale, f"outbound reported while off: {tailscale}"
        print(f"PASS status: API {status['api_revision']} reports {json.dumps(tailscale)} without outbound")

        # 2. The route's own refusals.
        dial = "/api/tailnet/dial"
        upgrade = {"Connection": "Upgrade", "Upgrade": "rex.bytes.v1"}
        checks = [
            ("no host or port", dial, upgrade, 400, None),
            ("no upgrade", f"{dial}?host={SAVED}&port=443", {}, 400, None),
            ("not a tailnet name", f"{dial}?host=example.com&port=443", upgrade, 400, "bad_request"),
            ("not in the host list", f"{dial}?host={SAVED}&port=443", upgrade, 403, "refused"),
        ]
        for name, target, headers, want_status, want_code in checks:
            got_status, got_headers, body = http(sock, target, headers)
            code = json.loads(body or b"{}").get("code")
            assert (got_status, code) == (want_status, want_code), (name, got_status, body)
            print(f"PASS route: {name} -> {got_status} {code or '(no code)'}")

        # 3. Rex Rune's own request and classification.
        unsaved = run_probe("unsaved")
        assert unsaved["kind"] == "not_in_host_list" and not unsaved["falls_back"], unsaved
        assert "Settings > Remote Hosts" in unsaved["message"], unsaved
        print("PASS client: a host outside the server's host list is refused and never falls back")

        rex_call("hosts.put", {"host": {"label": "studio", "endpoints": [f"https://{SAVED}"]}})
        got_status, _, body = http(sock, f"{dial}?host={SAVED}&port=443", upgrade)
        assert got_status == 409 and json.loads(body)["code"] == "conflict", (got_status, body)
        print("PASS route: a saved host while Tailscale is off -> 409 conflict")

        saved = run_probe("saved")
        assert saved["kind"] == "unavailable" and saved["falls_back"], saved
        print("PASS client: 409 with Tailscale off is unavailable and falls back")

        old = run_probe("old-protocol")
        if version.get("api_revision", 0) >= 34:
            assert old["kind"] == "failed" and not old["falls_back"], old
            assert "status 400" in old["message"], old
            print("PASS client: rex.tailnet.tcp.v1 on an API 34+ server is refused (400) without fallback")
        else:
            print(f"INFO client: API 32-33 server answered rex.tailnet.tcp.v1 with {old}")

        fallback = run_probe("fallback")
        assert fallback["fell_back"], fallback
        print("PASS client: a saved host's dial tries the machine's own network after 409")
        return 0
    finally:
        stop_proc(proc)
        shutil.rmtree(root, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
