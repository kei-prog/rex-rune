//! Font families from Rune's native catalog: fontconfig, Core Text, or DirectWrite.

/// The platform's own monospaced families, tried in order before bundled IBM Plex Mono.
#[cfg(target_os = "macos")]
pub const STAND_INS: &[&str] = &["SF Mono", "Menlo"];
#[cfg(windows)]
pub const STAND_INS: &[&str] = &["Cascadia Mono", "Consolas"];
#[cfg(not(any(target_os = "macos", windows)))]
pub const STAND_INS: &[&str] = &[];

pub const NOT_FOUND: &str = "No installed font family has this name";

/// Logical pixels per point of terminal font size: 4/3 at the 96 dpi reference,
/// 1 on macOS, where a point already is a logical pixel.
pub const PT_TO_PX: f32 = if cfg!(target_os = "macos") {
    1.
} else {
    96. / 72.
};

/// Core Text hides SF Mono's system family. Rune exposes it as `ui-monospace`, but
/// an installed family actually called SF Mono still takes precedence.
const SYSTEM_MONO_NAME: Option<&str> = if cfg!(target_os = "macos") {
    Some("SF Mono")
} else {
    None
};

fn system_mono_name() -> Option<&'static str> {
    SYSTEM_MONO_NAME.filter(|name| {
        !rune::text::installed_families()
            .iter()
            .any(|family| family.name().eq_ignore_ascii_case(name))
    })
}

pub fn uses_system_mono(name: &str) -> bool {
    SYSTEM_MONO_NAME.is_some_and(|system| system.eq_ignore_ascii_case(name))
        && system_mono_name().is_some()
}

/// The canonical display name and the name Rune should use in the terminal stack.
pub fn resolve(name: &str) -> Option<(&'static str, &'static str)> {
    let listed = rune::text::installed_families()
        .iter()
        .find(|family| family.name().eq_ignore_ascii_case(name));
    if let Some(family) = listed {
        Some((family.name(), family.name()))
    } else if let Some(system) = system_mono_name().filter(|s| s.eq_ignore_ascii_case(name)) {
        Some((system, "ui-monospace"))
    } else {
        ["monospace", "sans-serif", "serif"]
            .into_iter()
            .find(|generic| generic.eq_ignore_ascii_case(name))
            .map(|generic| (generic, generic))
    }
}

/// The weights the installed family `name` has, lightest first, as Rune's catalog lists
/// them: each static face's own, and every hundred within a variable font's range. Empty
/// when the platform does not list the family (a generic one, or the system's hidden
/// monospaced font), so its weights are not known.
pub fn weights(name: &str) -> &'static [u16] {
    rune::text::installed_families()
        .iter()
        .find(|family| family.name().eq_ignore_ascii_case(name))
        .map_or(&[], |family| family.weights())
}

pub fn installed() -> impl Iterator<Item = (&'static str, bool)> {
    rune::text::installed_families()
        .iter()
        .map(|family| (family.name(), family.monospace()))
        .chain(system_mono_name().map(|name| (name, true)))
}

