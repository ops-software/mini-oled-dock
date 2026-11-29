//! The accent of the suite: the gates a colour passes to be drawn as the selection bar, the focus ring and the other
//! accent marks, and the presets offered to the person.

use super::Rgb;
use crate::tokens::{ACCENT_ATTENTION, ACCENT_DANGER};

/// Why a colour cannot be the accent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccentRefusal {
    /// Under 4.5:1 against the background.
    TooDark,
    /// Under 3:1 against the selected plate (white at alpha 34 over the background).
    LowOnSelection,
    /// Too close to the attention orange.
    NearAttention,
    /// Too close to the danger red.
    NearDanger,
}

/// The presets, in the order they are shown: Bianco, Ghiaccio, Lavanda, Lime, Rosa.
pub const ACCENT_PRESETS: [(&str, Rgb); 5] = [
    ("Bianco", Rgb(0xFF, 0xFF, 0xFF)),
    ("Ghiaccio", Rgb(0x6C, 0xB6, 0xFF)),
    ("Lavanda", Rgb(0xB4, 0xA2, 0xFF)),
    ("Lime", Rgb(0xB5, 0xE3, 0x5B)),
    ("Rosa", Rgb(0xFF, 0x9C, 0xCB)),
];

/// The least contrast with the background.
const MIN_ON_BG: f64 = 4.5;
/// The least contrast with the selected plate.
const MIN_ON_SELECTION: f64 = 3.0;
/// The least OKLab distance (times 100) from the attention and danger colours.
const MIN_DISTANCE: f64 = 12.0;
/// Alpha of the selected plate the accent sits on.
const SELECTED_ALPHA: u32 = 34;

