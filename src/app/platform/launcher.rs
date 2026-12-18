//! Update only the icon of an existing per-user Rex Rune desktop entry.
use crate::app::{APP_ID, app_icon, workspace::Workspace};
use anyhow::{Result, ensure};
use rex_rune::{platform::dirs, settings::Settings};
use rune::Icon;
use std::{fs, io, io::Write, os::unix::fs::PermissionsExt, path::Path};
use tempfile::NamedTempFile;

pub fn update_launcher(s: &Workspace) -> Result<()> {
    if cfg!(test)
        || s.options.app_id.is_some()
        || s.options.config.is_some()
        || std::env::var_os("REX_CONFIG_DIR").is_some()
        || s.settings_path != Settings::path()
    {
        return Ok(());
    }
    update(
        &dirs::xdg_data_dir(),
        app_icon::svg(s.settings.interface.app_icon),
    )
}

fn name(icon: &Icon) -> String {
    format!("{APP_ID}-{}", icon.name.to_ascii_lowercase())
}

/// Byte span of the `Icon=` value inside `[Desktop Entry]`, ignoring desktop action groups.
fn main_icon_span(entry: &str) -> Option<(usize, usize)> {
    if entry.contains('\r') {
        return None;
    }
    let mut in_main = false;
    let mut offset = 0;
    for line in entry.split('\n') {
        let line_start = offset;
        offset += line.len() + 1;
        if !in_main {
            if line.trim().is_empty() || line.starts_with('#') {
                continue;
            }
            if line == "[Desktop Entry]" {
                in_main = true;
                continue;
            }
            return None;
        }
        if line.starts_with('[') {
            return None;
        }
        if let Some(value) = line.strip_prefix("Icon=") {
            let start = line_start + "Icon=".len();
            return Some((start, start + value.len()));
        }
    }
    None
}

