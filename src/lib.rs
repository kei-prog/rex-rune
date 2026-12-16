/// Build provenance only. Runtime package markers/receipts distinguish official installs.
/// Unset (including ordinary source builds) deliberately means source, not tarball.
pub const BUILD_CHANNEL: &str = match option_env!("REX_RUNE_CHANNEL") {
    Some(channel) => channel,
    None => "source",
};

/// A Rex Rune version as every page, notice, command and copied report prints it: the
/// bare number, without the `v` of a release tag.
pub fn format_version(version: &str) -> String {
    version.trim().trim_start_matches(['v', 'V']).to_owned()
}

pub mod chrome_theme;
pub mod color;
pub mod connection;
pub mod download;
pub mod fuzzy;
pub mod hints;
pub mod hosts;
pub mod keymap;
pub mod layers;
pub mod layout;
pub mod legacy;
pub mod links;
pub mod notify_coord;
pub mod platform;
pub mod ports;
pub mod program_resume;
pub mod qr;
pub mod session_link;
pub mod settings;
pub mod slots;
pub mod ssh;
pub mod tailnet;
pub mod terminal;
pub mod terminal_theme;
pub mod transport;
pub mod update;
pub mod upload;
pub mod wire;