fn lin(c: u32) -> f64 {
    let s = f64::from(c) / 255.0;
    if s <= 0.03928 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG relative luminance.
fn luminance(c: (u32, u32, u32)) -> f64 {
    0.2126 * lin(c.0) + 0.7152 * lin(c.1) + 0.0722 * lin(c.2)
}

/// WCAG contrast ratio.
pub(super) fn contrast(a: (u32, u32, u32), b: (u32, u32, u32)) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// OKLab of an sRGB colour.
fn oklab(c: (u32, u32, u32)) -> (f64, f64, f64) {
    let (r, g, b) = (lin(c.0), lin(c.1), lin(c.2));
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    (
        0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s,
    )
}

/// The OKLab distance of two colours, times 100.
pub(super) fn oklab_distance(a: (u32, u32, u32), b: (u32, u32, u32)) -> f64 {
    let (x, y) = (oklab(a), oklab(b));
    100.0 * ((x.0 - y.0).powi(2) + (x.1 - y.1).powi(2) + (x.2 - y.2).powi(2)).sqrt()
}

/// White at alpha 34 over `bg`: the plate a selected row has.
fn selected_plate(bg: (u32, u32, u32), alpha: u32) -> (u32, u32, u32) {
    let mix = |c: u32| (c * (255 - alpha) + 255 * alpha + 127) / 255;
    (mix(bg.0), mix(bg.1), mix(bg.2))
}

/// Whether `rgb` may be the accent over the background `bg`: 4.5:1 against the background, 3:1 against the selected
/// plate, and an OKLab distance (times 100) of 12 from the attention orange and from the danger red. The first gate
/// that fails is returned, in that order.
pub fn accent_check(rgb: Rgb, bg: Rgb) -> Result<(), AccentRefusal> {
    check(rgb, bg, SELECTED_ALPHA)
}

/// `accent_check` with the selected plate's alpha as a parameter (the tests move it to reach the plate gate).
fn check(rgb: Rgb, bg: Rgb, plate_alpha: u32) -> Result<(), AccentRefusal> {
    let c = (u32::from(rgb.0), u32::from(rgb.1), u32::from(rgb.2));
    let b = (u32::from(bg.0), u32::from(bg.1), u32::from(bg.2));
    if contrast(c, b) < MIN_ON_BG {
        return Err(AccentRefusal::TooDark);
    }
    if contrast(c, selected_plate(b, plate_alpha)) < MIN_ON_SELECTION {
        return Err(AccentRefusal::LowOnSelection);
    }
    if oklab_distance(c, ACCENT_ATTENTION) < MIN_DISTANCE {
        return Err(AccentRefusal::NearAttention);
    }
    if oklab_distance(c, ACCENT_DANGER) < MIN_DISTANCE {
        return Err(AccentRefusal::NearDanger);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The seven backgrounds of the dock.
    const BGS: [Rgb; 7] = [
        Rgb(0x00, 0x00, 0x00),
        Rgb(0x1C, 0x1C, 0x1E),
        Rgb(0x1A, 0x22, 0x2D),
        Rgb(0x0E, 0x1A, 0x33),
        Rgb(0x26, 0x16, 0x30),
        Rgb(0x2E, 0x11, 0x19),
        Rgb(0x10, 0x26, 0x1B),
    ];

    #[test]
    fn presets_come_in_the_spec_order() {
        let names: Vec<&str> = ACCENT_PRESETS.iter().map(|p| p.0).collect();
        assert_eq!(names, ["Bianco", "Ghiaccio", "Lavanda", "Lime", "Rosa"]);
        assert_eq!(ACCENT_PRESETS[0].1, Rgb(255, 255, 255));
        assert_eq!(ACCENT_PRESETS[1].1, Rgb(0x6C, 0xB6, 0xFF));
        assert_eq!(ACCENT_PRESETS[2].1, Rgb(0xB4, 0xA2, 0xFF));
        assert_eq!(ACCENT_PRESETS[3].1, Rgb(0xB5, 0xE3, 0x5B));
        assert_eq!(ACCENT_PRESETS[4].1, Rgb(0xFF, 0x9C, 0xCB));
    }

    #[test]
    fn every_preset_passes_on_every_dock_background() {
        for (name, rgb) in ACCENT_PRESETS {
            for bg in BGS {
                assert_eq!(accent_check(rgb, bg), Ok(()), "{name} on {bg:?}");
            }
        }
    }

    #[test]
    fn each_gate_names_its_variant() {
        let black = Rgb(0, 0, 0);
        assert_eq!(accent_check(Rgb(40, 40, 200), black), Err(AccentRefusal::TooDark));
        assert_eq!(accent_check(Rgb(0x80, 0x80, 0x80), Rgb(0xC0, 0xC0, 0xC0)), Err(AccentRefusal::TooDark));
        assert_eq!(accent_check(Rgb(0xFF, 0x8C, 0x00), black), Err(AccentRefusal::NearAttention));
        assert_eq!(accent_check(Rgb(0xFF, 0x96, 0x10), black), Err(AccentRefusal::NearAttention));
        assert_eq!(accent_check(Rgb(0xFF, 0x45, 0x3A), black), Err(AccentRefusal::NearDanger));
        assert_eq!(accent_check(Rgb(0xFF, 0x50, 0x48), black), Err(AccentRefusal::NearDanger));
    }

    #[test]
    fn the_selected_plate_gate_is_its_own_variant() {
        // At alpha 34 the plate gate never binds once the background gate holds; a heavier plate shows it works.
        let black = Rgb(0, 0, 0);
        assert_eq!(check(Rgb(255, 255, 255), black, 34), Ok(()));
        assert_eq!(check(Rgb(255, 255, 255), black, 200), Err(AccentRefusal::LowOnSelection));
        assert_eq!(check(Rgb(40, 40, 200), black, 200), Err(AccentRefusal::TooDark));
    }

    #[test]
    fn distances_are_near_the_documented_ones() {
        let d = |c: Rgb, to: (u32, u32, u32)| oklab_distance((u32::from(c.0), u32::from(c.1), u32::from(c.2)), to);
        let (att, dng) = (ACCENT_ATTENTION, ACCENT_DANGER);
        for (rgb, a, b) in [
            (ACCENT_PRESETS[0].1, 31.0, 40.0),
            (ACCENT_PRESETS[1].1, 31.0, 35.0),
            (ACCENT_PRESETS[2].1, 28.0, 29.0),
            (ACCENT_PRESETS[3].1, 22.0, 36.0),
            (ACCENT_PRESETS[4].1, 19.0, 20.0),
        ] {
            let (da, db) = (d(rgb, att), d(rgb, dng));
            assert!((da - a).abs() < 1.5 && (db - b).abs() < 1.5, "{rgb:?}: {da:.1} {db:.1} vs {a} {b}");
        }
    }
}
