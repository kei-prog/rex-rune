//! Colour operations on opaque, packed sRGB (`0xRRGGBB`).
//! OKLab transforms adapted from Reeper. Alpha compositing uses encoded sRGB,
//! matching the window renderer's `srgb_blend(true)` setting.

/// Decode one sRGB gamma channel (`0.0..=1.0`) to linear light.
pub fn srgb_decode(c: f32) -> f32 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Encode one linear light channel (`0.0..=1.0`) to sRGB gamma.
pub fn srgb_encode(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Linear sRGB `[r, g, b]` to OKLab `[L, a, b]` (Bjorn Ottosson's matrices).
pub fn linear_to_oklab(r: f32, g: f32, b: f32) -> [f32; 3] {
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// OKLab `[L, a, b]` to unclamped linear sRGB `[r, g, b]`.
pub fn oklab_to_linear([ll, a, b]: [f32; 3]) -> [f32; 3] {
    let l = ll + 0.396_337_78 * a + 0.215_803_76 * b;
    let m = ll - 0.105_561_346 * a - 0.063_854_17 * b;
    let s = ll - 0.089_484_18 * a - 1.291_485_5 * b;
    let (l, m, s) = (l * l * l, m * m * m, s * s * s);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
}

fn channels(color: u32) -> [f32; 3] {
    [16, 8, 0].map(|s| ((color >> s) & 255) as f32 / 255.)
}
fn pack(channels: [f32; 3]) -> u32 {
    channels.into_iter().fold(0, |rgb, c| {
        rgb << 8 | (255. * c.clamp(0., 1.)).round() as u32
    })
}
pub fn luminance(color: u32) -> f32 {
    let [r, g, b] = channels(color).map(srgb_decode);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}
pub fn contrast(a: u32, b: u32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
/// Above middle sRGB grey in linear luminance.
pub fn is_light(color: u32) -> bool {
    luminance(color) > srgb_decode(0.5)
}
/// Packed sRGB to OKLab.
pub fn oklab(color: u32) -> [f32; 3] {
    let [r, g, b] = channels(color).map(srgb_decode);
    linear_to_oklab(r, g, b)
}

/// Perceptual interpolation, gamut-clamped at the output.
pub fn blend(a: u32, b: u32, t: f32) -> u32 {
    let (a, b) = (oklab(a), oklab(b));
    pack(
        oklab_to_linear(std::array::from_fn(|i| {
            a[i] + (b[i] - a[i]) * t.clamp(0., 1.)
        }))
        .map(srgb_encode),
    )
}
pub fn on(fill: u32) -> u32 {
    if contrast(0xffffff, fill) >= contrast(0, fill) {
        0xffffff
    } else {
        0
    }
}
pub fn readable(ink: u32, bg: u32, toward: u32, floor: f32) -> u32 {
    (0..=32)
        .map(|i| blend(ink, toward, i as f32 / 32.))
        .find(|&c| contrast(c, bg) >= floor)
        .unwrap_or(toward)
}
/// Keep a status colour's hue. Mixing amber toward blue-grey text can turn
/// it nearly grey. Change OKLab lightness and reduce chroma only to fit sRGB.
pub fn readable_tone(tone: u32, surfaces: &[u32], dark: bool, floor: f32) -> u32 {
    let [l, a, b] = oklab(tone);
    let end = if dark { 1. } else { 0. };
    let mut chroma = 32;
    for step in 0..=32 {
        let lightness = l + (end - l) * (step as f32 / 32.);
        let color = loop {
            let scale = chroma as f32 / 32.;
            let rgb = oklab_to_linear([lightness, a * scale, b * scale]);
            if chroma == 0 || rgb.iter().all(|c| (-0.00001..=1.00001).contains(c)) {
                break pack(rgb.map(srgb_encode));
            }
            chroma -= 1;
        };
        if surfaces.iter().all(|&bg| contrast(color, bg) >= floor) {
            return color;
        }
    }
    if dark { 0xffffff } else { 0 }
}
pub fn soften(ink: u32, surfaces: &[u32], t: f32, floor: f32) -> u32 {
    let Some(&bg) = surfaces.first() else {
        return ink;
    };
    (0..=32)
        .rev()
        .map(|i| blend(ink, bg, t * i as f32 / 32.))
        .find(|&c| surfaces.iter().all(|&s| contrast(c, s) >= floor))
        .unwrap_or(ink)
}
/// Sky, teal, amber, rose, violet, cyan, sage and coral, as lifted tones for dark surfaces
/// and deepened ones for light surfaces.
const HOST_DOTS: [(u32, u32); 8] = [
    (0x7cc4ff, 0x0369a1),
    (0x5eead4, 0x0f766e),
    (0xfbbf24, 0xb45309),
    (0xfb7185, 0xbe123c),
    (0xa78bfa, 0x6d28d9),
    (0x67e8f9, 0x0e7490),
    (0x9ccc9c, 0x4d7c4d),
    (0xff9e7a, 0xc2410c),
];

/// FNV-1a, fixed here so a host keeps its colour across releases, platforms and host lists.
fn host_hue(endpoint: &str) -> usize {
    let hash = endpoint
        .trim()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    (hash % HOST_DOTS.len() as u64) as usize
}

/// Keep the endpoint's own hue when free. Earlier saved hosts have first choice.
pub fn host_glyph_index<'a>(endpoint: &str, hosts: impl Iterator<Item = &'a str>) -> usize {
    let mut used = [false; HOST_DOTS.len()];
    for host in hosts.take(used.len()) {
        let first = host_hue(host);
        let index = (first..first + used.len())
            .map(|i| i % used.len())
            .find(|&i| !used[i])
            .expect("one free hue per host");
        if host == endpoint {
            return index;
        }
        used[index] = true;
    }
    host_hue(endpoint)
}

/// Eight tones against a particular chrome surface. Bring the strongest colours back
/// toward the surface in OKLab as well as lifting the ones that would disappear.
pub fn host_glyph_colors(surface: u32, dark: bool) -> [u32; 8] {
    HOST_DOTS.map(|(light, deep)| {
        let base = if dark { light } else { deep };
        let legible = readable(base, surface, on(surface), 5.5);
        soften(legible, &[surface], 1., 5.5)
    })
}

/// A saved host's identifying dot, at least 3:1 against `surface`.
pub fn host_dot(endpoint: &str, surface: u32, dark: bool) -> u32 {
    host_dot_on(endpoint, &[surface], dark)
}

/// A saved host's identifying dot, at least 3:1 against every one of `surfaces`: a control's
/// resting and hovered fills, say, so the dot holds its contrast as the pointer arrives.
pub fn host_dot_on(endpoint: &str, surfaces: &[u32], dark: bool) -> u32 {
    let (lifted, deep) = HOST_DOTS[host_hue(endpoint)];
    let (base, toward) = if dark {
        (lifted, 0xffffff)
    } else {
        (deep, 0x000000)
    };
    (0..=32)
        .map(|i| blend(base, toward, i as f32 / 32.))
        .find(|&c| surfaces.iter().all(|&s| contrast(c, s) >= 3.0))
        .unwrap_or(toward)
}

/// Straight-alpha foreground over opaque background, rounded to display bytes.
pub fn over(fg: u32, bg: u32, alpha: f32) -> u32 {
    let (fg, bg, t) = (channels(fg), channels(bg), alpha.clamp(0., 1.));
    pack(std::array::from_fn(|i| fg[i] * t + bg[i] * (1. - t)))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gamma_compositing_and_wcag_reference_points() {
        assert_eq!(over(0xffffff, 0, 0.5), 0x808080);
        assert!((contrast(0, 0xffffff) - 21.).abs() < 1e-5);
        assert!((luminance(0xff0000) - 0.2126).abs() < 0.00001);
        for byte in 0..=255 {
            let c = byte as f32 / 255.;
            assert!((srgb_encode(srgb_decode(c)) - c).abs() < 0.00001);
        }
    }
    #[test]
    fn perceptual_interpolation_and_text_floors() {
        assert_eq!(blend(0, 0xffffff, 0.5), 0x636363);
        for c in [0, 0xffffff, 0x7c83ff, 0x161d28, 0xff0000] {
            assert_eq!(blend(c, c, 0.5), c);
            assert!(contrast(on(c), c) >= 4.5);
        }
        let text = readable(0xaaaaaa, 0xffffff, 0, 4.5);
        assert!(contrast(text, 0xffffff) >= 4.5);
        let quiet = soften(0xffffff, &[0, 0x333333], 0.8, 4.5);
        assert!(quiet != 0xffffff && contrast(quiet, 0x333333) >= 4.5);
    }
    #[test]
    fn host_dots_are_stable_spread_and_legible() {
        let endpoint = "ssh://kyle@shuvdev";
        assert_eq!(host_hue(endpoint), host_hue("  ssh://kyle@shuvdev\n"));
        assert_eq!(host_dot(endpoint, 0x001528, true), 0xff9e7a);
        assert_eq!(host_hue(""), 5);
        let hues: std::collections::HashSet<_> = (0..64)
            .map(|i| host_hue(&format!("ssh://host-{i}")))
            .collect();
        assert_eq!(hues.len(), HOST_DOTS.len());
        for (dark, surface) in [
            (true, 0),
            (true, 0x3a3a3a),
            (false, 0xffffff),
            (false, 0xc8c8c8),
        ] {
            for i in 0..HOST_DOTS.len() {
                let endpoint = (0..)
                    .map(|n| format!("unix:///run/{n}"))
                    .find(|e| host_hue(e) == i)
                    .unwrap();
                assert!(contrast(host_dot(&endpoint, surface, dark), surface) >= 3.0);
            }
        }
        // A single surface picks what `readable` would; several satisfy every one of them.
        assert_eq!(
            host_dot(endpoint, 0x303446, true),
            readable(0xff9e7a, 0x303446, 0xffffff, 3.0)
        );
        let surfaces = [0x303446, 0x4c4f68, 0x5b5f7a];
        for i in 0..64 {
            let dot = host_dot_on(&format!("ssh://host-{i}"), &surfaces, true);
            assert!(surfaces.iter().all(|&s| contrast(dot, s) >= 3.0));
        }
    }
}
