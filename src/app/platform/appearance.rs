//! Whether the desktop states a light or dark preference at all. Rune answers dark where a
//! Linux desktop says neither (no portal `color-scheme`, GSettings, GTK or KDE preference),
//! which is what a bare desktop, a container or a fresh minimal install looks like. Rex reads
//! the desktop's own answer here so that, following the system, it can draw such a desktop
//! light, as its other windows are, while a desktop that asks for dark still gets dark.
//!
//! Only Linux and the BSDs ask; macOS and Windows always state an appearance, so there this
//! stays [`Desktop::Unread`] and the system's answer is used as it is.

/// What the desktop said about its appearance.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Desktop {
    /// No answer yet, or a platform that is not asked.
    #[default]
    Unread,
    Dark,
    Light,
    /// The desktop answered with no preference.
    Neither,
}

/// The desktop's answer as Rune gives it: dark, light or neither.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
pub fn desktop_from(dark: Option<bool>) -> Desktop {
    match dark {
        Some(true) => Desktop::Dark,
        Some(false) => Desktop::Light,
        None => Desktop::Neither,
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod watch {
    use super::Desktop;
    use std::sync::atomic::{AtomicU8, Ordering};

    static DESKTOP: AtomicU8 = AtomicU8::new(0);

    fn encode(desktop: Desktop) -> u8 {
        match desktop {
            Desktop::Unread => 0,
            Desktop::Dark => 1,
            Desktop::Light => 2,
            Desktop::Neither => 3,
        }
    }

    pub fn follow(wake: impl Fn() + Send + 'static) {
        rune::last_appearance(None, move |appearance| {
            DESKTOP.store(
                encode(super::desktop_from(appearance.dark)),
                Ordering::Relaxed,
            );
            wake();
        });
    }

    pub fn current() -> Desktop {
        if cfg!(test) {
            return Desktop::Unread;
        }
        match DESKTOP.load(Ordering::Relaxed) {
            1 => Desktop::Dark,
            2 => Desktop::Light,
            3 => Desktop::Neither,
            _ => Desktop::Unread,
        }
    }
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
mod watch {
    use super::Desktop;

    pub fn follow(wake: impl Fn() + Send + 'static) {
        let _ = wake;
    }

    pub fn current() -> Desktop {
        Desktop::Unread
    }
}

/// Hears the desktop's answers from now on, calling `wake` after each so the window can
/// read [`current`]. Call it before anything starts Rune's portal worker (a desktop setting
/// watch, the first window), so the first answer is not missed.
pub fn follow(wake: impl Fn() + Send + 'static) {
    watch::follow(wake)
}

/// The desktop's latest answer; always [`Desktop::Unread`] in tests, which set the window's
/// own copy instead.
pub fn current() -> Desktop {
    watch::current()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktops_answer_maps_to_dark_light_or_neither() {
        assert_eq!(desktop_from(Some(true)), Desktop::Dark);
        assert_eq!(desktop_from(Some(false)), Desktop::Light);
        assert_eq!(desktop_from(None), Desktop::Neither);
        assert_eq!(Desktop::default(), Desktop::Unread);
        assert_eq!(current(), Desktop::Unread, "tests never read the desktop");
    }
}
