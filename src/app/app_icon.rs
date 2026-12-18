//! One local choice for the app's artwork, independent of program and tab icons.
use super::{
    settings_kit::{INSET, card, footnote, section},
    settings_nav,
    theme::*,
    workspace::Workspace,
};
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use rex_rune::settings::interface::AppIcon;
use rune::{
    Cursor, El, Icon, Tx, col, icon,
    image::{SvgRasterOptions, svg_rgba_with_options},
    row, text,
};

#[rustfmt::skip]
pub(super) static ICONS: [(AppIcon, Icon); 5] = [
    (AppIcon::Bright, Icon::svg("Bright", include_str!("../../resources/icons/rex-bright.svg"))),
    (AppIcon::Twilight, Icon::svg("Twilight", include_str!("../../resources/icons/rex-twilight.svg"))),
    (AppIcon::Vibe, Icon::svg("Vibe", include_str!("../../resources/icons/rex-vibe.svg"))),
    (AppIcon::Shell, Icon::svg("Shell", include_str!("../../resources/icons/rex-shell.svg"))),
    (AppIcon::Spookie, Icon::svg("Spookie", include_str!("../../resources/icons/rex-spookie.svg"))),
];

pub(super) fn svg(choice: AppIcon) -> &'static Icon {
    ICONS
        .iter()
        .find(|(id, _)| *id == choice)
        .map(|(_, icon)| icon)
        .expect("every AppIcon has artwork")
}

/// Rune's window API takes an encoded bitmap. Only rasterize the selected icon.
fn window_png(art: &Icon) -> anyhow::Result<Vec<u8>> {
    let (w, h, rgba) = svg_rgba_with_options(art.body.as_bytes(), &SvgRasterOptions::new(256))?;
    let mut png = Vec::new();
    PngEncoder::new(&mut png).write_image(&rgba, w, h, ExtendedColorType::Rgba8)?;
    Ok(png)
}

pub fn set_window_icon(choice: AppIcon) -> anyhow::Result<()> {
    rune::set_app_icon(window_png(svg(choice))?).map_err(anyhow::Error::msg)
}

fn choose(s: &mut Workspace, choice: AppIcon) {
    let previous = s.settings.interface.app_icon;
    if previous != choice {
        s.settings.interface.app_icon = choice;
        if !s.save() {
            s.settings.interface.app_icon = previous;
            return;
        }
        if let Err(error) = set_window_icon(choice) {
            s.notify(format!("Could not load the window icon: {error}"));
        }
    }
    // Selecting the same tile can restore a launcher replaced by an installer.
    if let Err(error) = super::platform::update_launcher(s) {
        s.notify(format!("Could not update the launcher icon: {error}"));
    }
}

pub fn picker(s: &Workspace, room: f32) -> El {
    const TITLE: &str = "App icon";
    let palette = palette();
    let k = palette.kit();
    let columns = if room >= ICONS.len() as f32 * 72. {
        ICONS.len()
    } else {
        ICONS.len().div_ceil(2)
    };
    let labels: String = ICONS
        .iter()
        .map(|(_, art)| art.name)
        .collect::<Vec<_>>()
        .join(" ");
    let marked = settings_nav::will_mark(TITLE);
    let mut group = settings_nav::row(
        TITLE,
        &labels,
        col()
            .key("app-icons")
            .role("radiogroup")
            .label(TITLE)
            .focus_group()
            .w_full()
            .gap(6.)
            .padding(INSET),
    );
    for (row_index, choices) in ICONS.chunks(columns).enumerate() {
        let mut line = row().key(format!("row-{row_index}")).w_full().gap(6.);
        for &(choice, ref art) in choices {
            let name = art.name;
            let on = choice == s.settings.interface.app_icon;
            let mut tile = col()
                .key(format!("app-icon-{name}"))
                .role("radio")
                .label(name)
                .focusable(true)
                .focus_selected(on)
                .focus_ring(2., 2., k.c.border_focus)
                .w(0.)
                .grow(1.)
                .center()
                .py(9.)
                .gap(6.)
                .radius(10.)
                .continuous_corners()
                .on_press(move |s: &mut Workspace, _: &mut Tx| choose(s, choice))
                .child(icon(art, 44.))
                .child(
                    text(name)
                        .font(if on { medium(12.) } else { ui(12.) })
                        .color(rgb(if on || marked {
                            ink()
                        } else {
                            muted_on_card_inset()
                        })),
                );
            if on {
                let (fill, outline) = selection(false);
                tile = tile.fill(fill).border(2., outline);
            } else {
                tile = tile
                    .cursor(Cursor::Pointer)
                    .hover(k.c.hover)
                    .press(k.c.pressed);
            }
            line = line.child(tile);
        }
        group = group.child(line);
    }
    section(
        TITLE,
        [
            card([group]),
            footnote("New windows use the selected icon. Your desktop may keep its own icon."),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_icons_render_with_transparent_corners() {
        let mut rendered = Vec::with_capacity(ICONS.len());
        for (_, icon) in &ICONS {
            let png = window_png(icon).unwrap();
            let pixels = image::load_from_memory(&png).unwrap().into_rgba8();
            assert_eq!(pixels.dimensions(), (256, 256));
            assert_eq!(pixels.get_pixel(0, 0)[3], 0, "{}", icon.name);
            assert_eq!(pixels.get_pixel(128, 128)[3], 255, "{}", icon.name);
            assert!(
                !rendered.contains(&png),
                "{} rendered identically to an earlier icon",
                icon.name
            );
            rendered.push(png);
        }
    }
}
