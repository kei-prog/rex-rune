//! Handing a link, a folder or a file to the desktop: `xdg-open` and the file manager's
//! D-Bus call on Linux, `open` on macOS. Terminal file and app links go through the
//! desktop portal, on Linux only.
#[cfg(target_os = "linux")]
pub mod portal;
pub const PORTAL_SUPPORTED: bool = cfg!(target_os = "linux");

#[cfg(not(target_os = "linux"))]
pub mod portal {
    #[cfg(not(test))]
    pub fn request(
        _: rex_rune::links::Target,
        _: bool,
        _: std::time::Instant,
    ) -> anyhow::Result<()> {
        anyhow::bail!("Local file links are unavailable on this platform.")
    }

    #[cfg(test)]
    pub fn prepare(_: &std::path::Path, _: bool) -> anyhow::Result<(std::fs::File, bool)> {
        anyhow::bail!("Local file links are unavailable on this platform.")
    }
}

use std::{
    ffi::OsStr,
    path::Path,
    process::{Command, Stdio},
    sync::Mutex,
};

/// The program that opens a link or a path with the user's own handler for it.
pub const OPENER: &str = if cfg!(target_os = "macos") {
    "/usr/bin/open"
} else {
    "xdg-open"
};

pub const URL_SUPPORTED: bool = cfg!(unix);

const MAX_URL_OPENERS: usize = 4;

struct UrlOpenerSlots(Mutex<usize>);

impl UrlOpenerSlots {
    const fn new() -> Self {
        Self(Mutex::new(0))
    }

    fn reserve(&self) -> Option<UrlOpenerSlot<'_>> {
        let mut active = self.0.lock().expect("URL opener slots");
        if *active >= MAX_URL_OPENERS {
            return None;
        }
        *active += 1;
        Some(UrlOpenerSlot { slots: self })
    }
}

struct UrlOpenerSlot<'a> {
    slots: &'a UrlOpenerSlots,
}

impl Drop for UrlOpenerSlot<'_> {
    fn drop(&mut self) {
        *self.slots.0.lock().expect("URL opener slots") -= 1;
    }
}

/// The opener's call for one target, which is its only argument, with nothing inherited.
pub fn command(target: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(OPENER);
    command
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

pub enum LaunchUrlError {
    Busy,
    Io(std::io::Error),
}

/// Start the desktop opener for a validated URL, or refuse if all four slots are busy.
/// The opener may wait for the browser, so reap it in the background.
#[cfg(not(test))]
pub fn launch_url(url: &url::Url) -> Result<(), LaunchUrlError> {
    static SLOTS: UrlOpenerSlots = UrlOpenerSlots::new();

    if !URL_SUPPORTED {
        return Err(LaunchUrlError::Io(std::io::ErrorKind::Unsupported.into()));
    }
    let slot = SLOTS.reserve().ok_or(LaunchUrlError::Busy)?;
    let (send, receive) =
        std::sync::mpsc::channel::<(std::process::Child, UrlOpenerSlot<'static>)>();
    std::thread::Builder::new()
        .name("rex-reap-url-opener".into())
        .spawn(move || {
            if let Ok((mut child, _slot)) = receive.recv() {
                let _ = child.wait();
            }
        })
        .map_err(LaunchUrlError::Io)?;
    let child = command(url.as_str()).spawn().map_err(LaunchUrlError::Io)?;
    assert!(
        send.send((child, slot)).is_ok(),
        "URL opener reaper is waiting"
    );
    Ok(())
}

/// The opener's call for one absolute path. `None` for a relative path, which the opener
/// could read as an option or an URL.
pub fn path_command(target: &Path) -> Option<Command> {
    target.is_absolute().then(|| command(target))
}

/// Run a prepared opener call and wait for it. A failure is its text.
#[cfg_attr(test, allow(dead_code))]
pub fn run(mut command: Command) -> Result<(), String> {
    match command.status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(status.to_string()),
        Err(error) => Err(error.to_string()),
    }
}

/// Open the file manager on `path`'s folder with the file selected, or failing that on the
/// folder alone. `path` is absolute.
#[cfg_attr(test, allow(dead_code))]
pub fn reveal(path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("not an absolute path".into());
    }
    // Finder's own reveal, or the file manager's own call: each selects the file.
    #[cfg(target_os = "macos")]
    let selected = {
        let mut reveal = command("-R");
        reveal.arg(path);
        run(reveal)
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let selected = show_items(path);
    #[cfg(not(unix))]
    let selected: Result<(), String> = Err("no call selects a file here".into());
    // Failing that, its folder.
    selected.or_else(|_| {
        let folder = path.parent().unwrap_or(Path::new("/"));
        run(path_command(folder).ok_or("not an absolute path")?)
    })
}

/// `org.freedesktop.FileManager1.ShowItems`: the file manager opens the folder with the file
/// selected.
#[cfg(all(unix, not(target_os = "macos")))]
#[cfg_attr(test, allow(dead_code))]
fn show_items(path: &Path) -> Result<(), String> {
    let uri = url::Url::from_file_path(path).map_err(|()| "not an absolute path".to_owned())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
        const NAME: &str = "org.freedesktop.FileManager1";
        let call = async {
            let conn = zbus::Connection::session().await?;
            let proxy =
                zbus::Proxy::new(&conn, NAME, "/org/freedesktop/FileManager1", NAME).await?;
            proxy
                .call::<_, _, ()>("ShowItems", &(vec![uri.to_string()], ""))
                .await
        };
        match tokio::time::timeout(std::time::Duration::from_secs(5), call).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(error.to_string()),
            Err(_) => Err("the file manager did not answer".into()),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::UrlOpenerSlots;

    #[test]
    fn remote_url_slots_cap_at_four_and_release_on_drop() {
        let slots = UrlOpenerSlots::new();
        let mut active: Vec<_> = (0..4).map(|_| slots.reserve().unwrap()).collect();
        assert!(slots.reserve().is_none(), "the fifth slot must be refused");
        drop(active.pop().unwrap());
        let replacement = slots.reserve().expect("dropping a slot frees it");
        assert!(slots.reserve().is_none(), "only one slot was released");
        drop(replacement);
        drop(active);
        let _active: Vec<_> = (0..4).map(|_| slots.reserve().unwrap()).collect();
    }
}