fn update(data: &Path, art: &Icon) -> Result<()> {
    if !data.is_absolute() {
        return Ok(());
    }
    let applications = data.join("applications");
    let path = applications.join(format!("{APP_ID}.desktop"));
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() => meta,
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let entry = fs::read_to_string(&path)?;
    // Leave custom icons and the icons of any desktop actions alone.
    let Some((start, end)) = main_icon_span(&entry) else {
        return Ok(());
    };
    let current = &entry[start..end];
    if current != APP_ID
        && !app_icon::ICONS
            .iter()
            .any(|(_, icon)| current == name(icon))
    {
        return Ok(());
    }
    let next = name(art);
    let theme = data.join("icons/hicolor");
    let icons = theme.join("scalable/apps");
    fs::create_dir_all(&icons)?;
    let svg = icons.join(format!("{next}.svg"));
    match fs::symlink_metadata(&svg) {
        Ok(svg_meta) => {
            ensure!(
                svg_meta.is_file() && fs::read_to_string(&svg)? == art.body,
                "another file already uses {}",
                svg.display()
            );
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let mut file = NamedTempFile::new_in(&icons)?;
            file.write_all(art.body.as_bytes())?;
            file.as_file()
                .set_permissions(fs::Permissions::from_mode(0o644))?;
            file.persist_noclobber(&svg)?;
        }
        Err(error) => return Err(error.into()),
    }
    // Desktop icon loaders check the theme root's timestamp for stale caches.
    fs::File::open(theme)?.set_modified(std::time::SystemTime::now())?;
    if current != next {
        let mut updated = String::with_capacity(entry.len() + next.len());
        updated.push_str(&entry[..start]);
        updated.push_str(&next);
        updated.push_str(&entry[end..]);
        let mut file = NamedTempFile::new_in(&applications)?;
        file.write_all(updated.as_bytes())?;
        file.as_file().set_permissions(meta.permissions())?;
        file.persist(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::scratch::Folder;
    use rex_rune::settings::interface::AppIcon;

    const ENTRY: &str = include_str!("../../../resources/dev.shuv.rex-rune.desktop");

    #[test]
    fn app_icon_switches_only_the_main_launcher_icon() -> Result<()> {
        let folder = Folder::new("launcher-icon");
        let data = folder.path();
        let applications = data.join("applications");
        let desktop = applications.join(format!("{APP_ID}.desktop"));
        let shell = app_icon::svg(AppIcon::Shell);
        update(data, shell)?;
        assert!(!applications.exists());

        fs::create_dir(&applications)?;
        let original = format!(
            "# Installed by desktop-file-install\n\n{ENTRY}\n[Desktop Action New]\nIcon={APP_ID}\n"
        );
        fs::write(&desktop, &original)?;
        update(data, shell)?;
        assert_eq!(
            fs::read_to_string(&desktop)?,
            original.replacen(
                &format!("Icon={APP_ID}\n"),
                &format!("Icon={APP_ID}-shell\n"),
                1
            )
        );
        let svg = data.join(format!("icons/hicolor/scalable/apps/{APP_ID}-shell.svg"));
        assert_eq!(fs::read_to_string(&svg)?, shell.body);
        assert_eq!(
            fs::symlink_metadata(&svg)?.permissions().mode() & 0o777,
            0o644
        );

        let theme = data.join("icons/hicolor");
        fs::File::open(&theme)?.set_modified(std::time::UNIX_EPOCH)?;
        update(data, app_icon::svg(AppIcon::Bright))?;
        assert!(theme.metadata()?.modified()? > std::time::UNIX_EPOCH);

        // If an installer overwrote the launcher back to the default icon, choosing the same
        // icon again reapplies it.
        fs::write(&desktop, &original)?;
        update(data, shell)?;
        let restored = fs::read_to_string(&desktop)?;
        assert!(restored.contains(&format!("Icon={APP_ID}-shell\n")));
        assert!(restored.ends_with(&format!("[Desktop Action New]\nIcon={APP_ID}\n")));

        // Foreign content or a broken symlink at the SVG path refuses without altering the
        // launcher.
        fs::write(&svg, "other artwork")?;
        assert!(update(data, shell).is_err());
        assert_eq!(fs::read_to_string(&svg)?, "other artwork");
        assert_eq!(fs::read_to_string(&desktop)?, restored);

        let broken_svg = data.join(format!("icons/hicolor/scalable/apps/{APP_ID}-vibe.svg"));
        std::os::unix::fs::symlink(data.join("missing.svg"), &broken_svg)?;
        assert!(update(data, app_icon::svg(AppIcon::Vibe)).is_err());
        assert!(broken_svg.is_symlink());
        assert_eq!(fs::read_to_string(&desktop)?, restored);
        Ok(())
    }

    #[test]
    fn app_icon_leaves_custom_and_linked_launchers_alone() -> Result<()> {
        let folder = Folder::new("launcher-custom");
        let data = folder.path();
        let apps = data.join("applications");
        fs::create_dir(&apps)?;
        let path = apps.join(format!("{APP_ID}.desktop"));
        let shell = app_icon::svg(AppIcon::Shell);
        let custom = ENTRY.replace(&format!("Icon={APP_ID}"), "Icon=custom");
        fs::write(&path, &custom)?;
        update(data, shell)?;
        assert_eq!(fs::read_to_string(&path)?, custom);

        let target = data.join("managed.desktop");
        fs::rename(&path, &target)?;
        fs::write(&target, ENTRY)?;
        std::os::unix::fs::symlink(&target, &path)?;
        update(data, shell)?;
        assert!(path.is_symlink());
        assert_eq!(fs::read_to_string(&target)?, ENTRY);
        assert!(!data.join("icons").exists());

        // A broken symlink is ignored quietly too.
        fs::remove_file(&target)?;
        update(data, shell)?;
        assert!(path.is_symlink());
        assert!(!data.join("icons").exists());
        Ok(())
    }
}
