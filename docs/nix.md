# Linux Nix packaging

The flake exposes `packages.<system>.rex-rune` (also `default`), a development shell, a formatter and a package check for `x86_64-linux` and `aarch64-linux`. CI builds both the `x86_64-linux` and `aarch64-linux` flake checks on pull requests and pushes to `master`, publishes the final package outputs to the `rex-rune` [binary cache](#binary-cache-cachix) on `master`, and pins tagged releases there.

From a checkout:

```sh
nix build .#rex-rune
./result/bin/rex-rune --help
nix develop
cargo test --locked --all-features
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
```

`nix build .#rex-rune` uses only files tracked by git; use `path:.#rex-rune` to include uncommitted files. Another flake can take this repository as an input (`github:shuv1337/rex-rune`) and install `inputs.rex-rune.packages.${pkgs.stdenv.hostPlatform.system}.default`, for example in a Home Manager configuration. Keep this input's own nixpkgs pin: the build needs a newer Rust and Zig than some system configurations provide.

The package installs `rex-rune` and the `rex-probe` / `rex-workspace-probe` / `rex-update-probe` diagnostic binaries, plus the desktop entry and icons. The GUI binary carries the Linux graphics and input libraries and font discovery in its `DT_RUNPATH`, so child processes such as `xdg-open` inherit the user's environment. The development shell puts the same runtime libraries, including the Vulkan loader, in `LD_LIBRARY_PATH` so `cargo run --locked --bin rex-rune` can load them. Your system must still provide a working Vulkan graphics driver. After a flake change, exit and enter `nix develop` again to update the environment. Run the probes only against disposable servers: they create and remove their own sessions.

The package's install check asserts that `bin/rex-rune` is an ELF executable whose `DT_RUNPATH` contains every runtime library path and that `env -i` starts it for `--version`. Its check phase runs rustfmt, Clippy with warnings denied, the Rust unit and headless UI tests, and `scripts/connection-only-smoke.py`, which checks that a missing or stale socket never makes the client execute `rex`. The icon has its own provenance and licensing notice in `resources/icons/README.md`; the application's MIT license does not cover that artwork.

## Binary cache (Cachix)

Prebuilt packages are in the public `rex-rune` Cachix cache. Using it is an explicit opt-in: `flake.nix` intentionally has no `nixConfig`, so Nix never asks to trust a substituter on your behalf, and without the cache everything builds from source.

On an ordinary multi-user install the Nix daemon decides which caches to trust, so configure the cache at the system level. On NixOS, in `configuration.nix`:

```nix
nix.settings = {
  extra-substituters = [ "https://rex-rune.cachix.org" ];
  extra-trusted-public-keys = [ "rex-rune.cachix.org-1:a4YAUumUdnqntmKL5x1x7tg5v6JQ7Th2S8oBIZlO71E=" ];
};
```

On other Linux distributions, in `/etc/nix/nix.conf`, then restart the Nix daemon:

```text
extra-substituters = https://rex-rune.cachix.org
extra-trusted-public-keys = rex-rune.cachix.org-1:a4YAUumUdnqntmKL5x1x7tg5v6JQ7Th2S8oBIZlO71E=
```

Home Manager's `nix.settings` writes a per-user `nix.conf` (and needs `nix.package` set), and a multi-user daemon ignores `extra-substituters` there unless the system already trusts the cache, so use the system-level configuration above instead.

`cachix use rex-rune` writes the same settings. On multi-user Nix it needs root (`sudo cachix use rex-rune`) or an existing trusted user. Do not add ordinary users to `trusted-users` just to enable this cache: a trusted user can make the daemon trust any substituter.

Cache hits need the flake's own `nixpkgs` pin. Overriding `nixpkgs` (for example with `inputs.rex-rune.inputs.nixpkgs.follows`) changes the derivation hashes, and Nix builds from source instead.

The only root CI pushes is `./result`, the `packages.<system>.rex-rune` output for `x86_64-linux` and `aarch64-linux`. Cachix uploads the paths in its runtime closure that `cache.nixos.org` does not already serve, so build-time dependencies (the Zig toolchain, Ghostty sources, Cargo vendor trees) and the development shells are not pushed. CI pushes from `master`, and the release workflow pushes each `v*` release it runs for. A rolling pin per architecture (`release-x86_64-linux`, `release-aarch64-linux`) keeps its last 10 revisions and moves only for a tag at or above the highest published stable release, so a rerun of an older tag never rolls it back.

Publishing from `master` is best effort: when pushes land back to back, GitHub Actions concurrency lets a newer queued run replace an older one that has not started, so that older commit may never be cached. A `v*` tag whose commit was not cached is built from source by the release workflow and then pushed. Release pinning is best effort in the same way: overlapping tag runs can replace a pending pin job, and a canceled or failed one for the newest release is rerun or recovered by hand ([release sequence](releases.md#release-sequence), step 7). The public key is also recorded in [`packaging/keys/README.md`](../packaging/keys/README.md).

## Staying current

| Install | Update |
| --- | --- |
| Flake input `github:shuv1337/rex-rune` | `nix flake update rex-rune`, then rebuild your configuration |
| `nix profile install github:shuv1337/rex-rune#rex-rune` | `nix profile upgrade rex-rune` (use the name shown by `nix profile list`) |
| Tag pin `github:shuv1337/rex-rune/vX.Y.Z#rex-rune` | Change the tag to the desired release, update the lock, then rebuild |

The unqualified GitHub reference follows **master**, which can be ahead of a release.
There is no `stable` branch. Nix builds set `REX_RUNE_CHANNEL=nix`; the app never
replaces a Nix store binary, and its in-app update notice shows the Nix flake/profile
upgrade commands above.

## Reproducibility

- `flake.lock` pins nixpkgs and the Zig overlay (Zig 0.17.1). `Cargo.lock` pins Rust dependencies, including Rune's git source; fixed-output hashes protect fetched git and Zig dependencies.
- The vendored crates (`vendor/rune`, `vendor/rexrs`, `vendor/ghostty-vt`) are path dependencies and are built from the checkout.
- The Ghostty source archive is pinned to the same `83fb95624b0439ee660c2679b43b38c8b63769cd` revision and SHA-256 as `ghostty-vt-sys` 0.8.0's `GHOSTTY.lock`.
- Ghostty's sources and all lazy Zig dependencies are fetched before the main build, and Zig's cached archives are extracted into the layout `--system` expects. Cargo's build script receives `GHOSTTY_SOURCE_DIR`, `GHOSTTY_ZIG_SYSTEM_DIR` and `ZIG`, so the build needs no network access inside the sandbox.
- When updating `ghostty-vt`, update the archive pin and the Zig dependency hash together. When updating Rune, update the `rune-kit` git dependency hash and review the vendored patches. Since [Rune #6989](https://github.com/anomalyco/rune/pull/6989), `rune-paint` ships its own WGSL shaders. Check that it still builds without a sibling `rune-render` directory in the flat vendor tree.

## Session safety

Installing or starting the package never starts, replaces, reconfigures or stops a Rex server. It selects `--endpoint`, then a nonblank `REX_SERVER`, then the last active saved host, using the default local socket on first run without an override. Run the Rex server separately. Tests and probes that create sessions must use disposable servers, never your daily sessions.
