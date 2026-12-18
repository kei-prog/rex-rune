# Vendored Rune

`crates/rune` is [anomalyco/rune](https://github.com/anomalyco/rune) at
`b6370e54e9d383dc86559bfcff6ac5f9dedf7acf` (MIT, see `LICENSE`). Its `Cargo.toml`
expands inherited package fields and dependencies and drops the standalone
crate's workspace lint reference. The other Rune crates and five of upstream's
six registry patches (`winit`, `parley_engine`, `wgpu`, `wgpu-hal` and `naga`)
use that revision.
`sctk-adwaita` is left out (see `wayland-csd-frame` below). Since
[#4613](https://github.com/anomalyco/rune/pull/4613), Rune's renamed
`rune-accesskit-*` adapters are internal dependencies rather than registry
patches. Rex overrides just
[`rune-accesskit-atspi-common`](../rune-accesskit-atspi-common/REX-RUNE.md)
in Rune's git source (see #271 below).

Rex Rune enables `accessibility`, `dbus`, `metal-backend`, `svg`, `tooling` and
`x11`. At `1830f3f9`, [#6792](https://github.com/anomalyco/rune/pull/6792)
gates native raster codecs and colour conversion behind features. Rex now
names `bmp`, `gif`, `icc`, `ico`, `jpeg`, `png` and `webp` explicitly to keep the
native support it had at `b3adba15`. PNG also covers app icons, clipboard
images and bitmap strikes in fonts. Hunspell, Rune's embedded fonts,
`pdf-preview`, `speech`, `exr` and `heif` stay off.
At `8de8c1c3`, the only new default is `svg-raster`
([#6822](https://github.com/anomalyco/rune/pull/6822)). Rex enables it
alongside `svg` to follow Rune's icon rendering, including embedded bitmaps.
Previously `svg` alone drew only vectors. The patched `winit`
now handles X11 focus requests across mapping ([#6970](https://github.com/anomalyco/rune/pull/6970)).
At `ac6d2755`, `rune` has the same defaults and registry patches. The new
`svg-text` feature is opt-in. [#7078](https://github.com/anomalyco/rune/pull/7078)
makes `studio` a default of `rune-kit` rather than unconditional. Rex takes
the kit's defaults, so it still gets `studio` and `syntax`. The debug-only
shortcut to the `--keys` and `--pointer` overlays is gone; Rex does not
enable `keys-overlay`. The macOS AccessKit adapter now uses `objc2` 0.6
([#7108](https://github.com/anomalyco/rune/pull/7108)).
At `b6370e54`, Rune gates code that every build used to carry behind new
default features. Rex names three of them to keep what it had:
`cpu-boot` (the CPU first frame and the CPU fallback on GPU-less hosts,
[#7217](https://github.com/anomalyco/rune/pull/7217)), `gles` (Linux's
OpenGL fallback and `RUNE_GPU_BACKEND=gl`, which the GL captures in
`AGENTS.md` use) and `wgpu-metal-fallback` (wgpu's Metal backend beside
Rune's own on macOS, which implies `metal-wgsl-compiler`; both
[#7170](https://github.com/anomalyco/rune/pull/7170)). `devtools` and `json`
come with `tooling` and `dbus`. `metal-ray-query`, `web-browser` and
`windows-media` stay off: Rex draws no ray-traced or browser content and
plays no media. Upstream adds a sixth registry patch, `wgpu`
([#7213](https://github.com/anomalyco/rune/pull/7213)), which makes
`wgpu-core` and `wgpu-hal` optional on Apple targets; Rex carries it with
the others. `resvg` and `usvg` now come from Rune as `rune-resvg` and
`rune-usvg` ([#7240](https://github.com/anomalyco/rune/pull/7240)), and
`rune-text` asks a system `libicuuc.so` for complex-script word and line
breaks on Linux, falling back to rule-based breaks where there is none
([#7165](https://github.com/anomalyco/rune/pull/7165)). The Nix wrapper
does not add ICU.

Since [#6053](https://github.com/anomalyco/rune/pull/6053), `rune-media` is
optional. Rex drops `ogg-audio`, which previously pulled in `macos-media`
and its AVFoundation and CoreMedia playback/recording links. Rex uses no
Rune media or native video surfaces, and activity sounds still use external
players (`afplay` on macOS). `media`, `macos-media` and `audio-decode` stay
off, while `metal-backend` still enables Rune's native Metal renderer.
`cargo tree` omits `rune-media` on Linux, macOS and Windows; Cargo keeps the
optional package in the lockfile, so Nix still vendors its source.
The app supplies the OpenCode theme's fonts; this also keeps `rune-text`
from expecting sibling Rune assets in Nix's flat vendor tree. `tooling` keeps `--snap`,
`--script`, and `--tree` available in release builds. Hunspell is opt-in on
both Linux and wasm. `x11` has been a feature of its own, on by default
upstream, since `a3a375c8`; Rex names its features one by one, so without it
there would be no X11 windows, X11 window menu or X11 drag-out. Since
`4d7069f2` a Wayland window can copy and paste through its `wl_data_device`
where the compositor has no data control (GNOME). Since
[#6100](https://github.com/anomalyco/rune/pull/6100), a native Wayland window
attempts this even with `DISPLAY` set. The clipboard worker prefers data
control, then the window's `wl_data_device`, then X11. A temporary X11
backend keeps serving an existing selection until it can hand off without
losing it, and the window backend can still fall back to X11 for PRIMARY
reads. Focused Wayland copies can use the window's input serial directly
([#3801](https://github.com/anomalyco/rune/pull/3801)). Since `fa69e1fa`
([#3435](https://github.com/anomalyco/rune/pull/3435)) upstream probes XKB
virtual modifiers forward, which works on libxkbcommon before 1.8, in both
`src/input/xkb_mods.rs` and its `winit`, so Rex patches neither any more.
Since `770553b5` ([#3986](https://github.com/anomalyco/rune/pull/3986)) the
`rune` crate loads `libxkbcommon.so.0` at run time through `xkbcommon-dl`, as
its `winit` already did, instead of linking `-lxkbcommon`; nothing in Rex links
it any more, so `libxkbcommon` is a run-time library like Wayland's (the Nix
wrapper's `LD_LIBRARY_PATH` and the `.deb`'s explicit `libxkbcommon0`
dependency carry it).
Since `d7e11676` ([#4144](https://github.com/anomalyco/rune/pull/4144))
`winit/wayland-csd-adwaita-notitle`, and with it `sctk-adwaita` and its
`tiny-skia` 0.11, comes only with Rune's `wayland-csd-frame` feature (a default
upstream, implied by `wayland-csd-title`) instead of always. Rex leaves it off:
its Linux window is borderless (`WindowOptions::borderless`,
`src/app/platform/chrome.rs`) and takes no Rune `Titlebar` there, and Rune's
overlays are undecorated, so winit creates its Wayland frame hidden and never
draws it; without the feature that hidden frame is sctk's built-in
`FallbackFrame` instead of `AdwaitaFrame`. Nothing in Rex's graph uses
`sctk-adwaita` any more, so Rex does not carry upstream's `sctk-adwaita`
registry patch: Cargo would record it as `[[patch.unused]]`, and an offline
build from a vendored tree (Nix's `importCargoLock`, `cargo vendor`) then fails
because the vendored source has no `sctk-adwaita` to resolve the patch against.
Turning `wayland-csd-frame` on means adding that patch back.
The crate always depends on `procwatch` and `rune-paint`. `rune-preview` is
optional since [#7101](https://github.com/anomalyco/rune/pull/7101); Rex gets
it through `tooling`, which turns on `devtools`. None of the three needs a
system library. Since
[#5377](https://github.com/anomalyco/rune/pull/5377) render code and the
canonical shaders live in `rune-render`. Since
[#6989](https://github.com/anomalyco/rune/pull/6989), `rune-paint` reads
all six WGSL files from its own `shaders/` and checks them against
`rune-render` when both crates are in the workspace. This replaces the
shader copy in `nix/package.nix`.
Since `9917f7d5` the crate also depends on two crates split out of it:
`rune-transfer` ([#4969](https://github.com/anomalyco/rune/pull/4969)), which
now holds the clipboard and drag-out transport (Rune's `x11` feature turns on
`rune-transfer/x11`, which brings `arboard` and the clipboard's `x11rb`, still
loading `libxcb` at run time). Since [#7237](https://github.com/anomalyco/rune/pull/7237)
Rune itself no longer depends on `wl-clipboard-rs`; it stays in Rex's graph
only through Rex's own `arboard` dependency and its `wayland-data-control`
feature (the primary selection, `src/app/platform/selection.rs`). The crate
also depends on `rune-present` ([#5039](https://github.com/anomalyco/rune/pull/5039)),
the presentation engine and frame pacing state machines, with no GPU or window
code. `rune-present` has no build script, and `rune-transfer`'s build script
only emits `x11` / `wayland_only` cfg flags (no asset staging); neither needs a
new system library. Since [#5485](https://github.com/anomalyco/rune/pull/5485),
`rune-kit` re-exports `rune-kit-core` with `studio` enabled, while the OpenCode
theme depends on `rune-kit-core` directly. The facade still enables the whole
`studio` bundle after [#6496](https://github.com/anomalyco/rune/pull/6496)
split it into per-widget features. Since
[#5513](https://github.com/anomalyco/rune/pull/5513), Rune enables wgpu's GLES
backend on Linux and can try hardware OpenGL/GLES when hardware Vulkan is
unavailable. Vulkan stays first and EGL is loaded lazily; the existing
Nix `libGL` runtime path supplies EGL as well.

At `541435f0`, [#6331](https://github.com/anomalyco/rune/pull/6331) lets
applications register OpenType defaults per resolved family. Neither Rex nor
the OpenCode theme registers any for Inter or the terminal. Explicit features
still win: `src/app/term.rs` disables `liga`, `calt`, `clig` and `kern` in
the terminal style. The Ligatures switch adds a span enabling only the first
three after checking the run's advance. Run both
`real_ligature_font_shapes_at_exact_cell_advances` and
`ligatures_draw_in_the_pane_and_settings` with JetBrains Mono on a bump:
the latter compares the pixels before and after switching back off.

On macOS, [#6579](https://github.com/anomalyco/rune/pull/6579) and
[#6596](https://github.com/anomalyco/rune/pull/6596) promote eligible foreground
bundle launches at event-loop startup and flush the first frame before
finishing deferred setup. Rex leaves the earlier `promote_launch_qos` call
and `fast_exit_hide_after_last` opt-in unused. Rune still hides windows before
`src/app/exit.rs` stops the workers and hands a restart to `exec`. A successful
`exec` never returns to Rune to hide them later.

At `1830f3f9`, [#6726](https://github.com/anomalyco/rune/pull/6726)
guards foreign Wayland objects when the display dies and changes event-loop
teardown order. Rex keeps its existing fast exit and restart path. The headless
CLI (`--snap`) can fall back to CPU painting on software-GL-only hosts
([#6810](https://github.com/anomalyco/rune/pull/6810)). Rex's
`REX_TEST_SNAP_DIR` tests still use the GPU camera path. The D-Bus probe retry in
[#6791](https://github.com/anomalyco/rune/pull/6791) belongs to `rune-notify`.
Rex uses its own notification worker and does not link that crate.

To refresh the copy: replace `crates/rune` with upstream's at the new revision,
expand `workspace = true` in its `Cargo.toml` from upstream's workspace table,
replace internal path dependencies (including the renamed AccessKit adapters)
with git dependencies at that revision, drop its `[lints]` table, then
re-apply the patches below. The patched tests run in an upstream
checkout with this `src/` copied over it: `cargo test -p rune --lib` filtered to
`window::present`, `present_mode`, `titlebar`, `ime_purpose`,
`platform::preferences`, `caret_blink`, `text_scale` and `cold_tests` (the
`Tx` size guard, which `Tx::system_dark` must stay within). Run them with the
desktop's session bus out of reach
(`DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent/rex-no-bus`): upstream's
`the_desktops_layout_is_kept_and_a_new_one_is_reported` expects the default
button layout, and an earlier test in the set starts the settings portal
listener, which stores the desktop's own layout. Unsetting the variable is not
enough, since zbus then finds the bus under `/run/user/<uid>/bus`.

At `b6370e54`, 210 selected tests passed on patched Rune on x86_64 Linux with
`--profile test-quick`, `RUST_MIN_STACK=16777216` and one test thread. The filters
now also pick up upstream's new
`text_fill_pause_skips_unchanged_frames_across_caret_blinks`
([#7214](https://github.com/anomalyco/rune/pull/7214)), which fails the same
way on unpatched upstream on Linux (no caret blinks), so skip it. The run includes the
400-byte `Tx` size guard, the mixed-script baseline test, dead Wayland display
teardown, headless CPU captures, embedded frames and explicit frame latency.
To reproduce it, add `mark_display_dead headless_cpu throttle_pacing_tests
windows_pacing_tests event_loop_tests frame_latency embed_frame` to the filters above.
Five more tests passed with `ime_splice_tests quiet_tick_declines
desktop_quiet_redraw`. Keep the larger stack for the headless titlebar
tests. Run in Rune's workspace because the standalone
manifest has no registry patches for dependencies such as `parley_engine`.

Rex's [#271](https://github.com/shuv1337/rex-rune/issues/271) concerns
rows that scroll into view but remain unreadable through AT-SPI. A viewport
transform can change which rows are visible without changing every row's
bounds in content space. AccessKit's AT-SPI adapter only re-filters changed
nodes, so newly visible rows could appear in a child list without ever
being registered on D-Bus. Rune's adapter at `b6370e54` is unchanged from
`ac6d2755`. All five regressions still fail against upstream with only the
test hunks and the
`collect::<Vec<_>>()` annotation needed by the upstream spelling test.
Rex carries the same fix.

The patched Rune crate also checks for `wasm32-unknown-unknown` with and
without default features.

## Local patches

- **Newly scrolled-in rows on AT-SPI (#271), outside this crate:** this
  crate is unchanged for it; the fix is in
  [`vendor/rune-accesskit-atspi-common`](../rune-accesskit-atspi-common/REX-RUNE.md),
  Rune's internal adapter at `b6370e54` plus a re-filter of a clipping node's
  children when its bounds or transform change. The root `Cargo.toml` patches
  the adapter in Rune's git source, so a Rune bump
  re-makes that copy from the new revision (or drops it once Rune's own copy
  passes its five tests) as well as this one.
- **System appearance in `Tx`:** native host events already update `Cx::system_dark`
  and wake the frame. `Tx::system_dark` gives the same snapshot to `AppSpec::poll`
  so Rex Rune can change its workspace palette and terminal declaration before
  the view commits, without starting a second platform listener. The snapshot
  lives inline in `src/el/tx.rs`; reading it needs no `TxCold` allocation
  and leaves upstream's cold request merge alone. The getter is in
  `src/el/tx/appearance.rs`, and `src/runtime/frame/latch.rs` populates it.
  Upstream [#4118](https://github.com/anomalyco/rune/pull/4118) (`9ec805c6`)
  changed only where macOS gets `Cx::system_dark`: it now reads
  `AppleInterfaceStyle` and ignores the theme echoed by a window or app
  `ColorScheme` override, as Linux already did. It adds nothing to `Tx`, so the
  patch stays as it was and the snapshot follows the decoupled value.
  Upstream [#4222](https://github.com/anomalyco/rune/pull/4222) (`e821b305`)
  adds a `keyboard_cues_latched` flag to `Tx` beside the snapshot; `Tx` stays
  360 bytes, and the patched `latch.rs` sets both in the same initializer.
  Upstream [#4315](https://github.com/anomalyco/rune/pull/4315) (`e5e151da`)
  adds a `key_on_focused` flag to `Tx`, which takes upstream's last spare
  byte: unpatched `Tx` stays 360 bytes, and the patch's `Option<bool>` now
  rounds it up to 368, still 32 bytes under the guard. The patch is unchanged.
  Upstream [#4492](https://github.com/anomalyco/rune/pull/4492) (`5c00bd24`)
  adds an `f64` `t` field to `Tx` for `Tx::t`: unpatched `Tx` grows from 360 to
  368 bytes and patched `Tx` from 368 to 376, 24 bytes under the guard. The
  patched `latch.rs` initializer is the same line, now beside upstream's new
  `t: self.t` and `refresh_tx_focus` call. Upstream
  [#4497](https://github.com/anomalyco/rune/pull/4497) (`f879114b`) gives
  Windows the decoupling #4118 gave macOS: `Cx::system_dark` there now reads
  `AppsUseLightTheme` and ignores a `ColorScheme` override, so the snapshot
  follows that value too.
  Upstream [#4650](https://github.com/anomalyco/rune/pull/4650) (`f68a6cf8`)
  boxes `Tx`'s press and drop pointer events, so unpatched `Tx` shrinks from
  368 to 336 bytes and patched `Tx` from 376 to 344, 56 bytes under the guard.
  Upstream [#5555](https://github.com/anomalyco/rune/pull/5555) reads live
  AppKit effective appearance under macOS Appearance Auto, where
  `AppleInterfaceStyle` can be stale. Per-window appearance overrides stay
  separate from the system reading. The `Tx` snapshot follows that reading
  and preserves the new `key_platform` initializer added by
  [#5561](https://github.com/anomalyco/rune/pull/5561).
  At `541435f0`, the same initializer keeps the new `wall_time_ns` reading
  from [#6337](https://github.com/anomalyco/rune/pull/6337).
  At `8de8c1c3`, it also keeps `double_click_interval`
  ([#6859](https://github.com/anomalyco/rune/pull/6859)).
  At `b6370e54`, [#7328](https://github.com/anomalyco/rune/pull/7328) reads
  `live_only` before merging a handler's `Tx` and strips its motion; the
  snapshot's initializer and field are unchanged.
- **Presentation override:** upstream [#2681](https://github.com/anomalyco/rune/pull/2681)
  chooses Mailbox when a frame-callback-paced Wayland surface advertises it,
  including paced overlays, and AutoVsync otherwise by default. Rune's
  `App::vsync(false)`, now honoured on every desktop platform, still selects
  AutoNoVsync for an absent, automatic, invalid or unsupported override.
  `RUNE_PRESENT_MODE`
  (`auto`, `fifo`, `fifo-relaxed`, `mailbox`, `immediate`) overrides that
  choice only for native top-level windows. Creation, recovery, reattachment
  and Windows CPU-to-GPU handover use the capabilities Rune already queried.
  Embedded surfaces, overlays and Wayland popups ignore `RUNE_PRESENT_MODE`.
  Drop this patch once Rex adopts Rune's handling of the variable
  ([rex-rune #373](https://github.com/shuv1337/rex-rune/issues/373)).
  At `ac6d2755`, [#6915](https://github.com/anomalyco/rune/pull/6915) still
  reads the same variable for all these surfaces, rejects `auto`, accepts
  extra aliases and silently falls back to AutoNoVsync for unsupported
  Immediate or AutoVsync for other unsupported modes. Rex warns once and
  keeps the surface's automatic choice, including Wayland Mailbox.
  At `b6370e54`, `src/window/surface/policy.rs` is unchanged from
  `ac6d2755`: upstream still rejects `auto` and keeps the same silent
  fallbacks, so the patch stays. No new surface configuration call appears;
  the in-place transparency change still goes through
  `surface_config_with_present_mode`.
  Use only Rex's reader. In `src/window/surface/policy.rs` the upstream
  parser remains for its tests. Pass `None` for the upstream environment
  mode and apply Rex's override after Rune resolves the builder, `RUNE_VSYNC`,
  frame latency and optional Windows compositor clock. The embedding host's
  `surface_config_with_latency` goes through `surface_config_with_present_mode`
  to `surface_config_scoped` with `top_level = false`.
  The Rex-only `src/window/present.rs` implements the override;
  `src/window/surface.rs` and the `top_level` field of upstream's shared
  `SurfaceParams` in `src/window/surface/setup.rs` scope it: native windows set
  it in `src/window/host/create/{gpu,surface}.rs` and
  `src/window/host/gpu_loss.rs`. In `src/overlay/surface/attach.rs`, both a shared
  GPU and its replacement use the same setup with `top_level: false`.
  `src/window/win32/handover.rs` imports `surface_config_scoped`; the
  CPU-to-GPU handover in `src/window/win32/handover/thread.rs` calls it
  with `top_level = true`.
  `src/window/mod.rs` and `src/lib.rs` expose `PresentChoice` and
  `choose_present` for Rex's tests. `present_mode` and
  `present_mode_with`, and the `ALLOW_NO_VSYNC` constant they read (already
  false there), are also compiled on wasm so the platform-independent
  test API can reuse Rune's policy. Surface configuration and environment
  reads still compile only on native targets.
  Upstream [#4252](https://github.com/anomalyco/rune/pull/4252) (`5b1deb98`)
  feeds macOS `PresentDrain` lag recovery from the configured mode
  (`present_mode_tracks_fifo_drain` in `src/window/surface.rs`, true for
  `Fifo` and `AutoVsync`). It reads the mode the override already wrote into
  the surface configuration, so `RUNE_PRESENT_MODE=fifo` takes part and
  `mailbox` or `immediate` do not; the patch is unchanged.
  Upstream [#4444](https://github.com/anomalyco/rune/pull/4444) (`d1753411`)
  passes `App::wide_color` through the Windows CPU-to-GPU handover, so the
  patched call in `handover/thread.rs` now hands `surface_config_scoped` that
  `wide_color` instead of `false`, and the patched import in `handover.rs`
  keeps upstream's new `is_wide_color_config`. Upstream's lazy macOS
  `COPY_SRC` upgrade ([#4459](https://github.com/anomalyco/rune/pull/4459))
  reconfigures the existing configuration, so an overridden present mode
  survives it; the new Linux and Windows `App::ambient_fps` frame cap
  ([#4442](https://github.com/anomalyco/rune/pull/4442)) never touches the
  present mode.
  Upstream [#4710](https://github.com/anomalyco/rune/pull/4710) (`1eee23ec`)
  adds `WideColorBlend`. Today, `surface_config_with_blend` calls the same
  latency wrapper as embedded hosts with Rune's default latency. The native
  setup and Windows handover paths call `surface_config_scoped` directly.
  Upstream [#4666](https://github.com/anomalyco/rune/pull/4666)
  (`186a1b87`) adds a second Windows handover setup, a plain HWND swap chain
  for WARP (`prepare_warp_hwnd`); it configures the same native window, so it
  also calls `surface_config_scoped` with `top_level = true`. Rune-owned
  Wayland `xdg_popup` surfaces ([#4808](https://github.com/anomalyco/rune/pull/4808))
  have always kept the overlay policy.
  Through `9917f7d5` no new surface configuration call appeared: the
  patched files merged without conflicts, and upstream's changes to them (the
  per-window resource ledger, [#4987](https://github.com/anomalyco/rune/pull/4987);
  retained-layer presentation wiring, [#4809](https://github.com/anomalyco/rune/pull/4809);
  GPU-only outline texels, [#4972](https://github.com/anomalyco/rune/pull/4972))
  never touch the present mode. `rune-present`
  ([#5039](https://github.com/anomalyco/rune/pull/5039)) took frame timing and
  pacing out of this crate but not surface configuration, so the override
  stays in `src/window/`. At `2b7af1de`, popups share the renderer setup in
  `src/popup/gpu_surface.rs`, where they still pass `top_level: false`.
  In-place transparency changes keep the window's existing present mode.
  At `9eb34a72`, [#6015](https://github.com/anomalyco/rune/pull/6015) adds
  frame latency to surface setup and prefers FIFO on frame-paced Wayland
  when latency is explicitly 1. The override follows that automatic choice
  and uses the same queried capabilities. Overlay attachment moved to
  `src/overlay/surface/attach.rs` and still passes `top_level: false`.
  At `541435f0`, [#6364](https://github.com/anomalyco/rune/pull/6364) makes
  Windows honour explicit frame latency and defaults it to 2. Both Windows
  handover paths now pass the requested `frame_latency` to
  `surface_config_scoped` with `top_level: true`. The test-only surface in
  `src/render/element_shader/prewarm_pending_tests.rs` needs `top_level: false`
  too, as it did at `9eb34a72`, for the upstream library tests to compile.
- **IME purpose read-back:** `Runtime::ime_purpose` reports the content purpose
  sent with the frame's `ime_area` (`El::ime_purpose`), beside the public
  `ime_area` field, so Rex's headless tests can check that the terminal caret
  advertises `ImePurpose::Terminal` and text fields keep `Normal`. Read-only;
  nothing in Rune's behaviour changes. File: `src/runtime/api/elements.rs`.
- **Optional GSettings session-bus loss ([#79](../../docs/investigations/79-session-bus-loss.md)):**
  clear GIO's exit-on-close flag before creating GSettings in the shared
  preference reader. This now covers animation, double-click interval, contrast,
  text scale, colour scheme and caret blink fallbacks. Retain one owned shared connection
  reference for the backend's deferred acquisition and release the previous reference outside
  the mutex. An unavailable or closed bus leaves the preference unavailable.
  No retries or changes to the Settings portal or notification workers. Files:
  `src/platform/preferences/linux_fallback.rs` and safety comments in `src/platform/text_scale.rs`
  and `src/platform/caret_blink.rs`.
  Upstream [#4441](https://github.com/anomalyco/rune/pull/4441) (`65ce6bcc`)
  adds an off-portal fallback read of GNOME's `button-layout` for Rune's own
  frame (`src/window/titlebar/linux.rs`), which goes through the same
  `with_gsettings` and so through the guard; Rex draws its own window buttons
  and still reads `button-layout` through `rune::desktop_setting`. Upstream
  [#4509](https://github.com/anomalyco/rune/pull/4509) (`942268e7`) reads
  GNOME's `overlay-scrolling` for `system_scroll_bars()` the same way
  (`src/platform/scroll_bars.rs`), so it is guarded too.
  The hour-cycle fallback at `541435f0`
  ([#6318](https://github.com/anomalyco/rune/pull/6318)) shares that reader.
  Upstream's `leave_preferences_to_app()` skips these reads
  altogether, but with them the desktop's appearance, contrast, text scale and
  blink rate that Rex follows, so Rex does not call it and the guard stays.
- **Native titlebar interactions (partly upstream):** top-level mouse moves
  handled by Rune outside macOS still wait for travel of more than 3 pt on
  either axis. Upstream [#4439](https://github.com/anomalyco/rune/pull/4439)
  (`65d0a2bb`) adds the press's touch modality to the double-click pairing;
  touch presses are still never deferred, so the patch is unchanged. The
  patched test in `src/window/host/draw_tests.rs` checks that 3 pt emits no
  drag and 4 pt emits one. Upstream's press state machine
  now handles release, focus loss and double-click pairing. AppKit still starts
  moves on mouse-down; touch, Windows non-client hit testing and native edge
  resizing keep upstream policy. At `9eb34a72`, upstream put the press state
  machine in `src/runtime/input/titlebar/press.rs`. The patch splits across
  that file and `src/runtime/input/titlebar.rs`; `Host::from_app` in
  `src/window/host/init.rs` still enables the shorter threshold for native
  windows.
  At `ac6d2755`, [#7047](https://github.com/anomalyco/rune/pull/7047)
  adds a drag-only region. Both kinds of region use the native threshold.
  A drag-only press returns to rest without arming a double-click, checked
  in `src/runtime/input/titlebar_press_tests.rs`. Upstream's titlebar files
  are unchanged at `b6370e54`.
  Bare-region window menus no longer need a patch: X11 opens on release when
  the WM supports the menu, Wayland on press while the compositor serial is valid.
- **Screen reader watcher without a socket leak
  ([#439](https://github.com/shuv1337/rex-rune/issues/439)):** `src/a11y/unix.rs`.
  A `Get("org.a11y.Status", "ScreenReaderEnabled")` answered with
  `org.freedesktop.DBus.Error.InvalidArgs` or `UnknownProperty` (KDE Plasma's
  `org.a11y.Bus` has no such property) now means no screen reader, on the first read
  and on a refresh after an invalidation, and the watcher keeps its connection and
  its `PropertiesChanged` stream. Any other error, a timeout or a lost bus still
  reconnects with the same backoff. Each connection now runs on an executor the
  watcher ticks itself (`internal_executor(false)`): zbus 5.19 queues a `RemoveMatch`
  task holding a clone of the connection when a signal stream or proxy drops, and
  its own executor thread exits once it has no task left, so a task queued after
  the socket reader stopped never ran and its clone kept the socket open for good.
  `release` drops the stream and proxy, closes the connection and ticks until every
  reference is gone and no task is left. Tests: `src/a11y/unix_tests.rs` (error
  classification) and `src/a11y/unix_bus_tests.rs` (a private `dbus-daemon` with a
  stand-in `org.a11y.Bus`, skipped without `dbus-daemon`; one test counts the
  process's sockets across 28 connections, after one more to warm up, in a child
  test process). Upstream
  replaced zbus with its own D-Bus crate in
  [#8105](https://github.com/anomalyco/rune/pull/8105); on a bump past it, drop the
  executor part and check that the missing-property reading is still there.
- **A window GPU recovery gave up finishes
  ([#440](https://github.com/shuv1337/rex-rune/issues/440)):** when recovery gives
  up a window's surface (`Host::give_up_surface` in
  `src/window/host/create/surface.rs`), a window without `keep_running` now finishes
  as its close would (`give_up_core` and `Host::finish_given_up` in
  `src/window/host/lifecycle/close.rs`: `on_close` once, the handle closed with the
  reason, `Life::Finished`) instead of staying hidden in a process with no window.
  `keep_running` windows stay hidden with `window_error` as before, and with another
  window open only the given-up one goes. When no window keeping the loop is left
  after a give-up (`gpu_failure_ending` in `src/window/app_events/exit.rs`, read in
  `src/window/startup/cleanup.rs`), Rune logs the reason, the quit runs as usual and
  the process ends with status 1: `quit::fail_exit` and `exit_code` in
  `src/quit/process.rs` for a fast exit, and the run's error for an orderly one
  (`src/window/event_loop.rs`). `Host::gave_up` (`src/window/host.rs`,
  `host/init.rs`, `host/any_host.rs`, `AnyHost::gave_up` in `src/window/wake.rs`)
  and `Windows::gpu_failure` (`src/window/startup.rs`) carry it. A give-up while a
  quit is already under way leaves that quit's status alone. `turn_ends` paints, so a
  window can be given up there: `Windows::finish_event_loop_turn`
  (`src/window/handler/lifecycle.rs`) checks for cleanup again after it
  (`turn_needs_cleanup`, `hosts_need_turn_cleanup`), where upstream checked only for a
  pending focus request, so the loop never sleeps with no window left. A finishing
  window ends its Wayland drags (`wayland_drop_closed`) before its native window goes.
  Tests: `src/window/host/lifecycle/close_tests.rs`,
  `src/window/app_events_tests.rs` and `src/window/handler_tests.rs`.

To run the tests for these two patches, copy `src/` over an upstream checkout at
`b6370e54` and run, from it, `cargo test --profile test-quick -p rune --lib
--no-default-features` with the features Rex names in its `Cargo.toml`, filtered to
`a11y::unix`, `window::host::create::surface`, `window::gpu_surface`,
`window::app_events`, `window::state::life`, `window::quit_cleanup`,
`window::host::lifecycle::close`, `window::handler`, `window::event_loop`,
`window::host::gpu_loss`, `window::host::park_gpu` and `quit::`.

## Retired patches

- **Tooltip image uploads in release builds:** at `1830f3f9` Rex compared
  `dirty_epoch()` around `update_help()` because `ImageAtlas::copies` was
  debug-only ([#6829](https://github.com/anomalyco/rune/issues/6829)).
  [#6836](https://github.com/anomalyco/rune/pull/6836) (`f325d3fdd`) keeps
  that counter in optimized builds. At `8de8c1c3` the entire
  `src/runtime/frame/idle_paint.rs` is upstream's again.
- **Live text without reflow keeps off the layout store** (carried at
  `4d37ba9d` only): upstream [#4818](https://github.com/anomalyco/rune/pull/4818)
  made `FrameState::latch_live` (`src/runtime/motion/live_latch.rs`) read every
  live node's layout style (`fixed_taffy_box`), and a plain `El::live_text`
  node such as Rex's list scroll hint (`ScrollFx::hint_el`) could hold a slot
  the layout store had compacted away, panicking 11 of Rex's headless UI tests
  with an index out of bounds in `rune-taffy`'s `LayoutStore::style`. Upstream
  [#4981](https://github.com/anomalyco/rune/pull/4981) (`9fb44db6`, fixing
  upstream #4976) now reads it only for a present, mounted, dirty
  `live_text_reflow` node that is in the scene and not exiting, through the
  new bounds-checked `LayoutStore::mounted_style`, so `live_latch.rs` is
  upstream's again. Removing the patch from `4d37ba9d` still panics the same 11
  tests; at `9917f7d5` without it they and the full suite pass.
