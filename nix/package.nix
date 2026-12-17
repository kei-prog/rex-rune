{
  lib,
  rustPlatform,
  fetchurl,
  runCommand,
  zig,
  pkgs,
  pkg-config,
  fontconfig,
  libxkbcommon,
  wayland,
  libGL,
  vulkan-loader,
  libx11,
  libxcursor,
  libxi,
  libxrandr,
}:
let
  version = "0.22.2";
  ghosttyArchive = fetchurl {
    url = "https://tip.files.ghostty.org/83fb95624b0439ee660c2679b43b38c8b63769cd/libghostty-vt-source.tar.gz";
    hash = "sha256-7Veum5VYHIjyYU6XbB0/FGwC1EOjwmE5IA653m5kXrQ=";
  };
  ghosttySource = runCommand "rex-rune-ghostty-83fb956" { } ''
    mkdir -p "$out"
    tar -xzf ${ghosttyArchive} --strip-components=1 -C "$out"
  '';
  ghosttyDepArchives = (pkgs.zig.fetchDeps.override { inherit zig; }) {
    pname = "rex-rune-ghostty";
    version = "83fb956";
    src = ghosttyArchive;
    # VT enables lazy wuffs/highway dependencies after build configuration.
    fetchAll = true;
    hash = "sha256-82Ife6Av0wfZLmovdEdJFgsG5MI4swCeOB3dbvgBDSU=";
  };
  # Zig 0.17 caches archives, but --system expects extracted package directories.
  ghosttyDeps = runCommand "rex-rune-ghostty-83fb956-system-deps" { } ''
    mkdir -p "$out"
    for archive in ${ghosttyDepArchives}/*.tar.gz; do
      tar -xzf "$archive" -C "$out"
    done
  '';
  runtimeLibraries = [
    fontconfig
    libxkbcommon
    wayland
    libGL
    vulkan-loader
    libx11
    libxcursor
    libxi
    libxrandr
  ];
in
rustPlatform.buildRustPackage {
  pname = "rex-rune";
  inherit version;
  src = lib.cleanSourceWith {
    src = lib.cleanSource ../.;
    # Keep local build trees out of `path:` builds.
    filter =
      path: type:
      !(
        type == "directory"
        && builtins.elem (baseNameOf path) [
          "target"
          ".mise"
        ]
      );
  };
  cargoLock = {
    lockFile = ../Cargo.lock;
    outputHashes = {
      # All Rune git packages, including the registry patches, share this checkout.
      "rune-kit-0.0.1" = "sha256-mX6aTkna/m2u07D8IX+4+JLcBRLHb4rjdZ2zy7LnMew=";
    };
  };
  nativeBuildInputs = [
    pkg-config
  ];
  buildInputs = [
    fontconfig
    libxkbcommon
    wayland
  ];
  REX_RUNE_CHANNEL = "nix";
  passthru = { inherit runtimeLibraries; };
  cargoBuildFlags = [ "--bins" ];
  cargoTestFlags = [ "--all-features" ];
  nativeCheckInputs = [
    pkgs.clippy
    pkgs.rustfmt
    pkgs.python3
    pkgs.procps
    pkgs.desktop-file-utils
    fontconfig
  ];

  preCheck = ''
    # Rune dlopens fontconfig; Cargo test binaries do not have the installed RUNPATH.
    export LD_LIBRARY_PATH="${lib.makeLibraryPath [ fontconfig ]}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    cargo fmt --all -- --check
    cargo clippy --offline --locked --release --all-targets --all-features -- -D warnings
  '';

  postCheck = ''
    REX_PROBE="target/${pkgs.stdenv.hostPlatform.rust.rustcTarget}/release/rex-probe" \
      python3 scripts/connection-only-smoke.py
  '';

  # Cargo's Ghostty build must not fetch sources or Zig packages in the sandbox.
  GHOSTTY_SOURCE_DIR = ghosttySource;
  GHOSTTY_ZIG_SYSTEM_DIR = ghosttyDeps;
  ZIG = "${zig}/bin/zig";

  preBuild = ''
    # Zig still needs writable compiler artifacts when dependencies are offline.
    export ZIG_GLOBAL_CACHE_DIR="$TMPDIR/zig-cache"
    mkdir -p "$ZIG_GLOBAL_CACHE_DIR"
  '';

  postInstall = ''
    install -Dm644 resources/dev.shuv.rex-rune.desktop \
      "$out/share/applications/dev.shuv.rex-rune.desktop"
    substituteInPlace "$out/share/applications/dev.shuv.rex-rune.desktop" \
      --replace-fail 'Exec=rex-rune' "Exec=$out/bin/rex-rune"
    for size in 32 128 256; do
      install -Dm644 "resources/icons/''${size}x''${size}/apps/dev.shuv.rex-rune.png" \
        "$out/share/icons/hicolor/''${size}x''${size}/apps/dev.shuv.rex-rune.png"
    done
    # The command's name before the rename, for scripts and key bindings that start it.
    ln -s rex-rune "$out/bin/rex-linux"
  '';

  # Set DT_RUNPATH after stdenv's patchelf --shrink-rpath so libraries loaded only
  # through dlopen keep their path, without wrapping the process environment.
  postFixup = ''
    patchelf --add-rpath ${lib.makeLibraryPath runtimeLibraries} "$out/bin/rex-rune"
  '';

  doInstallCheck = true;

  installCheckPhase = ''
    runHook preInstallCheck
    binary="$out/bin/rex-rune"
    if [ "$(head -c 4 "$binary" | od -An -tx1 | tr -d ' \n')" != "7f454c46" ]; then
      echo "error: $binary is not an ELF executable" >&2
      exit 1
    fi
    expected="${lib.makeLibraryPath runtimeLibraries}"
    IFS=: read -r -a expected_entries <<< "$expected"
    IFS=: read -r -a rpath_entries <<< "$(patchelf --print-rpath "$binary")"
    for dir in "''${expected_entries[@]}"; do
      found=0
      for entry in "''${rpath_entries[@]}"; do
        if [ "$entry" = "$dir" ]; then found=1; fi
      done
      if [ "$found" != 1 ]; then
        echo "error: RUNPATH of $binary is missing $dir" >&2
        exit 1
      fi
    done
    readelf_output="$(readelf -d "$binary")"
    if ! grep -q '(RUNPATH)' <<< "$readelf_output"; then
      echo "error: $binary has no DT_RUNPATH" >&2
      exit 1
    fi
    expected_version="rex-rune ${version}"
    actual_version="$(env -i "$binary" --version)"
    if [ "$actual_version" != "$expected_version" ]; then
      echo "error: $binary --version printed '$actual_version', expected '$expected_version'" >&2
      exit 1
    fi
    runHook postInstallCheck
  '';
  meta = {
    description = "Native Linux Rune client for existing Rex terminal servers";
    homepage = "https://github.com/shuv1337/rex-rune";
    # The inherited Rex icon has separate provenance/terms; see its README.
    license = lib.licenses.mit;
    platforms = lib.platforms.linux;
    mainProgram = "rex-rune";
  };
}
