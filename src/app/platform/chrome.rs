//! Whose frame the window has.

pub mod buttons;

/// Whether Rex draws the window's frame itself: no system title bar, and its own window
/// buttons ([`buttons`]), drag region and resize bands.
///
/// It does on Linux, where an app-drawn frame is the norm and a tiling compositor gives
/// none. The window stays borderless under every window system instead of taking Rune's
/// `Titlebar` there, which would draw the desktop's buttons only on a Wayland compositor
/// without server-side decorations (GNOME) and put the system's title bar back above the
/// toolbar everywhere else (X11, KDE Plasma, Sway).
///
/// macOS keeps the system's frame: its traffic lights, edge resizing, full screen and
/// window tiling, behaving as they do in every Mac app. A borderless window there has no
/// close, minimize or zoom button and cannot be resized by its edges (winit cannot start an
/// edge resize on macOS).
pub const OWN_FRAME: bool = !cfg!(target_os = "macos");

/// Whether Rex can round the corners of its window (Rounded window corners, #368): only on
/// Linux, where the window is a borderless surface whose shape is the app's to draw. macOS
/// and Windows shape their own windows, so the setting is not offered there.
pub const ROUND_WINDOW: bool = cfg!(target_os = "linux");

/// Whether Rex can draw its window's background translucent (Background opacity, #392):
/// only on Linux, the one platform where a transparent Rune window has been checked. Elsewhere
/// the setting is not offered and a saved or `--background-opacity` value draws opaque.
pub const TRANSLUCENT_WINDOW: bool = cfg!(target_os = "linux");

/// The radius of a rounded window's corners, in window points at every interface zoom: the
/// design system's radius for pane cards and popovers.
pub const WINDOW_RADIUS: f32 = 12.;

/// Whether the desktop shows what is behind the window where the window draws nothing, so
/// a rounded corner or a translucent background shows the desktop instead of black: always
/// on Wayland, and on X11 only while a compositing manager runs. Asked when either setting
/// changes, at launch and each time the window comes forward, never per frame.
pub fn composited() -> bool {
    // Tests never open a display connection.
    cfg!(test) || desktop_composites()
}

#[cfg(target_os = "linux")]
fn desktop_composites() -> bool {
    // winit's own order: Wayland when the session names a compositor, else X11.
    let named = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    named("WAYLAND_DISPLAY") || named("WAYLAND_SOCKET") || x11_compositing_manager()
}

/// Only Linux asks ([`ROUND_WINDOW`], [`TRANSLUCENT_WINDOW`]).
#[cfg(not(target_os = "linux"))]
fn desktop_composites() -> bool {
    false
}

/// Whether a compositing manager owns this X11 screen's `_NET_WM_CM_Sn` selection (EWMH).
/// False when the display cannot be asked.
#[cfg(target_os = "linux")]
fn x11_compositing_manager() -> bool {
    use x11rb::protocol::xproto::ConnectionExt;
    let owner = || {
        let (connection, screen) = x11rb::connect(None).ok()?;
        let name = format!("_NET_WM_CM_S{screen}");
        let atom = connection.intern_atom(false, name.as_bytes()).ok()?;
        let owner = connection
            .get_selection_owner(atom.reply().ok()?.atom)
            .ok()?;
        Some(owner.reply().ok()?.owner)
    };
    owner().is_some_and(|window| window != x11rb::NONE)
}

/// Whether Rex's toolbar is the window's title bar ([`TITLEBAR`]): one row with the traffic
/// lights at its leading end and no native title, as in Rex for macOS.
pub const UNIFIED: bool = cfg!(target_os = "macos");

/// The unified title row's height in points, before the interface zoom: tall enough for a
/// tab pill's track to stay clear of the row's edges.
pub const TITLE_ROW: f32 = 38.;

/// The title bar Rex draws itself, where it does ([`UNIFIED`]): Rune hides the native one,
/// runs the content under a transparent title bar and centres the traffic lights in the row.
pub const TITLEBAR: Option<rune::Titlebar> = if UNIFIED {
    Some(rune::Titlebar::new(TITLE_ROW))
} else {
    None
};

/// The frame to ask Rune for: on macOS a standard titled window, which [`TITLEBAR`] then
/// replaces with a transparent title bar over the content. Other platforms keep their frame
/// either way.
pub const FRAME: rune::Chrome = rune::Chrome {
    full_size_content: false,
    ..rune::Chrome::DEFAULT
};

/// The platform's one window system, where it has one, for the debug report. `None` where
/// the session decides (X11 or Wayland).
pub const WINDOW_SYSTEM: Option<&str> = if cfg!(target_os = "macos") {
    Some("Quartz")
} else {
    None
};
