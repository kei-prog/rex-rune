{
  lib,
  rustPlatform,
  fetchurl,
  runCommand,
  zig,
  pkgs,
  pkg-config,
  makeWrapper,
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
  version = "0.19.0";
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
      "rune-kit-0.0.1" = "sha256-VGSiYQqHiP/RteYoCZplUwz3D/gpcHKampdET7ZcaO8=";
    };
  };
  nativeBuildInputs = [
    pkg-config
    makeWrapper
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
    # Rune dlopens fontconfig; the installed launcher wrapper is not used by Cargo tests.
    export LD_LIBRARY_PATH="${lib.makeLibraryPath [ fontconfig ]}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    cargo fmt --all -- --check
    cargo clippy --offline --locked --release --all-targets --all-features -- -D warnings
  '';

  postCheck = ''
    REX_PROBE="target/${pkgs.stdenv.hostPlatform.rust.rustcTarget}/release/rex-probe" \
      python3 scripts/connection-only-smoke.py
  '';

  # rune-paint's build script reads six WGSL shaders from ../rune-render/src/shaders in Rune's
  # checkout. In the flat vendor tree, stage them inside rune-paint as upstream's
  # scripts/publish-crates.sh does. cargoDepsCopy is set until cargoSetupPostPatchHook.
  postPatch = ''
    vendor="''${cargoDepsCopy:?}"
    paint="$vendor/rune-paint-0.0.1"
    shaders="$vendor/rune-render-0.0.1/src/shaders"
    for dir in "$paint" "$shaders"; do
      if [ ! -d "$dir" ]; then
        echo "Missing Rune shader staging directory: $dir. Check the vendored Rune layout in nix/package.nix." >&2
        exit 1
      fi
    done
    mkdir -p "$paint/shaders"
    for shader in clip shader outline layer_blur backdrop_blur backdrop_composite; do
      cp "$shaders/$shader.wgsl" "$paint/shaders/"
    done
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
    wrapProgram "$out/bin/rex-rune" \
      --prefix PATH : ${lib.makeBinPath [ fontconfig ]} \
      --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath runtimeLibraries}
    # The command's name before the rename, for scripts and key bindings that start it.
    ln -s rex-rune "$out/bin/rex-linux"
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
