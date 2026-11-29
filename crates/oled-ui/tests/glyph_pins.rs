//! Pins the rasterisation of every glyph that existed before the line set: the kit's variants and every function of the shared
//! glyph module (the dock re-exports them), at 16 and 24 px. A new shape must never move an old one.

use oled_ui::gfx::canvas::glyph_hit_counts;
use oled_ui::gfx::glyphs as g;
use oled_ui::Glyph;

/// FNV-1a over the hit counts of a shape at 16 and 24 px.
fn hash(shape: &dyn Fn(f32, f32) -> bool) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for size in [16, 24] {
        for b in glyph_hit_counts(size, shape).iter() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

type Entry = (String, u64);

fn functions() -> Vec<Entry> {
    let mut v: Vec<Entry> = vec![
        ("g::bell_shape".into(), hash(&g::bell_shape)),
        ("g::badge_shape".into(), hash(&g::badge_shape)),
        ("g::bell_badge_shape".into(), hash(&g::bell_badge_shape)),
        ("g::power_shape".into(), hash(&g::power_shape)),
        ("g::show_desktop_shape".into(), hash(&g::show_desktop_shape)),
        ("g::windows_logo_shape".into(), hash(&g::windows_logo_shape)),
        ("g::ethernet_shape".into(), hash(&g::ethernet_shape)),
        ("g::battery_outline_shape".into(), hash(&g::battery_outline_shape)),
        ("g::bolt_shape".into(), hash(&g::bolt_shape)),
        ("g::battery_off_shape".into(), hash(&g::battery_off_shape)),
        ("g::chevron_up_shape".into(), hash(&g::chevron_up_shape)),
        ("g::chevron_down_shape".into(), hash(&g::chevron_down_shape)),
        ("g::chevron_left_shape".into(), hash(&g::chevron_left_shape)),
        ("g::chevron_right_shape".into(), hash(&g::chevron_right_shape)),
        ("g::close_shape".into(), hash(&g::close_shape)),
        ("g::moon_shape".into(), hash(&g::moon_shape)),
        ("g::lock_shape".into(), hash(&g::lock_shape)),
        ("g::restart_shape".into(), hash(&g::restart_shape)),
        ("g::gear_shape".into(), hash(&g::gear_shape)),
        ("g::startup_shape".into(), hash(&g::startup_shape)),
        ("g::exit_shape".into(), hash(&g::exit_shape)),
        ("g::check_shape".into(), hash(&g::check_shape)),
        ("g::pencil_shape".into(), hash(&g::pencil_shape)),
        ("g::palette_shape".into(), hash(&g::palette_shape)),
        ("g::bar_shape".into(), hash(&g::bar_shape)),
        ("g::grid_shape".into(), hash(&g::grid_shape)),
        ("g::list_shape".into(), hash(&g::list_shape)),
        ("g::monitor_shape".into(), hash(&g::monitor_shape)),
        ("g::refresh_shape".into(), hash(&g::refresh_shape)),
        ("g::info_shape".into(), hash(&g::info_shape)),
        ("g::circle_shape".into(), hash(&g::circle_shape)),
        ("g::drop_shape".into(), hash(&g::drop_shape)),
        ("g::square_shape".into(), hash(&g::square_shape)),
        ("g::text_shape".into(), hash(&g::text_shape)),
        ("g::ring_shape".into(), hash(&g::ring_shape)),
        ("g::bars_shape".into(), hash(&g::bars_shape)),
        ("g::globe_shape".into(), hash(&g::globe_shape)),
        ("g::clock_shape".into(), hash(&g::clock_shape)),
        ("g::download_shape".into(), hash(&g::download_shape)),
        ("g::folder_shape".into(), hash(&g::folder_shape)),
        ("g::equals_shape".into(), hash(&g::equals_shape)),
        ("g::prompt_shape".into(), hash(&g::prompt_shape)),
        ("g::window_shape".into(), hash(&g::window_shape)),
        ("g::document_shape".into(), hash(&g::document_shape)),
        ("g::image_shape".into(), hash(&g::image_shape)),
        ("g::archive_shape".into(), hash(&g::archive_shape)),
        ("g::executable_shape".into(), hash(&g::executable_shape)),
        ("g::copy_shape".into(), hash(&g::copy_shape)),
        ("g::log_shape".into(), hash(&g::log_shape)),
        ("g::keycap_shape".into(), hash(&g::keycap_shape)),
        ("g::speaker_icon".into(), hash(&g::speaker_icon)),
        ("g::wifi_icon".into(), hash(&g::wifi_icon)),
        ("g::eye_icon".into(), hash(&g::eye_icon)),
        ("g::battery_icon".into(), hash(&g::battery_icon)),
        ("g::search_shape".into(), hash(&g::search_shape)),
        ("g::filter_shape".into(), hash(&g::filter_shape)),
        ("g::more_shape".into(), hash(&g::more_shape)),
        ("g::pin_shape".into(), hash(&g::pin_shape)),
        ("g::cut_shape".into(), hash(&g::cut_shape)),
        ("g::paste_shape".into(), hash(&g::paste_shape)),
        ("g::delete_shape".into(), hash(&g::delete_shape)),
        ("g::cpu_shape".into(), hash(&g::cpu_shape)),
        ("g::memory_shape".into(), hash(&g::memory_shape)),
        ("g::disk_shape".into(), hash(&g::disk_shape)),
        ("g::shield_shape".into(), hash(&g::shield_shape)),
        ("g::minimize_shape".into(), hash(&g::minimize_shape)),
        ("g::maximize_shape".into(), hash(&g::maximize_shape)),
        ("g::restore_shape".into(), hash(&g::restore_shape)),
        ("g::plus_shape".into(), hash(&g::plus_shape)),
        ("g::star_shape".into(), hash(&g::star_shape)),
        ("g::cloud_shape".into(), hash(&g::cloud_shape)),
        ("g::link_shape".into(), hash(&g::link_shape)),
        ("g::error_shape".into(), hash(&g::error_shape)),
        ("g::pause_shape".into(), hash(&g::pause_shape)),
        ("g::sort_up_outline_shape".into(), hash(&g::sort_up_outline_shape)),
        ("g::sort_down_outline_shape".into(), hash(&g::sort_down_outline_shape)),
    ];
    for badge in [false, true] {
        v.push((format!("bell_off({badge})"), hash(&|u, v| g::bell_off_shape(u, v, badge))));
        v.push((format!("net_badge({badge})"), hash(&|u, v| g::net_badge_shape(u, v, badge))));
        v.push((format!("eye({badge})"), hash(&|u, v| g::eye_shape(u, v, badge))));
    }
    for waves in 0..=3u32 {
        for muted in [false, true] {
            v.push((format!("speaker({waves},{muted})"), hash(&|u, v| g::speaker_shape(u, v, waves, muted))));
        }
    }
    for bars in 0..=4u8 {
        v.push((format!("wifi({bars})"), hash(&|u, v| g::wifi_shape(u, v, bars))));
    }
    for percent in [0u8, 25, 50, 75, 100] {
        for bolt in [false, true] {
            v.push((
                format!("battery_fill({percent},{bolt})"),
                hash(&|u, v| g::battery_fill_shape(u, v, percent, bolt)),
            ));
        }
    }
    for kind in [
        g::DeviceGlyph::Speaker,
        g::DeviceGlyph::Headphones,
        g::DeviceGlyph::Headset,
        g::DeviceGlyph::LineOut,
        g::DeviceGlyph::Display,
        g::DeviceGlyph::Digital,
    ] {
        v.push((format!("device({kind:?})"), hash(&|u, v| g::device_shape(u, v, kind))));
    }
    v
}

/// The variants the kit had before the line set, in declaration order.
const OLD_VARIANTS: [Glyph; 55] = [
    Glyph::ChevronUp,
    Glyph::ChevronDown,
    Glyph::ChevronLeft,
    Glyph::ChevronRight,
    Glyph::Close,
    Glyph::Check,
    Glyph::Gear,
    Glyph::Info,
    Glyph::Refresh,
    Glyph::Folder,
    Glyph::Document,
    Glyph::Image,
    Glyph::Archive,
    Glyph::Executable,
    Glyph::Copy,
    Glyph::Globe,
    Glyph::Clock,
    Glyph::Download,
    Glyph::Lock,
    Glyph::Power,
    Glyph::Restart,
    Glyph::Pencil,
    Glyph::Eye,
    Glyph::EyeOff,
    Glyph::Grid,
    Glyph::List,
    Glyph::Monitor,
    Glyph::Window,
    Glyph::Prompt,
    Glyph::Search,
    Glyph::Filter,
    Glyph::More,
    Glyph::Pin,
    Glyph::Cut,
    Glyph::Paste,
    Glyph::Delete,
    Glyph::SortUp,
    Glyph::SortDown,
    Glyph::Expander,
    Glyph::Cpu,
    Glyph::Memory,
    Glyph::Disk,
    Glyph::Network,
    Glyph::Shield,
    Glyph::Minimize,
    Glyph::Maximize,
    Glyph::Restore,
    Glyph::Plus,
    Glyph::Star,
    Glyph::Cloud,
    Glyph::Link,
    Glyph::Error,
    Glyph::Pause,
    Glyph::SortUpOutline,
    Glyph::SortDownOutline,
];

fn variants() -> Vec<Entry> {
    OLD_VARIANTS.iter().map(|gl| (format!("{gl:?}"), hash(&gl.shape()))).collect()
}

const PINS: &[(&str, u64)] = &[
    ("g::bell_shape", 0x0d6e44f0de527e8f),
    ("g::badge_shape", 0x5fb669475d320135),
    ("g::bell_badge_shape", 0xb47950452d329f83),
    ("g::power_shape", 0xa34415319d68bee7),
    ("g::show_desktop_shape", 0x11eabb8a76d9c4a5),
    ("g::windows_logo_shape", 0xb45520c87b25d3a5),
    ("g::ethernet_shape", 0xd41fd356f9fbb161),
    ("g::battery_outline_shape", 0xe29ee314e6d36da9),
    ("g::bolt_shape", 0x9a0eb3fa5abed16d),
    ("g::battery_off_shape", 0x23c54b88299a23fe),
    ("g::chevron_up_shape", 0xca00ce96811c83c3),
    ("g::chevron_down_shape", 0x4e31f1f31e45c6f3),
    ("g::chevron_left_shape", 0x3782a2386bfbbca9),
    ("g::chevron_right_shape", 0x5984bddab4473641),
    ("g::close_shape", 0xb993a2968aeaba69),
    ("g::moon_shape", 0xc936060b40f1c764),
    ("g::lock_shape", 0x99da3beb03128435),
    ("g::restart_shape", 0x5a13cad417c4a062),
    ("g::gear_shape", 0x6acee6c4538ebe29),
    ("g::startup_shape", 0xe0e5916e92986a79),
    ("g::exit_shape", 0x588ce5eae8257009),
    ("g::check_shape", 0x2c2d6ef8887eef14),
    ("g::pencil_shape", 0xc57a39ac6319a558),
    ("g::palette_shape", 0xa6a8ad790855f700),
    ("g::bar_shape", 0xec7fa711fe7d234d),
    ("g::grid_shape", 0xc37e4e889d8b4ea5),
    ("g::list_shape", 0x3f0c325952934103),
    ("g::monitor_shape", 0x6df42ced7fad13e1),
    ("g::refresh_shape", 0xdb506a22ab6044cb),
    ("g::info_shape", 0x229d1973f484bf61),
    ("g::circle_shape", 0xe2fb1eb41e9b4b41),
    ("g::drop_shape", 0x74512cdd0e7ea585),
    ("g::square_shape", 0x1c2b4f19536677c9),
    ("g::text_shape", 0x85630f96e1b57bf7),
    ("g::ring_shape", 0x5b5f06b86ecd4121),
    ("g::bars_shape", 0x4d232e87d5d134b5),
    ("g::globe_shape", 0xfbb2316421ba752d),
    ("g::clock_shape", 0x72f0bdcc29b40cca),
    ("g::download_shape", 0x38e8d93be5741d23),
    ("g::folder_shape", 0x2c051bc7ff6981f8),
    ("g::equals_shape", 0x29c598a53c136fdd),
    ("g::prompt_shape", 0xac55ea635c041ff7),
    ("g::window_shape", 0x8159c885e498550d),
    ("g::document_shape", 0x4164b24bbbbb691e),
    ("g::image_shape", 0x497f4b0382e0b275),
    ("g::archive_shape", 0x492146c4ad0f72ee),
    ("g::executable_shape", 0x102321aa93b8bb2f),
    ("g::copy_shape", 0xdf7411ebb03e6381),
    ("g::log_shape", 0x1d1bf1f2b95d4e75),
    ("g::keycap_shape", 0xc81ee2f59474d4c9),
    ("g::speaker_icon", 0x0f2c6b3339b3accd),
    ("g::wifi_icon", 0x3c9a5974536327b7),
    ("g::eye_icon", 0x49ca610f75b061a9),
    ("g::battery_icon", 0xda6b301e800c4509),
    ("g::search_shape", 0x9196938c0ba537b4),
    ("g::filter_shape", 0xcf46ca4f602b7a6f),
    ("g::more_shape", 0xc14bf68769b9a9d5),
    ("g::pin_shape", 0xa24129c3b7659c6f),
    ("g::cut_shape", 0x4dba4f74a83c6a3f),
    ("g::paste_shape", 0x1523bfb864c95d75),
    ("g::delete_shape", 0x21dd243e0e5c2231),
    ("g::cpu_shape", 0xfedbea119524f321),
    ("g::memory_shape", 0xfe145fa289003409),
    ("g::disk_shape", 0x90fff22605b82081),
    ("g::shield_shape", 0x85e055750aa5206d),
    ("g::minimize_shape", 0xb715ec4db60a5d49),
    ("g::maximize_shape", 0x60c2e185d0feacc1),
    ("g::restore_shape", 0x1f5d671a9c20b169),
    ("g::plus_shape", 0xd65c18313a6d9f7d),
    ("g::star_shape", 0x790b41684df99597),
    ("g::cloud_shape", 0xa3c6e16f06c07bb6),
    ("g::link_shape", 0xdcc688ae9bc14079),
    ("g::error_shape", 0x78721caf0f6e9ca5),
    ("g::pause_shape", 0xd31135c576222825),
    ("g::sort_up_outline_shape", 0x3b0b198e0b1b34b3),
    ("g::sort_down_outline_shape", 0xbbdf86f3cde276b5),
    ("bell_off(false)", 0x3696b3266e5d2d5c),
    ("net_badge(false)", 0xad398abd137af805),
    ("eye(false)", 0x49ca610f75b061a9),
    ("bell_off(true)", 0x24491005f96dd7a4),
    ("net_badge(true)", 0x68fe32d9df573cd5),
    ("eye(true)", 0x711ae6c2f499bed5),
    ("speaker(0,false)", 0x9fd22e00b374bf91),
    ("speaker(0,true)", 0x63c2a031198ddb2a),
    ("speaker(1,false)", 0xf08123c1eef84a39),
    ("speaker(1,true)", 0x63c2a031198ddb2a),
    ("speaker(2,false)", 0xa955077c9e1eb0bd),
    ("speaker(2,true)", 0x63c2a031198ddb2a),
    ("speaker(3,false)", 0x0f2c6b3339b3accd),
    ("speaker(3,true)", 0x63c2a031198ddb2a),
    ("wifi(0)", 0xebc4e38d4d85c425),
    ("wifi(1)", 0xa0a46f10b7defb21),
    ("wifi(2)", 0x261025d40f91c749),
    ("wifi(3)", 0x2fd652571c1c520b),
    ("wifi(4)", 0x3c9a5974536327b7),
    ("battery_fill(0,false)", 0xebc4e38d4d85c425),
    ("battery_fill(0,true)", 0xebc4e38d4d85c425),
    ("battery_fill(25,false)", 0x6eb809eef9ad4a85),
    ("battery_fill(25,true)", 0xaeeb48b53e8be95f),
    ("battery_fill(50,false)", 0xc95ffdb3ac696f65),
    ("battery_fill(50,true)", 0xef112c20f7b48e89),
    ("battery_fill(75,false)", 0x17fb845bb38db8e5),
    ("battery_fill(75,true)", 0x2299ffb43b8fae30),
    ("battery_fill(100,false)", 0xc49bc838302322a5),
    ("battery_fill(100,true)", 0xbc3e2a68a380e4e4),
    ("device(Speaker)", 0xa955077c9e1eb0bd),
    ("device(Headphones)", 0xc476fe9b54390989),
    ("device(Headset)", 0x131bbf4c58d5d94d),
    ("device(LineOut)", 0xf4067a30544869c9),
    ("device(Display)", 0x11eabb8a76d9c4a5),
    ("device(Digital)", 0x130da1221e1239b5),
    ("ChevronUp", 0xca00ce96811c83c3),
    ("ChevronDown", 0x4e31f1f31e45c6f3),
    ("ChevronLeft", 0x3782a2386bfbbca9),
    ("ChevronRight", 0x5984bddab4473641),
    ("Close", 0xb993a2968aeaba69),
    ("Check", 0x2c2d6ef8887eef14),
    ("Gear", 0x6acee6c4538ebe29),
    ("Info", 0x229d1973f484bf61),
    ("Refresh", 0xdb506a22ab6044cb),
    ("Folder", 0x2c051bc7ff6981f8),
    ("Document", 0x4164b24bbbbb691e),
    ("Image", 0x497f4b0382e0b275),
    ("Archive", 0x492146c4ad0f72ee),
    ("Executable", 0x102321aa93b8bb2f),
    ("Copy", 0xdf7411ebb03e6381),
    ("Globe", 0xfbb2316421ba752d),
    ("Clock", 0x72f0bdcc29b40cca),
    ("Download", 0x38e8d93be5741d23),
    ("Lock", 0x99da3beb03128435),
    ("Power", 0xa34415319d68bee7),
    ("Restart", 0x5a13cad417c4a062),
    ("Pencil", 0xc57a39ac6319a558),
    ("Eye", 0x49ca610f75b061a9),
    ("EyeOff", 0x711ae6c2f499bed5),
    ("Grid", 0xc37e4e889d8b4ea5),
    ("List", 0x3f0c325952934103),
    ("Monitor", 0x6df42ced7fad13e1),
    ("Window", 0x8159c885e498550d),
    ("Prompt", 0xac55ea635c041ff7),
    ("Search", 0x9196938c0ba537b4),
    ("Filter", 0xcf46ca4f602b7a6f),
    ("More", 0xc14bf68769b9a9d5),
    ("Pin", 0xa24129c3b7659c6f),
    ("Cut", 0x4dba4f74a83c6a3f),
    ("Paste", 0x1523bfb864c95d75),
    ("Delete", 0x21dd243e0e5c2231),
    ("SortUp", 0xca00ce96811c83c3),
    ("SortDown", 0x4e31f1f31e45c6f3),
    ("Expander", 0x5984bddab4473641),
    ("Cpu", 0xfedbea119524f321),
    ("Memory", 0xfe145fa289003409),
    ("Disk", 0x90fff22605b82081),
    ("Network", 0xd41fd356f9fbb161),
    ("Shield", 0x85e055750aa5206d),
    ("Minimize", 0xb715ec4db60a5d49),
    ("Maximize", 0x60c2e185d0feacc1),
    ("Restore", 0x1f5d671a9c20b169),
    ("Plus", 0xd65c18313a6d9f7d),
    ("Star", 0x790b41684df99597),
    ("Cloud", 0xa3c6e16f06c07bb6),
    ("Link", 0xdcc688ae9bc14079),
    ("Error", 0x78721caf0f6e9ca5),
    ("Pause", 0xd31135c576222825),
    ("SortUpOutline", 0x3b0b198e0b1b34b3),
    ("SortDownOutline", 0xbbdf86f3cde276b5),
];

#[test]
fn old_glyphs_rasterise_as_before() {
    let mut all = functions();
    all.extend(variants());
    let table: String = all.iter().map(|(n, h)| format!("    (\"{n}\", {h:#018x}),\n")).collect();
    assert_eq!(all.len(), PINS.len(), "table:\n{table}");
    for ((name, h), (pn, ph)) in all.iter().zip(PINS) {
        assert_eq!(name, pn);
        assert_eq!(h, ph, "{name} moved; table:\n{table}");
    }
}

/// The pixel range of a `px` square whose cells can hold ink between 1.5 and 14.5 grid units.
fn inked_range(px: i32) -> std::ops::Range<i32> {
    let k = 16.0 / px as f32;
    let lo = (1.5 / k).floor() as i32;
    let hi = (14.5 / k).ceil() as i32;
    lo..hi
}

#[test]
fn line_glyphs_keep_their_ink_inside_the_artwork_area() {
    for gl in Glyph::LINE {
        for px in [12, 16, 20, 24, 32] {
            let hits = glyph_hit_counts(px, &gl.shape());
            assert!(hits.iter().any(|h| *h > 0), "{gl:?} draws nothing at {px} px");
            let range = inked_range(px);
            for (i, h) in hits.iter().enumerate() {
                let (x, y) = (i as i32 % px, i as i32 / px);
                assert!(*h == 0 || (range.contains(&x) && range.contains(&y)), "{gl:?} inks pixel {x},{y} at {px} px");
            }
        }
    }
}

#[test]
fn no_two_line_glyphs_look_alike_at_16_px() {
    let drawn: Vec<(Glyph, Box<[u8]>)> =
        Glyph::LINE.iter().map(|gl| (*gl, glyph_hit_counts(16, &gl.shape()))).collect();
    for (i, (a, ha)) in drawn.iter().enumerate() {
        for (b, hb) in &drawn[i + 1..] {
            assert_ne!(ha, hb, "{a:?} and {b:?} are the same drawing");
        }
    }
}

#[test]
fn a_horizontal_stroke_is_one_and_a_quarter_units_thick() {
    // The plus's horizontal bar at 32 px (half a unit per pixel): one pixel column away from the vertical bar. Each sample row
    // is an eighth of a unit and counts four times in a pixel's hits.
    let hits = glyph_hit_counts(32, &Glyph::LinePlus.shape());
    let column = 9;
    let samples: u32 = (0..32).map(|y| u32::from(hits[(y * 32 + column) as usize])).sum();
    let thickness = samples as f32 / 4.0 * 0.125;
    assert!((thickness - 1.25).abs() <= 0.25, "{thickness}");
}

#[test]
fn the_line_set_is_listed_after_the_old_glyphs() {
    assert_eq!(Glyph::ALL.len(), OLD_VARIANTS.len() + Glyph::LINE.len());
    assert_eq!(&Glyph::ALL[..OLD_VARIANTS.len()], &OLD_VARIANTS[..]);
    assert_eq!(&Glyph::ALL[OLD_VARIANTS.len()..], &Glyph::LINE[..]);
}