#[cfg(test)]
pub const USES_FONTCONFIG: bool = cfg!(target_os = "linux");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pt_to_px_is_the_96_dpi_reference_except_on_macos() {
        #[cfg(target_os = "macos")]
        assert_eq!(PT_TO_PX, 1.);
        #[cfg(not(target_os = "macos"))]
        assert_eq!(PT_TO_PX, 4. / 3.);
    }

    #[test]
    fn missing_family_is_not_resolved_to_an_unrelated_face() {
        assert_eq!(resolve("No Such Family 7f3a"), None);
    }

    #[test]
    fn resolves_installed_families_case_insensitively() {
        if let Some((name, _)) = installed().next() {
            let upper = name.to_uppercase();
            if name.eq_ignore_ascii_case(&upper) {
                assert_eq!(resolve(&upper).map(|(name, _)| name), Some(name));
            }
        }
    }

    #[test]
    fn generic_families_are_css_keywords() {
        for name in ["monospace", "sans-serif", "serif"] {
            assert_eq!(resolve(name), Some((name, name)));
        }
    }

    #[test]
    fn weights_are_sorted_and_found_whatever_the_case_or_unknown() {
        assert!(weights("No Such Family 7f3a").is_empty());
        assert!(weights("monospace").is_empty());
        for family in rune::text::installed_families() {
            let listed = weights(&family.name().to_ascii_uppercase());
            assert!(
                !listed.is_empty() || family.weights().is_empty(),
                "{} is found whatever its case",
                family.name()
            );
            assert!(
                listed.windows(2).all(|pair| pair[0] < pair[1]),
                "{listed:?}"
            );
            assert!(listed.iter().all(|w| (1..=1000).contains(w)), "{listed:?}");
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn installed_family_survives_prepend_first() {
        const CHILD: &str = "REX_TEST_FONTCONFIG_PREPEND_FIRST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            assert!(installed().any(|entry| entry == ("Inter", false)));
            assert_eq!(
                resolve("ibm plex mono"),
                Some(("IBM Plex Mono", "IBM Plex Mono")),
                "prepend_first must not hide an explicitly requested installed family"
            );
            assert!(installed().any(|entry| entry == ("IBM Plex Mono", true)));
            return;
        }

        // Start a fresh process before Rune can cache the host's font catalog.
        let fixture = crate::app::scratch::Folder::new("fontconfig-prepend-first");
        std::fs::create_dir(fixture.join("fonts")).unwrap();
        let assets =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/rune/crates/rune/assets");
        for font in ["IBMPlexMono-Regular.ttf", "Inter-Medium.ttf"] {
            std::fs::copy(assets.join(font), fixture.join("fonts").join(font)).unwrap();
        }
        let config = fixture.join("fonts.conf");
        // The first rule supplies the generic alias a system config can add to
        // a named monospace family. The second mirrors Omarchy's preference.
        std::fs::write(
            &config,
            r#"<fontconfig>
                <dir prefix="relative">fonts</dir>
                <cachedir prefix="xdg">fontconfig</cachedir>
                <match target="pattern">
                    <test name="family"><string>IBM Plex Mono</string></test>
                    <edit name="family" mode="append"><string>monospace</string></edit>
                </match>
                <match target="pattern">
                    <test name="family" qual="any"><string>monospace</string></test>
                    <edit name="family" mode="prepend_first" binding="strong"><string>Inter</string></edit>
                </match>
            </fontconfig>"#,
        )
        .unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "app::platform::fonts::tests::installed_family_survives_prepend_first",
            ])
            .env(CHILD, "1")
            .env("FONTCONFIG_FILE", config)
            .env("FONTCONFIG_PATH", fixture.path())
            .env_remove("FONTCONFIG_SYSROOT")
            .env("XDG_CACHE_HOME", fixture.join("cache"))
            .env("RUNE_SYSTEM_FONTS", "on")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn core_text_lists_menlo_helvetica_and_the_system_mono_family() {
        let find = |name| installed().find(|(listed, _)| *listed == name);
        assert_eq!(find("Menlo"), Some(("Menlo", true)));
        assert_eq!(find("Helvetica"), Some(("Helvetica", false)));
        if uses_system_mono("SF Mono") {
            assert_eq!(find("SF Mono"), Some(("SF Mono", true)));
            assert_eq!(resolve("SF Mono"), Some(("SF Mono", "ui-monospace")));
        } else {
            assert_eq!(resolve("SF Mono"), Some(("SF Mono", "SF Mono")));
        }
    }

    #[test]
    #[cfg(windows)]
    fn direct_write_lists_consolas_and_arial() {
        let find = |name| installed().find(|(listed, _)| *listed == name);
        assert_eq!(find("Consolas"), Some(("Consolas", true)));
        assert_eq!(find("Arial"), Some(("Arial", false)));
        assert_eq!(resolve("consolas"), Some(("Consolas", "Consolas")));
    }
}
