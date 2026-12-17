#!/bin/sh
# Start an AppImage on a private Xvfb display and wait for its X11 window.
#
# Run inside a disposable, unprivileged container (release.yml's appimage-smoke job uses
# ubuntu:22.04 with only Xvfb, xauth, x11-utils, Mesa's software GL and fontconfig, and no
# network), as a user other than root:
#     sh scripts/appimage-x11-smoke.sh path/to/rex-rune-X.Y.Z-ARCH.AppImage
# Fails if xkbcommon or Xcursor is installed (the image would then not test the AppImage's own
# copies),
# if the client exits or reports a missing library, or if no window appears within
# REX_SMOKE_TIMEOUT seconds (default 15). Prints the client's output on failure.
# Everything it writes is under a temporary folder it removes. No Rex server is involved:
# the client starts with nothing to attach to and must still open its window.
set -eu

appimage=$(readlink -f -- "$1")
timeout=${REX_SMOKE_TIMEOUT:-15}
test -x "$appimage"
if [ "$(id -u)" = 0 ]; then
    echo 'Run the smoke test as a user other than root' >&2
    exit 1
fi
for package in libxkbcommon0 libxkbcommon-x11-0 libxcb-xkb1 libxcursor1; do
    if dpkg -s "$package" > /dev/null 2>&1; then
        echo "$package is installed: the AppImage's fallback copy of it would not be tested" >&2
        exit 1
    fi
done

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/home" "$work/tmp" "$work/config" "$work/data" "$work/cache" "$work/state" "$work/runtime"
chmod 700 "$work/runtime"
export HOME="$work/home" TMPDIR="$work/tmp" XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data"
export XDG_CACHE_HOME="$work/cache" XDG_STATE_HOME="$work/state" XDG_RUNTIME_DIR="$work/runtime"
export RUNE_GPU_BACKEND=gl LIBGL_ALWAYS_SOFTWARE=1 APPIMAGELAUNCHER_DISABLE=1 NO_AT_BRIDGE=1
unset WAYLAND_DISPLAY LD_LIBRARY_PATH APPDIR || true

# Runs under xvfb-run with DISPLAY set: start the client, then poll the root window's tree.
cat > "$work/inside.sh" <<'EOF'
set -u
log="$1" timeout="$2" appimage="$3"
"$appimage" --appimage-extract-and-run > "$log" 2>&1 &
pid=$!
deadline=$(( $(date +%s) + timeout ))
status=1
while [ "$(date +%s)" -lt "$deadline" ]; do
    if ! kill -0 "$pid" 2> /dev/null; then
        wait "$pid"
        echo "The client exited with status $? before it opened a window" >&2
        status=2
        break
    fi
    if xwininfo -root -tree 2> /dev/null | grep -q -i 'rex'; then
        xwininfo -root -tree | grep -i 'rex'
        status=0
        break
    fi
    sleep 0.5
done
[ "$status" = 1 ] && echo "No Rex window appeared within $timeout seconds" >&2
if kill -0 "$pid" 2> /dev/null; then
    kill -TERM "$pid" 2> /dev/null
    for _ in 1 2 3 4 5 6 7 8 9 10; do kill -0 "$pid" 2> /dev/null || break; sleep 0.5; done
    kill -KILL "$pid" 2> /dev/null || true
fi
wait "$pid" 2> /dev/null || true
exit "$status"
EOF

status=0
: > "$work/client.log"
xvfb-run -a -s '-screen 0 1280x800x24 -nolisten tcp' \
    sh "$work/inside.sh" "$work/client.log" "$timeout" "$appimage" || status=$?
if grep -E -i 'could not be loaded|cannot open shared object|error while loading shared libraries|undefined symbol|GLIBC_[0-9.]+. not found' "$work/client.log" > /dev/null; then
    echo 'The client reported a missing library' >&2
    status=3
fi
if [ "$status" != 0 ]; then
    echo '--- client output ---' >&2
    cat "$work/client.log" >&2
    exit 1
fi
echo 'The AppImage opened its X11 window'
