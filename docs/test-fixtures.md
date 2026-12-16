# Test fixtures: who owns a test's files

A test that writes files owns them, and nothing else's.

## The rule

- A fixture creates a folder of its **own**, under the temporary directory the run was given
  (`TMPDIR`, through `std::env::temp_dir()`), with a name nothing else holds. Creation is
  exclusive (`create_dir`, which fails on an existing path), so a folder already on disk is
  never adopted, emptied or removed — a name that looks like a process id or a counter is not
  proof that this run made it.
- The folder is removed when its owner drops: on success, on a failed assertion and while the
  test unwinds. No test removes its files by hand for cleanup.
- A window relaunched on the same settings path **borrows by test-helper convention**, not
  a Rust lifetime: keep its owning window alive through use. If it must outlive that window,
  use `relaunch_owning` to transfer the guard.
- Never change `TMPDIR` (or any environment variable) inside a test: tests run in parallel in
  one process. Set it in the environment of the run, which every process and child inherits.
- Nothing falls back to a shared `/tmp`: if the run's temporary directory is unusable, the
  fixture says so instead of writing somewhere else.

## Where it lives

- `src/app/scratch.rs`: `Folder` for the app's headless tests, and `claim`, the exclusive
  creation it uses. `Workspace::test_folder` holds the folder a test window's settings file is
  in (`#[cfg(test)]`, `None` for a relaunch and for production).
- `src/download/tests.rs`: `Temp` for the download core's tests, made the same way.
- `src/app/downloads_tests.rs`: each test's downloads folder is a `Folder`, not a bare path.
- `src/app/mock_rex_tests.rs`: `MockRex`, the thread and localhost port of a mock Rex server
  that a real host worker connects to. Dropping it stops the server wherever it waits and waits
  up to 5 seconds to join the thread, so a drop never hangs and a test that fails before the
  worker connects leaves no thread or open port behind (#404). A thread still running after
  that is left detached, with a line on stderr. The app's `HoldingRex` and home `Fake`
  servers use it. The connection tests' servers run as tasks on the test's own runtime and end
  with it.

## Running the suite privately

The suite writes only where the run sends it. A private run keeps every file out of a shared
temporary directory and out of the real home:

```sh
mkdir -p "$HOME/.cache/agent-ws"
RUN=$(mktemp -d "$HOME/.cache/agent-ws/rex-tests.XXXXXXXX")
trap 'rm -rf -- "$RUN"' EXIT
mkdir "$RUN/tmp" "$RUN/home"
TMPDIR="$RUN/tmp" HOME="$RUN/home" cargo test --locked --all-features
```

`TMPDIR` and `HOME` are set for the whole run, not per test: the test process and every child
it starts inherit them, and the app's `~` display keeps its CI meaning (`TMPDIR` outside
`HOME`). After a clean run, `"$RUN/tmp"` is empty again; the shell's trap removes only the
run directory it exclusively created. Stop and report disk or inode exhaustion instead of
sweeping shared temporary directories or caches.

## Sockets in private scripts

A Unix socket's path has room for 107 bytes on Linux, which a deeply nested private `HOME` or
`TMPDIR` can use up. `scripts/private_sockets.py` gives a script the folder for its sockets
(its runtime directory, its D-Bus bus, its Wayland display and its Rex server's socket): the
script's own folder when every socket fits there, otherwise a short folder it makes under
`/tmp` with `tempfile.mkdtemp` and removes when it ends, failed or stopped by SIGTERM runs
included. `server-settings-x11.py`, `restart-after-update-wayland-private.py` and
`window-controls-private.py` use it. It is the only folder these three Linux scripts make under
`/tmp` instead of the run's `TMPDIR` (Xvfb keeps its own display lock and socket there), and
the folder is still their own exclusive one.

## What the tests prove

- A folder is under the run's `TMPDIR`, two fixtures get different folders, and dropping one
  removes its files while a sibling folder stays.
- A name that is already on disk is refused, and what it holds stays.
- A test that fails after making its folder still removes it.
- A mock Rex server dropped before any client connects stops at once: its thread ends and its
  port refuses connections.
- A relaunched window leaves the first window's file alone, and the window that made the folder
  removes it when it drops.
- Path-display checks require an exact fitting path, meaningful retained text at both ends of
  a shortened path, and the dialog's exact full accessible folder identity. Known wrong paths
  and generic `…downloads` labels are rejected without using the display producer as oracle.
- The custom-settings import test explicitly supplies `custom-settings.json` inside its owned
  folder, so hardcoding the default `workspace.json` notice is detected.

## Remaining gaps

The settings, shortcuts, typography and recent-path fixtures in `src/settings*` use
`tempfile` folders of their own, and the app's font-override, theme-picker and OMP fixtures
use `Folder`s, so a full run leaves no `rex-*.json` file or `.json.lock` sidecar behind (#259).
These still write PID-named files directly under `std::env::temp_dir()` and clean up by hand,
so they honour `TMPDIR` (a private run keeps their files private) but a failing test can leave
one behind: the fixtures in `src/app/fonts.rs`, `src/connection/tests.rs`, `src/ssh.rs`,
`src/ssh/setup.rs`, `src/update.rs`, `src/upload.rs`, `src/terminal_theme.rs` and
`src/bin/update_probe.rs`, plus the screenshot fixtures in the capture tests. Moving one to a
`Folder`-style guard is a small change. `Cleanup::keep` in the production installer is not a
test fixture and is unchanged.
