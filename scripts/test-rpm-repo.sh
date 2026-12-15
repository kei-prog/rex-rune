#!/usr/bin/env bash
# Mount only the public site. Exercise the published config with a local origin.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["package"]["version"])')
docker run --rm -i -v "$1:/public:ro" "$2" bash -euo pipefail -s -- "$version" <<'BASH'
version=$1
cp -r /public /site
cd /site
rpm --version
rpm --import rex-linux-archive-key.asc
if ! command -v gpg >/dev/null; then
    dnf -y install gnupg2
fi
gpg --batch --import rex-linux-archive-key.asc
for arch in x86_64 aarch64; do
    metadata="rpm/$arch/repodata/repomd.xml"
    gpg --batch --verify "$metadata.asc" "$metadata"
    for release in 0.0.1 "$version"; do
        rpm -Kv "rpm/$arch/rex-rune-$release-1.$arch.rpm" | grep -i 'EdDSA/SHA512 signature.*: OK'
    done
done
if command -v zypper >/dev/null; then
    client=zypper
else
    client=dnf
fi
sed 's|https://pkg.shuv.dev|file:///site|g' "rpm/$client/rex-rune.repo" > rex-rune.repo
grep -qx 'gpgcheck=1' rex-rune.repo
grep -qx 'repo_gpgcheck=1' rex-rune.repo
if [[ $client == dnf ]]; then
    grep -qx 'metadata_expire=1h' rex-rune.repo
    cp rex-rune.repo /etc/yum.repos.d/
    dnf -y --repo=rex-rune makecache
    dnf -y install rex-rune
else
    grep -qx 'type=rpm-md' rex-rune.repo
    grep -qx 'pkg_gpgcheck=1' rex-rune.repo
    zypper --non-interactive ar /site/rex-rune.repo
    zypper --non-interactive refresh rex-rune
    zypper --non-interactive install rex-rune
fi
test "$(rex-rune --version)" = "rex-rune $version"
grep -qx 'channel=rpm' /usr/share/rex-rune/channel
echo "$client: installed rex-rune $version"
if [[ $client == dnf ]]; then
    dnf -y --setopt=clean_requirements_on_remove=0 remove rex-rune
    dnf -y install rex-rune-0.0.1-1
    test "$(rex-rune --version)" = 'rex-rune 0.0.1'
    dnf -y upgrade rex-rune
else
    zypper --non-interactive remove rex-rune
    zypper --non-interactive install 'rex-rune=0.0.1-1'
    test "$(rex-rune --version)" = 'rex-rune 0.0.1'
    zypper --non-interactive update rex-rune
fi
test "$(rex-rune --version)" = "rex-rune $version"
echo "$client: upgraded 0.0.1 fixture to rex-rune $version"
if [[ $client == dnf ]]; then
    dnf -y remove rex-rune
    clean=(dnf clean all)
    refresh=(dnf -y --repo=rex-rune --refresh makecache)
    install=(dnf -y --repo=rex-rune install rex-rune-0.0.1-1)
    # dnf5 can skip an unavailable repository and still report makecache success.
    check=(dnf -y --repo=rex-rune --refresh install rex-rune-0.0.1-1)
else
    zypper --non-interactive remove rex-rune
    clean=(zypper clean --all rex-rune)
    refresh=(zypper --non-interactive refresh --force rex-rune)
    install=(zypper --non-interactive --no-refresh install 'rex-rune=0.0.1-1')
    check=("${refresh[@]}")
fi
test ! -e /usr/bin/rex-rune
if rpm -q rex-rune; then exit 1; fi
# Metadata must verify, but the indexed RPM has no signature.
"${clean[@]}"
mv rpm/x86_64 signed
mv unsigned rpm/x86_64
"${refresh[@]}"
if "${install[@]}" > /tmp/unsigned 2>&1; then
    cat /tmp/unsigned
    exit 1
fi
cat /tmp/unsigned
grep -Eiq 'package.*not signed|file is unsigned' /tmp/unsigned
if rpm -q rex-rune; then exit 1; fi
echo "$client: rejected unsigned RPM under signed metadata"
# Restore the signed package so only the metadata check can reject it.
"${clean[@]}"
mv rpm/x86_64 unsigned
mv signed rpm/x86_64
# Still well-formed XML, but the unmodified detached signature must now fail.
echo '<!-- changed -->' >> rpm/x86_64/repodata/repomd.xml
if "${check[@]}" > /tmp/refusal 2>&1; then
    cat /tmp/refusal
    exit 1
fi
cat /tmp/refusal
grep -Ei 'signature verification (failed|error)|Bad PGP signature' /tmp/refusal
echo "$client: removal and rejection of tampered repomd.xml passed"
BASH
