#!/usr/bin/env python3
"""Check rex open on API 27 or newer with private Rex, Xvfb and a fake desktop opener.

Pass --rex to choose the Rex CLI (default /usr/bin/rex). REX_BIN defaults to
target/debug/rex-rune. Requires Xvfb, openbox and xdotool. Uses its own socket,
HOME, XDG directories and settings. The fake xdg-open records its argv and can
stay busy until the fixture releases it.
"""
import argparse
from contextlib import ExitStack
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
ACTION = "client.url.open"
URL = "https://example.com/"
SCHEMA = {
    "type": "object",
    "properties": {"url": {"type": "string"}},
    "required": ["url"],
    "additionalProperties": False,
}


def wait(check, message):
    deadline = time.monotonic() + 12
    while time.monotonic() < deadline:
        if result := check():
            return result
        time.sleep(0.05)
    raise AssertionError(message)


def exercise(root, rex, binary):
    # Preserve PATH for Xvfb and the client, with no inherited Rex, SSH or desktop session.
    path = os.environ["PATH"]
    os.environ.clear()
    os.environ.update(PATH=path, SHELL="/bin/sh")
    for key, name in (
        ("HOME", "home"), ("XDG_CONFIG_HOME", "cfg"), ("XDG_STATE_HOME", "state"),
        ("XDG_CACHE_HOME", "cache"), ("XDG_DATA_HOME", "data"),
        ("XDG_RUNTIME_DIR", "run"), ("TMPDIR", "tmp"),
    ):
        folder = root / name
        folder.mkdir(mode=0o700)
        os.environ[key] = str(folder)
    tempfile.tempdir = os.environ["TMPDIR"]

    argv_log = root / "opens.jsonl"
    argv_log.touch()
    release_openers = root / "release-openers"
    fake_opener = root / "xdg-open"
    fake_opener.write_text(
        f"#!{sys.executable}\nimport json, os, sys, time\nfrom pathlib import Path\n"
        f"with open({str(argv_log)!r}, 'a') as log:\n"
        "    log.write(json.dumps({\n"
        "        'argv': sys.argv[1:],\n"
        "        'LD_LIBRARY_PATH': os.environ.get('LD_LIBRARY_PATH'),\n"
        "        'PATH': os.environ.get('PATH'),\n"
        "    }) + '\\n')\n"
        f"release = Path({str(release_openers)!r})\n"
        "deadline = time.monotonic() + 20\n"
        "while not release.exists() and time.monotonic() < deadline:\n"
        "    time.sleep(0.05)\n"
    )
    fake_opener.chmod(0o700)
    os.environ["PATH"] = f"{root}{os.pathsep}{path}"
    os.environ["DBUS_SESSION_BUS_ADDRESS"] = f"unix:path={root}/no-desktop-bus"

    spec = importlib.util.spec_from_file_location("acceptance", ROOT / "scripts/rune-acceptance-x11.py")
    accept = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(accept)
    sock = root / "rex.sock"
    endpoint = f"unix://{sock}"
    init = root / "init.lua"
    init.touch()

    def cli(*args):
        return subprocess.run(
            [str(rex), "--autostart=false", "-S", endpoint, *args],
            cwd=root, text=True, capture_output=True, timeout=15,
        )

    def api(method, **args):
        call = cli("api", "call", method, json.dumps(args))
        assert call.returncode == 0, call.stderr
        return json.loads(call.stdout)

    def advertised(label):
        for client in api("client.list", kinds=["app"])["clients"]:
            if client.get("info", {}).get("label") == label:
                actions = api("client.inspect", client_id=client["client_id"])["actions"]
                action = next((a for a in actions if a["name"] == ACTION), None)
                if action:
                    return client["client_id"], action
        return None

    def check_result(call, refusal=None):
        if refusal is None:
            assert call.returncode == 0, call.stderr
        else:
            assert call.returncode != 0 and refusal in call.stderr, (call.returncode, call.stderr)

    def check_open(label, url, refusal=None):
        check_result(cli("-C", label, "open", url), refusal)

    def records():
        return [json.loads(line) for line in argv_log.read_text().splitlines()]

    def argv():
        return [record["argv"] for record in records()]

    def check_opener_env():
        for record in records():
            assert record["LD_LIBRARY_PATH"] is None, (
                f"xdg-open inherited LD_LIBRARY_PATH={record['LD_LIBRARY_PATH']!r}"
            )
            assert record["PATH"] == desktop.env["PATH"], (
                f"xdg-open PATH changed to {record['PATH']!r}"
            )

    with ExitStack() as stack:
        log = stack.enter_context((root / "server.log").open("w"))
        server = subprocess.Popen(
            [str(rex), "server", "run", "--listen", endpoint, "--restore=false",
             "--config", str(init), "--state-dir", str(root / "server")],
            cwd=root, stdout=log, stderr=subprocess.STDOUT,
        )
        stack.callback(accept.stop_owned, server)
        wait(sock.is_socket, "private Rex socket did not appear")
        version = json.loads(cli("version", "--json").stdout)
        assert version["api_revision"] >= 27, version
        print(f"Rex {version['rex_version']} (server API {version['api_revision']})", flush=True)
        session = api("session.create", label="Private URL open", initial_windows=[{
            "layout": {"type": "block", "block": {
                "flavor": "com.superlogical.terminal.shell",
                "options": {"command": ["/bin/sh"]},
            }},
        }])["session_id"]
        desktop = accept.Desktop()
        stack.callback(desktop.close)
        stack.callback(release_openers.touch)
        for label, enabled in (("url-open-off", False), ("url-open-on", True)):
            config = root / f"{label}.json"
            config.write_text(json.dumps({
                "client_label": label,
                "hosts": [{"label": "Private", "endpoint": endpoint, "remote_control": enabled}],
                "notifications": {"system_notifications": False},
                "sync_shared_hosts": False,
            }))
            log = stack.enter_context((root / f"{label}.log").open("w"))
            desktop.launch(session, config, binary=str(binary), log=log)
            client_id, action = wait(lambda: advertised(label), f"{label} did not advertise {ACTION}")
            assert action["kind"] == "client" and action["args"] == SCHEMA, action
        check_open("url-open-off", URL, "Remote control is off")
        check_open("url-open-on", "file:///etc/passwd", "Only well-formed absolute HTTP or HTTPS")
        assert argv() == [], "a refused request reached xdg-open"
        check_open("url-open-on", URL)
        wait(lambda: argv() == [[URL]], "xdg-open did not receive exactly the expected argv")
        check_opener_env()

        def perform(url, refusal=None):
            # Supply the original string directly so any canonicalization is Rune's.
            result = cli("api", "call", "client.perform", json.dumps({
                "client_id": client_id, "action": ACTION, "args": {"url": url},
            }))
            check_result(result, refusal)

        expected = [[URL]]
        for c in ("\u202e", "\u200b", "\ufeff"):
            perform(f"https://example.com/a{c}b", "Only well-formed absolute HTTP or HTTPS")
        assert argv() == expected, "a literal Unicode format character reached xdg-open"
        for sent, canonical in (
            ("HTTPS://EXAMPLE.COM", "https://example.com/"),
            ("HTTPS://bücher.example/é", "https://xn--bcher-kva.example/%C3%A9"),
            ("http://example.com/%2F?q=some%20text&a=2", "http://example.com/%2F?q=some%20text&a=2"),
        ):
            perform(sent)
            expected.append([canonical])
            wait(lambda: argv() == expected, f"expected one canonical argument: {canonical}")
        perform("http://example.com/overflow", "Too many desktop URL openers")
        assert argv() == expected, "a fifth opener was launched"
        release_openers.touch()

        def reopened():
            result = cli("-C", "url-open-on", "open", "http://example.com/reopened")
            if result.returncode != 0:
                check_result(result, "Too many desktop URL openers")
                return False
            return True

        wait(reopened, "no opener slot returned after the fake openers exited")
        expected.append(["http://example.com/reopened"])
        wait(lambda: argv() == expected, "reopened URL did not reach the opener")
        perform("http://example.com/rate-limited", "five link open attempts in 30 seconds")
        assert argv() == expected, "the per-host limiter let a sixth URL through"
        check_opener_env()
        print("PASS schema, consent, URL refusals, canonical argv, busy cap, slot recovery and host rate",
              "and clean opener environment")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rex", type=Path, default=Path("/usr/bin/rex"))
    args = parser.parse_args()
    binary = Path(os.environ.get("REX_BIN", ROOT / "target/debug/rex-rune")).resolve()
    for tool in (str(args.rex.resolve()), str(binary), "Xvfb", "openbox", "xdotool"):
        if not shutil.which(tool):
            parser.error(f"{tool} required")
    sys.dont_write_bytecode = True
    with tempfile.TemporaryDirectory(prefix="rex-url-open-") as folder:
        root = Path(folder)
        try:
            exercise(root, args.rex.resolve(), binary)
        except Exception:
            for log in sorted(root.glob("*.log")):
                print(f"{log.name}:\n{log.read_text(errors='replace')[-4000:]}", file=sys.stderr)
            raise
        finally:
            tempfile.tempdir = None


if __name__ == "__main__":
    main()
