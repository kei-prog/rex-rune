#!/usr/bin/env bash
# CI only. Use a disposable container with no secrets or writable host mounts.
set -euo pipefail
test "${GITHUB_ACTIONS:-}" = true
cd "$(dirname "$0")/.."
version=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["package"]["version"])')
distro=$1
image=$2
reference=$(mktemp -d "$RUNNER_TEMP/rex-rpm-reference.XXXXXXXX")
trap 'rm -rf -- "$reference"' EXIT
# Extract only the Debian data archive; DEBIAN/ is package metadata.
dpkg-deb -x "dist/rex-rune_${version}_amd64.deb" "$reference/x86_64"
dpkg-deb -x "dist/rex-rune_${version}_arm64.deb" "$reference/aarch64"
docker run --rm -i -v "$PWD/dist:/packages:ro" -v "$reference:/deb:ro" -w /packages \
    "$image" bash -euo pipefail -s -- "$version" "$distro" <<'BASH'
version=$1
distro=$2
native="./rex-rune-$version-1.x86_64.rpm"
case "$distro" in
    fedora) dnf -y install cpio diffutils rpmlint ;;
    opensuse) zypper --non-interactive install cpio diffutils expect sudo ;;
    *) exit 2 ;;
esac

for arch in x86_64 aarch64; do
    package="./rex-rune-$version-1.$arch.rpm"
    rpm -qip "$package"
    rpm -qlvp "$package"
    rpm -qp --requires "$package"
    test "$(rpm -qp --qf '%{NAME} %{VERSION}-%{RELEASE} %{ARCH}' "$package")" = "rex-rune $version-1 $arch"
    payload=$(mktemp -d)
    rpm2cpio "$package" | (cd "$payload" && cpio -idm --quiet)
    grep -qx 'channel=rpm' "$payload/usr/share/rex-rune/channel"
    test "$(stat -c '%a' "$payload/usr/share/rex-rune/channel")" = 644
    # Compare every payload file and symlink, except for the intentionally different marker.
    cp "/deb/$arch/usr/share/rex-rune/channel" "$payload/usr/share/rex-rune/channel"
    diff -r --no-dereference "/deb/$arch" "$payload"
    if command -v rpmlint >/dev/null; then
        # Keep the report alongside the payload comparison. Duplicate license texts stay
        # with their respective dependencies, and the release binary stays unchanged.
        # Expected: W: zero-perms for the rex-linux symlink (nFPM writes mode 0) and
        # E: not-listed-as-documentation for license files kept beside the .deb's layout.
        rpmlint "$package" || echo "rpmlint reported findings (status $?)"
    fi
done

case "$distro" in
    fedora)
        dnf -y --setopt=tsflags=nodocs install "$native"
        license_dir=/usr/share/doc/rex-rune
        cmp "/deb/x86_64$license_dir/LICENSE" "$license_dir/LICENSE"
        diff -r --no-dereference "/deb/x86_64$license_dir/licenses" "$license_dir/licenses"
        ;;
    opensuse)
        install_dir=$(mktemp -d)
        cp "$native" "$install_dir/"
        (
            cd "$install_dir"
            # Zypper reads confirmations from its controlling terminal.
            expect -f - <<'EXPECT'
set timeout 240
spawn bash -c {sudo zypper install --allow-unsigned-rpm ./rex-rune-*.rpm}
expect {
    -glob "*Continue?*" { send -- "y\r"; exp_continue }
    eof {}
    timeout { exit 1 }
}
exit [lindex [wait] 3]
EXPECT
        )
        ;;
esac
test "$(rex-rune --version)" = "rex-rune $version"
test "$(rex-linux --version)" = "rex-linux $version"
cmp /usr/bin/rex-rune /deb/x86_64/usr/bin/rex-rune
grep -qx 'channel=rpm' /usr/share/rex-rune/channel
case "$distro" in
    fedora) dnf -y remove rex-rune ;;
    opensuse) zypper --non-interactive remove rex-rune ;;
esac
if rpm -q rex-rune; then
    echo 'rex-rune is still installed' >&2
    exit 1
fi
test ! -e /usr/bin/rex-rune
test ! -L /usr/bin/rex-linux
test ! -e /usr/share/applications/dev.shuv.rex-rune.desktop
test ! -e /usr/share/rex-rune/channel
echo "$distro: install, version, payload and removal passed"
BASH
