# Publishing a binary release

`.github/workflows/release.yml` builds natively on Ubuntu 24.04 for x86-64 and ARM64, except the AppImages, which it builds in an Ubuntu 22.04 container on the same runners (see [AppImages](#appimages)). Both architectures must pass formatting, Clippy, application tests, SDK tests, packaging and install/uninstall checks before publication. The toolchains come from `mise.toml`. No client auto-update code is included in the signed-release pipeline.

## Release sequence

Complete the [owner setup](#owner-setup-before-the-first-signed-release) before the first signed tag. The owner approved CI custody: signing runs in `publish`, inside the `release` environment (restricted to `v*` tags, with no required reviewer configured). The isolated signing step can be replaced with [manual signing](#manual-or-offline-signing).

1. Update the version in `Cargo.toml`, the `rex-rune` entry in `Cargo.lock`, and `nix/package.nix`; update `CHANGELOG.md` and installation examples as needed.
2. Commit and push to `master`. Run **Binary release** manually in GitHub Actions to test without publishing (`gh workflow run release.yml --ref master`, no inputs). Use the candidate branch instead of `master` to test changes to the workflow before merging. The `release-tools` job tests the manifest and signs/verifies fixture metadata using encrypted throwaway keys, deleted at test exit. The separate `manual-signing-test` job gathers real build artifacts, generates metadata, and signs/verifies it with an encrypted throwaway minisign key pair in `$RUNNER_TEMP`, then deletes the key pair. It has only `contents: read`, no environment, and no production secrets. **`publish` never runs on `workflow_dispatch`, even when run on a tag**. Manual runs do not create attestations or enter the `release` environment.
3. After checking the results, create and push an annotated tag matching the package version, for example `git tag -a v0.5.0 -m 'Rex Rune 0.5.0'` and `git push origin v0.5.0`. Only stable `vX.Y.Z` versions are supported by the manifest generator.
4. The tag workflow rebuilds all twelve packages (two `rex-rune` tarballs, two [bridge tarballs](#the-rex-linux-bridge), two `.deb`s, two `.rpm`s, two [AppImages](#appimages), two pacman packages). The `build` job makes everything but the AppImages on Ubuntu 24.04; the `appimage` job makes those in an Ubuntu 22.04 container and `appimage-smoke` tests them. The `rpm-tests` job compares both RPM payloads with their corresponding Debian packages and tests the [signed RPM repository](#signed-rpm-repository) in Fedora, AlmaLinux and openSUSE containers. The separate `attest` job attests all packages using `actions/attest-build-provenance`. `publish` requires successful attestation and proceeds on `v*` tags without pausing because no required reviewer is currently configured on the `release` environment (if a required reviewer is added later, inspect the triggering commit and workflow before approving the deployment). Builds have no signing secrets; `publish` alone receives them.
5. `publish` gathers both architectures, writes `SHA256SUMS`, generates `latest.json`, and uploads both as the separate `unsigned-release-metadata` artifact **before signing**, so they remain available if signing fails. It also copies `packaging/install/install.sh` byte for byte into `dist/`, signs all three files (the two metadata files and installer), verifies each signature and exact trusted comment against the repository's public keys and candidate tag, and rechecks packages ↔ `SHA256SUMS` ↔ `latest.json` consistency. **A tag run fails closed** if either secret, either public-key file, or a valid signature is missing. Nothing is published on failure.
6. Only after verification does the job create a draft and upload **all twenty assets** (twelve packages, two detached OpenPGP pacman signatures, `SHA256SUMS`, `SHA256SUMS.minisig`, `latest.json`, `latest.json.minisig`, `install.sh`, `install.sh.minisig`), then publish and mark latest. The same approved job rebuilds and signs the package repository; a separate Pages job deploys its public artifact. Check the assets and attestations. Never move published tags, replace assets, or retrofit signatures onto old releases.
7. After `publish`, the separate `nix-cachix` job runs once per architecture in the isolated `cachix` environment, which holds only the Cachix token and never the `release` signing keys. It substitutes (or builds) the `x86_64-linux` and `aarch64-linux` Nix package outputs with a Cachix CLI from `flake.lock`'s nixpkgs, checks the binaries and pushes them. It moves the rolling `release-<system>` pin (`--keep-revisions 10`) only when the tag is at or above the highest published stable `vX.Y.Z` release, not GitHub's Latest, which is whichever release published last; runs for one architecture are serialized. Pinning is best effort when tag runs overlap: a newer run can replace a pending `nix-cachix` job, so rerun a canceled or failed job for the newest release, or recover it with `cachix-pin.yml` or the manual steps below. It blocks neither publication nor the Pages deployment. A failed `nix-cachix` job can be rerun: on an older tag it still pushes `./result` if missing but leaves the pin alone, so an older tag never rolls the pin back. `nix-cachix` needs all of `publish`, including `build-repo-site.py` after the GitHub release goes live; if `publish` fails after creating the release, `nix-cachix` is skipped. To recover, fix and rerun `repo.yml` for the package site, then run `gh workflow run cachix-pin.yml --ref master -f tag=vX.Y.Z`: in the same `cachix` environment and pin concurrency group, without the `release` signing keys, it checks that the tag is a published stable release, builds or substitutes it on both architectures, pushes it and moves the pin under the same highest-release guard (it also backfills a release published before the cache existed). Without `-f tag` it pushes the workflow ref and pins nothing. As a local fallback, for each of `x86_64-linux` and `aarch64-linux`, from a checkout of the exact release tag: run `nix build .#packages.<system>.rex-rune` (it substitutes from Cachix if `master` CI cached the commit and builds from source on a cache miss), take `out="$(readlink -f ./result)"`, run `cachix push rex-rune "$out"`, and run `cachix pin rex-rune "release-<system>" "$out" --keep-revisions 10` only if the tag is still the highest published stable release. See [the Nix binary cache](nix.md#binary-cache-cachix).

The manifest is a release asset at:

- `https://github.com/shuv1337/rex-rune/releases/latest/download/latest.json`
- `https://github.com/shuv1337/rex-rune/releases/latest/download/latest.json.minisig`

Its schema is `1`, product is `rex-linux` ([why](#the-rex-linux-bridge)), and both `x86_64-linux-gnu` and `aarch64-linux-gnu` targets are mandatory. Each target has `min_glibc`, two version-specific tarball URLs (`archive` for current clients, `tarball` for the 0.7.x updater), Debian, RPM, AppImage and pacman filenames, and sizes and SHA-256 digests for each package. The generator checks all twelve package hashes against `SHA256SUMS`; missing, extra, duplicate, malformed or mismatched entries fail. Output is stable for fixed inputs. `published` records metadata generation time (before publication), using an RFC 3339 Pacific Time offset (PST/PDT); `--published` allows a fixed timestamp for reproducibility. There is **no expiry**.

`update_from` is currently `0.4.2`, the current compatible tarball layout, not a claim that that version already has an updater. Raise the workflow's explicit floor only when an installation-layout change requires a manual reinstall. `min_glibc` defaults to `2.39`; change `--min-glibc` with any future build baseline change. It is the floor of the tarball the updater installs (and of the `.deb`, `.rpm` and pacman packages); the AppImage's own floor is 2.35 (see [AppImages](#appimages)), and an AppImage install only reads the manifest to name the next AppImage, so the field and the schema stay as they are. Trusted signature comments name the product id, tag and file, for example `rex-linux v0.8.0 latest.json`.

## The rex-linux bridge

The client was `rex-linux` through 0.7.x. Four things keep that name so those installs can reach a renamed release, and each has a cost if it changes:

| Kept | Where | Who depends on it |
| --- | --- | --- |
| Product id `rex-linux` | `latest.json`'s `product`; the trusted comment of all three signatures | The updater in every 0.7.x client refuses any other. Current clients and `install.sh` check the same id, so there is one signing namespace |
| Bridge tarballs `rex-linux-<version>-<target>.tar.gz` | Release assets; `tarball` in `latest.json` | The 0.7.x updater's **Update now**. `scripts/test-bridge.py` holds them to its rules |
| The `rex-linux` command | A link in the pacman package, the `.deb`, the `.rpm`, the Nix package and upgraded `install.sh` installs; `--version` answers `rex-linux X.Y.Z` through it | The 0.7.x updater, which runs `bin/rex-linux --version` before installing; users' scripts and key bindings |
| Repository `[rex-linux]`, `rex-linux.db`, `rex-linux-archive-key.asc` | pkg.shuv.dev | Every `pacman.conf` that already has the repository. The package inside is `rex-rune-bin`, which replaces `rex-linux-bin` |

[Self-update behavior](self-updates.md#updating-from-rex-linux-07x) describes what the client does after the old updater has installed it.

Two things in installed 0.7.x clients cannot be met and are answered in words. Its update notice for a `.deb` install names `rex-linux_<version>_<arch>.deb`, which does not exist: the release notes' first paragraph says to take `rex-rune_*.deb`. And a copy of its `install.sh` that someone kept picks the bridge tarball by name and runs the `install.sh` inside it: that script installs nothing and names the current installer.

**Retiring the bridge.** Keep it for as long as 0.7.x installs should update in place. To end it, in one release: raise `--update-from` in `release.yml` to the first renamed version, so a 0.7.x client reports that a manual upgrade is required and does not download; stop building the bridge tarballs and point `tarball` at the `rex-rune` archive; and remove the `rex-linux` links, `src/legacy.rs` and `migrate_legacy_install`. The product id and the repository name cost nothing to keep, and changing either cuts off installed clients, so leave them unless a second manifest or repository is published beside them first.

`latest.json` cannot gain targets other than the two Linux ones while 0.7.x clients read it: their updater rejects a manifest that names any other target. Releases for another platform need their own manifest.

## Owner setup before the first signed release

**CI custody and both public trust roots are configured.** As last recorded, the owner approved agent generation of the encrypted CI key and random passphrase, private setup files were shredded after upload, and `RELEASE_MINISIGN_KEY` and `RELEASE_MINISIGN_PASSWORD` remain present as environment secrets in `release` (with no repository-wide secrets). Publication today is gated by the `release` environment's `v*` tag deployment policy (with administrator bypass disabled) together with the active tag rulesets on `refs/tags/v*` (`release-tag-creation` restricts creation to repository admins; `release-tag-no-mutation` prohibits updates and deletion without bypass), and no required reviewer is configured on the `release` environment. The owner can add `shuv1337` as a required reviewer on the `release` environment if a manual approval pause is wanted. Immutable releases are enabled.

The committed CI key is `packaging/keys/release.pub`:

- Minisign key ID: `A1FD78C27652816E`.
- SHA-256 fingerprint (decoded 42-byte minisign public-key record):
  `9e779605311a46a5287d6c9b25eb2083fb17447454239c7d66f1ecebe336d0c6`.

The committed offline recovery key is `packaging/keys/release-backup.pub`:

- Minisign key ID: `368EA1A12E2721F3`.
- SHA-256 fingerprint (decoded 42-byte minisign public-key record):
  `d9fe424ca8b20725e11d6039c39445d38a33023a8d366c69e0612a1c3528de76`.

Both complete public values are in the [public-key registry](../packaging/keys/README.md).
Only the backup public half was supplied; its private key and passphrase remain
on the owner's separate backup machine and must never be uploaded to CI.
Keep recoverable offline copies of the backup secret and passphrase.

**Both required public-key files are present; a tag release no longer fails
for a missing public key.** It still fails closed on missing secrets or invalid
signatures. A passing manual test uses throwaway keys, never enters `release`,
and does not validate the stored production secrets. Do not regenerate either
configured key just to repeat setup.

Do not paste a private key or password into chat, a PR, the repository, or a command-line argument. The backup private key must never reach GitHub. The OpenPGP package key and Pages serve pacman and RPM clients at `https://pkg.shuv.dev`; APT remains later work. The package secrets are `PACKAGE_SIGNING_KEY` and `PACKAGE_SIGNING_PASSPHRASE`, not `APT_SIGNING_KEY`. See the [operator walkthrough](auto-update-operator-walkthrough.md#4-the-package-site-and-key-custody-u2) for custody, fingerprints, DNS verification, and the no-dangling-CNAME teardown order.

Setup reference for a fresh repository or deliberate rotation (do not overwrite the existing CI key):

1. **Two password-protected minisign key pairs.** On a trusted machine, outside any checkout, run the following yourself. Minisign prompts for passwords. Create the backup pair on your offline machine instead; bring back only its public half. Keep the backup secret and its password offline in two secure places.

   ```sh
   umask 077
   # On the trusted signing machine, in a private directory outside the repo:
   minisign -G -p release.pub -s rex-linux-release.key
   # On the offline backup machine:
   minisign -G -p release-backup.pub -s rex-linux-release-backup.key
   ```

2. **Commit only the two public files**, as `packaging/keys/release.pub` and `packaging/keys/release-backup.pub`, in a reviewed change. Record both public-key values, minisign key IDs and SHA-256 fingerprints of the decoded 42-byte minisign public-key records in the public-key README, replacing the pending-setup wording; keep the README and this document's key IDs and fingerprints in sync. Never commit a throwaway test key as a trust root. The signing helper requires both public files and accepts signatures from either; the later client PR will embed both.

   ```sh
   # From the checkout, after copying only public files from the machines above:
   install -m 644 /path/to/public/release.pub packaging/keys/release.pub
   install -m 644 /path/to/public/release-backup.pub packaging/keys/release-backup.pub
   git add packaging/keys/release.pub packaging/keys/release-backup.pub
   ```

3. **Create and protect the GitHub environment `release` before adding secrets** at <https://github.com/shuv1337/rex-rune/settings/environments>. **GitHub automatically creates an unprotected `release` environment the first time a run references it if it does not already exist.** Do not rely on that automatic creation: explicitly create it, configure its protections, and verify them before adding any secrets. Add **shuv1337 as required reviewer**, disable administrator bypass of protection rules, and allow only `v*` tags under **Selected branches and tags** (no branches). Leave “Prevent self-review” off for the single-maintainer workflow, or designate a second human reviewer if enabling it. Verify the protections before supplying secrets; a workflow's `environment:` declaration alone does not configure them.

4. **Create these two environment secrets**, not repository-wide secrets. The key secret is the complete password-encrypted minisign secret-key file, not base64 wrapped. Supply the password interactively when `gh` prompts; never put it into shell history. Do not upload the offline key.

   ```sh
   gh secret set RELEASE_MINISIGN_KEY --repo shuv1337/rex-rune --env release < /secure/path/rex-linux-release.key
   gh secret set RELEASE_MINISIGN_PASSWORD --repo shuv1337/rex-rune --env release
   # Lists names, not secret values:
   gh secret list --repo shuv1337/rex-rune --env release
   ```

5. **Create an active tag ruleset for `v*`** at <https://github.com/shuv1337/rex-rune/settings/rules>. Restrict tag creation to the maintainer (repository-admin bypass for creation), and restrict updates and deletion. Never use that bypass to move/delete a release tag. This controls who can start a release; it does not replace reviewing the commit before granting the signing environment access.

6. **Enable immutable releases** in the repository's Settings → General → Releases before the first signed release. Drafts remain editable; publication locks their assets and tag. The latest-release pointer remains editable. Existing releases are not retroactively signed or made immutable by this workflow.

7. Run the local tests below and, when ready, a manual **Binary release** run. Inspect its `test-release-metadata` artifact and verify it with the included throwaway public keys (`--keys-dir` pointing to those keys). These test keys are not release trust roots. Confirm the environment protections in Settings before pushing any release tag; manual runs intentionally do not enter that environment. Attestation permissions (`id-token: write`, `attestations: write`) are scoped only to the tag-push `attest` job; `build` has only `contents: read`. No extra signing secret is needed for provenance.

## Arch repository and install provenance

`arch-package` runs `scripts/package-arch.py` after both native builds. It renders
`packaging/arch/PKGBUILD.in` with both real tarball hashes, invokes real `makepkg`
in a digest-pinned Arch container, and compares executable bytes. No signing
secret is present. The package is `rex-rune-bin`, which provides, conflicts with
and replaces `rex-linux-bin`, its name before the rename; no AUR push is configured.

Inside the protected `publish` job, `sign-packages.py` imports only the signing
subkey into a temporary GnuPG home. It refuses a secret primary, an uncommitted
key/subkey, and a subkey with under 180 days until expiry. Packages and detached
signatures become immutable release assets. `build-repo-site.py` then rebuilds
from the newest five signed immutable stable releases, verifies signed checksums
and package signatures, embeds package signatures with real `repo-add`, and signs
both databases. Only the newest release enters the database, so once that is
`rex-rune-bin` every `pacman -Syu` offers the replacement; older package files of
either name stay downloadable. No secret is mounted into Docker. Pages deployment has only
`pages: write` and `id-token: write`, not signing secrets.

For a failed site deploy or withdrawal, run `repo.yml` on a tag containing the
workflow, with optional `exclude=X.Y.Z`; its `rebuild` job runs in the
`release` environment (`v*` tags only, with no required reviewer currently
configured). It never
modifies releases. Before the first pacman release, its explicit `bootstrap`
mode on master serves only the certificate and a not-yet-available landing page.
The walkthrough has the exact pacman setup and hosting health checks.

Official builds embed `REX_RUNE_CHANNEL=official`, Nix builds `nix`, and source
builds default to `source`. Every install method (pacman `rex-rune-bin`, `.deb`, `.rpm`,
Nix, tarball or `install.sh`) installs only the `rex-rune` desktop client, its
`.desktop` launcher and icons, and never installs, replaces or shadows the `rex`
server. Packages carry a `share/rex-rune/channel` marker and a `rex-linux` link
to the client.
Tarball installation writes the schema-1 path/version/SHA-256 receipt described
in the walkthrough; source installation and uninstall invalidate it. The client
reads these markers and receipts to show channel-specific upgrade guidance in
the in-app update notice and `Settings → Updates`. Verified install.sh installs
under `~/.local` can use **Update now**; all other channels retain package-manager
or manual guidance, except for pacman's separate package-owned update helper.
The RPM marker is `channel=rpm` and only offers package-manager guidance.
See [self-update behavior and validation](self-updates.md).

## Signed RPM repository

The site serves `rpm/$basearch/` for x86_64 and aarch64. Both use the same
five-release window and exclusions as pacman. Every release after v0.20.1
must supply both RPMs. All retained RPM versions enter the index. If the
window contains no RPM release, the site still serves pacman and labels RPM
as pending. Bootstrap and pending builds publish no RPM configuration.

The immutable GitHub RPMs have no embedded RPM signature. The minisign-signed
`SHA256SUMS`, `latest.json` hashes and GitHub build attestations identify those
exact downloads. After verifying the signed checksums, the builder checks the
RPM name, version, release and architecture and uses `rpmsign --addsign` on
**separate copies**. Those copies have different file hashes. The builder
checks each embedded Ed25519 signature against the archive certificate in an
isolated RPM database before running `createrepo_c`. It checks the index for
missing packages, signs each `repodata/repomd.xml` with a detached armored
`.asc` signature and serves the certificate beside it as `repomd.xml.key`.
Signing runs on the runner with the existing package subkey. The Pages job
receives only public files.

The RPM signature time comes from the immutable RPM's build timestamp, or
the signing subkey's creation time if it is newer. The file mtime also uses
the build timestamp because it appears in `primary.xml`. With the same
subkey and tools, a rebuild preserves package bytes and cached checksums.
The metadata signature uses the actual signing time. The site builder
fails above **900,000,000 bytes** across the entire Pages tree, leaving
headroom under the 1 GB limit.

[Both client configurations](install.md#signed-rpm-repository) require package
and metadata checks. dnf expires cached metadata after one hour. Zypper uses
`type=rpm-md` and `pkg_gpgcheck=1` to check individual packages in signed
repositories. Never bypass a failed signature. Use a tag containing the RPM
builder when running `repo.yml`. An older workflow can replace the entire
site with a pacman-only build.

On tag and manual runs, `rpm-tests` uses a throwaway Ed25519 subkey and the
same RPM builder with both real architectures and an older test version.
It verifies both metadata signatures and tests x86_64 install, execution,
upgrade, removal and rejection of unsigned packages and altered metadata
on Fedora, AlmaLinux 10, Tumbleweed and Leap 16. Check the `rpm-evidence-*`
artifacts. Manual runs neither publish nor use release secrets.

### Refresh the RPM certificate after a signing subkey change

Both dnf and zypper users must re-import the updated certificate. RPM 4 can
keep the old `gpg-pubkey` entry when importing a certificate with the same
primary key. Download the certificate first and compare **both** the primary
and new signing subkey fingerprints with the updated
[key record](../packaging/keys/README.md). Stop on a mismatch.

```sh
curl -fsSLo rex-linux-archive-key.asc https://pkg.shuv.dev/rex-linux-archive-key.asc
gpg --show-keys --with-subkey-fingerprint rex-linux-archive-key.asc
rpmkeys --list
```

Remove only the old Rex Linux package repository key. Use the command for
your RPM version after checking the matching entry above.

- RPM 4 (Enterprise Linux 10 and openSUSE) uses `sudo rpm -e gpg-pubkey-17340bab`.
- RPM 6 (Fedora 45) uses `sudo rpmkeys --delete 4BC4B85F4AF37FA0D834B0B52B192F3817340BAB`.

Then run `sudo rpm --import rex-linux-archive-key.asc`. Refresh metadata with
`sudo dnf --refresh --repo=rex-rune makecache` or
`sudo zypper refresh --force rex-rune`. dnf keeps a separate metadata
keyring and may prompt again. Check the displayed fingerprint before
accepting the key.

## Local checks and packaging

```sh
# Python 3.11+, minisign, dpkg-deb, squashfs-tools, desktop-file-utils and readelf required; no
# production credentials or GitHub access. With REX_APPIMAGE_RUNTIME naming the fetched
# runtime (below), it also starts a stand-in AppImage through it without FUSE.
python3 scripts/test-release.py
# Disposable container matrix: real 0.5.1 assets, tampering, both verifiers,
# OpenSSL 3.0, three shells, old-glibc/musl refusals. Requires Docker.
bash scripts/install-script-test.sh
python3 scripts/test-install-receipt.py # desktop-file-utils required
# After packaging: the bridge tarball against the 0.7.x updater's rules.
python3 scripts/test-bridge.py dist/rex-linux-*.tar.gz --binary target/release/rex-rune
# The 0.7.5 updater installing this build, then the first start (a few minutes; see the script).
bash scripts/bridge-e2e.sh
python3 scripts/test-arch-repo.py       # Docker, gpg, minisign, zstd, rpm, createrepo_c
# With both release RPMs in dist/ and a test image from the rpm-tests matrix:
scratch=$(mktemp -d)
python3 scripts/test-rpm-repo.py --site "$scratch/site"
bash scripts/test-rpm-repo.sh "$scratch/site" "$TEST_IMAGE"
# The package's root update helper. On a workstation this runs only its unprivileged part;
# the rest boots systemd in a --privileged container and runs in CI. Never force it locally.
python3 scripts/test-arch-helper.py     # Docker, gpg, openssl, zstd; throwaway keys only
# If installed (also runs ShellCheck when available):
actionlint .github/workflows/release.yml
```

To package locally after a native `cargo build --locked --release --bin rex-rune`, run `python3 scripts/package-release.py` for the tarballs, add `--deb` for Debian packages (`dpkg-dev`), add `--rpm` for RPMs (`readelf` and nFPM 2.49.2), or add `--appimage` for an [AppImage](#appimages) (`squashfs-tools`, `desktop-file-utils`, the pinned runtime and the four fallback libraries; `--appimage-only` makes just the AppImage, and `--max-glibc 2.35` with `readelf` checks its floor). The options can be used together. CI pins the nFPM download by SHA-256 on each architecture. Outputs go into ignored `dist/`. Packages include source commit/toolchain information, desktop integration, dependency license declarations, available license texts, font licenses, and icon provenance. Icon redistribution is authorized by the project owner; it is not covered by the project's MIT license.

RPM files are named `rex-rune-<version>-1.x86_64.rpm` and `rex-rune-<version>-1.aarch64.rpm`. They carry the same payload as the Debian packages with a different channel marker. Linked and runtime-loaded libraries are declared as RPM library capabilities so both Fedora and openSUSE can select their own providers. For the distinction between GitHub assets and repository copies, see [Signed RPM repository](#signed-rpm-repository).

The standalone installer is separately signed with trusted comment
`rex-linux vX.Y.Z install.sh`, attested alongside the packages, and excluded from
`SHA256SUMS` (which lists exactly the twelve packages). The `install-script` job
must pass before either manual signing or publication; it never sees secrets.
`scripts/test-release.py` pins both embedded keys to `packaging/keys/` and tests
installer tampering along with the two metadata signatures.

nFPM 2.49.2 records the RPM's `rex-linux` symlink with mode 0 whatever `file_info` says. rpm neither checks nor sets a symlink's mode, so the installed link is an ordinary one and `rpm -V` stays clean; `rpm -qlv` shows `l---------` and rpmlint warns `zero-perms`. Drop `file_info` from the symlink entry once nFPM keeps the mode.

The compatibility baseline is the build distribution, not just CPU architecture: current official binaries require glibc 2.39+, except the AppImages, which are built on Ubuntu 22.04 and require glibc 2.35+. Build on an older supported distribution if changing this baseline; do not describe newer-host builds as compatible with older glibc. Runtime-loaded graphics/windowing dependencies are listed explicitly in the Debian package in addition to linked dependencies resolved by `dpkg-shlibdeps`.

### AppImages

`rex-rune-<version>-x86_64.AppImage` and `rex-rune-<version>-aarch64.AppImage` hold the client built from the release commit in the `appimage` job, inside `ubuntu:22.04` pinned by digest (glibc 2.35) on the same free runners as the other packages, with Rust and Zig from `mise.toml` and Python from `mise.appimage.toml` (22.04's Python 3.10 has no `tomllib`). The binary links only the C runtime (`libc`, `libm`, `libgcc_s`) and loads the host's graphics, windowing, font and keyboard libraries itself, so the AppImage uses the host's Mesa or vendor driver, Vulkan loader, Wayland or X11, fontconfig and glibc. Built on 24.04, as through 0.22.0, the binary referenced `GLIBC_2.39` (weak on x86_64, required on aarch64), which AppImageHub's catalog check refuses ([#427](https://github.com/shuv1337/rex-rune/issues/427)).

The AppImage bundles four libraries and no others, as plain files under their sonames in `usr/lib`: `libxkbcommon.so.0`, `libxkbcommon-x11.so.0`, `libxcb-xkb.so.1` and `libXcursor.so.1`, copied from the build container's packages (`APPIMAGE_LIBRARIES` in `package-release.py`). None is on AppImage's excludelist, and a minimal X11 system can lack them: without libxkbcommon-x11 (and the libxkbcommon and libxcb-xkb it needs) X11 has no keyboard and the client stops, and without libXcursor xlib does not load. glibc, Mesa, GL, EGL, Vulkan, libX11, libxcb, Wayland and fontconfig stay the host's. Their copyright files, the Ubuntu 22.04 packages' own, are kept in `packaging/appimage/LICENSE-libxkbcommon`, `LICENSE-libxcb` and `LICENSE-libXcursor` and copied into `usr/share/doc/rex-rune/licenses/` as `libxkbcommon-copyright`, `libxcb-copyright` and `libXcursor-copyright`; refresh them with the libraries if the build image changes. `AppRun` runs `usr/bin/rex-rune` with its arguments and appends `usr/lib` to `LD_LIBRARY_PATH` (`${LD_LIBRARY_PATH:+$LD_LIBRARY_PATH:}$here/usr/lib`), so directories already listed there come first. The dynamic linker reads `LD_LIBRARY_PATH` before the system's library cache, so the client uses these four copies even where the host has its own, and processes the client starts inherit the variable. The AppDir is otherwise the `.deb` payload plus `usr/share/rex-rune/channel` (`channel=appimage`), a root copy of the launcher (without `TryExec`, which AppImage managers rewrite, and with `X-AppImage-Version`) and the 256 px icon and `.DirIcon`. `package-release.py` refuses any other shared library, any link among the four and any outside `usr/lib`; with `--max-glibc 2.35` it also runs `scripts/elf_floor.py`, which reads every entry of the binary's and each library's `.gnu.version_r` (weak ones included) and refuses a `GLIBC_` version above 2.35 and any `GLIBCXX_`, `CXXABI_` or `libstdc++` need. `--appimage-only` skips the tarballs; `--appimage-lib-dir` (or `REX_APPIMAGE_LIB_DIR`) says where the four libraries are, by default `/usr/lib/<arch>-linux-gnu`.

The image is a zstd SquashFS made by `mksquashfs` with every owner root and every time `SOURCE_DATE_EPOCH` (the commit time), appended to [AppImage/type2-runtime](https://github.com/AppImage/type2-runtime)'s static runtime. That runtime mounts with FUSE 3 or FUSE 2 through the host's `fusermount3` or `fusermount`, needs no libfuse, and supports `--appimage-extract` and `--appimage-extract-and-run`. No FUSE is needed to build one. `scripts/appimage_runtime.py` pins the runtime to release `20251108` and both architectures' SHA-256 digests, downloads it (`--arch`, `--output`) and refuses any other bytes; `package-release.py --appimage --appimage-runtime PATH` (or `REX_APPIMAGE_RUNTIME`) checks the digest again before use. To move the pin, change the tag and both digests together in that file and refresh `packaging/appimage/LICENSE-type2-runtime` from the same tag; never use the `continuous` release. That license (MIT, with the notices for the libraries linked into the runtime) is copied into each AppImage as `usr/share/doc/rex-rune/licenses/AppImage-type2-runtime-LICENSE`.

The `appimage` job checks the built image's libraries and glibc floor again after extracting it. `appimage-smoke` then tests each AppImage on the runner without root, FUSE or the runner's home: `--appimage-extract-and-run --version`, then the extracted desktop files (`desktop-file-validate`), icons, channel marker, `rex-linux` link, `AppRun`'s library path, the four libraries and their copyright files, the glibc floor, and `ldd` showing only the C runtime for the binary itself. Last it starts the AppImage on X11 with `scripts/appimage-x11-smoke.sh`, in an unprivileged `ubuntu:22.04` container (`--network=none`, a user other than root, no host devices) holding only Xvfb, xauth, x11-utils, Mesa's software GL, fontconfig and DejaVu fonts and no xkbcommon: `--appimage-extract-and-run` under `xvfb-run` with `RUNE_GPU_BACKEND=gl` and `LIBGL_ALWAYS_SOFTWARE=1` in a temporary home, which must open a Rex window within 30 seconds without exiting or reporting a missing library. Run the same check locally on a built AppImage with Docker (see the job's step for the image). CI's `release-packaging` job builds one around a stand-in binary on every pull request. AppImages are listed in `SHA256SUMS` and `latest.json` (`appimage`: name, size and SHA-256), attested, and uploaded; the package site lists them in each release's checksums from the first release after 0.21.0 and does not repackage them. AppImages carry no embedded signature or update information: the signed `SHA256SUMS`, the attestation and Settings → Updates (which tells an AppImage install where to download the next one) cover them.

## Manual or offline signing

For the offline alternative in plan question 6 (key custody), keep building, attesting and generating metadata in CI, but sign offline and publish manually as below. This PR does not automate an offline handoff. With CI signing secrets absent, a tag run saves `unsigned-release-metadata` and then fails closed at signing. Never publish unsigned files while waiting for signatures, and never use a manual test run's throwaway signatures for a release.

1. Select the **tag-push** run for the exact candidate tag/commit. Check that both builds, both `appimage` and `appimage-smoke` jobs, `release-tools`, and `attest` succeeded, and that `publish` saved unsigned metadata. Ensure the run has finished or been cancelled before taking over so it cannot publish independently. In a clean checkout of that reviewed tag, download its artifacts into an empty `dist/` (replace `RUN_ID`):

   ```sh
   repo=shuv1337/rex-rune
   tag=v0.5.0
   run_id=RUN_ID
   gh run view "$run_id" --repo "$repo" --json event,headSha,headBranch,status,jobs
   # Match headSha to this checked-out tag and confirm event is push.
   git rev-parse "$tag^{commit}"
   mkdir dist
   gh run download "$run_id" --repo "$repo" --name linux-x86_64 --dir dist
   gh run download "$run_id" --repo "$repo" --name linux-aarch64 --dir dist
   gh run download "$run_id" --repo "$repo" --name appimage-x86_64 --dir dist
   gh run download "$run_id" --repo "$repo" --name appimage-aarch64 --dir dist
   gh run download "$run_id" --repo "$repo" --name linux-pacman --dir dist
   gh run download "$run_id" --repo "$repo" --name unsigned-release-metadata --dir dist
   (cd dist && sha256sum -c SHA256SUMS)
   for file in dist/*.tar.gz dist/*.deb dist/*.rpm dist/*.AppImage dist/*.pkg.tar.zst; do
     gh attestation verify "$file" --repo "$repo"
   done
   ```

2. Transfer all twelve packages plus `latest.json` and `SHA256SUMS` to `dist/` in a trusted offline checkout containing the reviewed signing/manifest scripts and both committed public keys. Confirm the tag/commit and trusted public keys independently. On that offline signing machine, minisign prompts for the key password; use the active or offline backup private key, never a throwaway key:

   ```sh
   tag=v0.5.0
   cp packaging/install/install.sh dist/install.sh
   for file in latest.json SHA256SUMS install.sh; do
     minisign -S -s /secure/path/rex-linux-release-backup.key -m "dist/$file" \
       -t "rex-linux $tag $file"
   done
   # Same metadata verification gate as CI; requires all twelve packages but no secrets.
   python3 scripts/sign-release.py --tag "$tag" --verify-only
   ```

   Also sign each pacman package with the offline OpenPGP signing subkey:

   ```sh
   for file in dist/*.pkg.tar.zst; do
     gpg --local-user '55B8D5A1BB0A48B766F0323FB588FF9861CADE75!' --detach-sign "$file"
     gpg --verify "$file.sig" "$file"
   done
   ```

3. Transfer **only the three `.minisig` files and the two `.pkg.tar.zst.sig` files** back to the online checkout's `dist/`. Do not regenerate or reformat signed metadata. Rerun the gate there; it checks both signatures, exact tag/file trusted comments, and the complete packages ↔ `SHA256SUMS` ↔ `latest.json` relationship:

   ```sh
   python3 scripts/sign-release.py --tag "$tag" --verify-only
   ```

4. Prepare and review `RELEASE-NOTES.md` from this version's changelog and the workflow's standing installation notes. Create a draft against the existing remote tag, upload **all twenty assets**, inspect the draft, then publish:

   ```sh
   gh release create "$tag" --repo "$repo" --draft --verify-tag \
     --title "Rex Rune ${tag#v}" --notes-file RELEASE-NOTES.md
   gh release upload "$tag" --repo "$repo" \
     dist/*.tar.gz dist/*.deb dist/*.rpm dist/*.AppImage dist/*.pkg.tar.zst dist/*.pkg.tar.zst.sig \
     dist/SHA256SUMS dist/SHA256SUMS.minisig \
     dist/latest.json dist/latest.json.minisig dist/install.sh dist/install.sh.minisig
   gh release view "$tag" --repo "$repo" --json isDraft,assets
   # Only after confirming exactly the twenty verified assets:
   gh release edit "$tag" --repo "$repo" --draft=false --latest
   ```

Do not use `--clobber`; if a draft already exists, follow recovery below rather than creating another. [Install verification instructions](install.md#verify-a-download) cover manual downloads and `gh attestation verify`.

## Recovery and rotation

If a publish job fails after creating a draft, inspect the draft before retrying; the workflow intentionally refuses to overwrite an existing release and never uses `--clobber`. Recover by downloading packages and the `release-metadata` artifact from **that exact workflow run**, checking all twelve hashes (`sha256sum -c SHA256SUMS`), all three minisign signatures (`scripts/sign-release.py --tag vX.Y.Z --verify-only`) and both OpenPGP package signatures, and uploading only missing assets to the draft. Publish only after all twenty match. Do not rebuild and mix artifacts from unrelated commits or re-sign a different manifest under the same published tag.

**Pulling a bad release:** publish a fixed patch version. Meanwhile mark the bad release as a prerelease so it is not offered as latest, and confirm the latest pointer serves the previous good manifest. Do not delete its assets or move the tag. No automatic downgrade is implied. Once the APT repository exists, rebuild it without the bad release as well.

**Planned minisign rotation:** once the updater embeds keys, ship a release signed by the old key that trusts the new key too. Keep signing with the old key for a long overlap (a year), then switch the CI secret and committed active public key. Installs older than the bridging release must reinstall manually. Coordinate future client trust-root changes with the CI verification keys; do not simply replace a key embedded in installed clients.

**Suspected compromise:** delete the leaked GitHub environment secret. Sign the next release manually with the offline backup key (never upload that key to CI); that release must remove the compromised client trust root and introduce a newly generated backup. Create a replacement CI key and password through the reviewed setup above. Keeping the backup public key in the app from its first updater release makes recovery possible. Losing both private keys requires manual reinstalls; there is no unsigned-update escape hatch.

APT signing and OpenPGP rotation are intentionally deferred to the APT PR.
