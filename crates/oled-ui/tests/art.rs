//! The colour art: extension families, composition bounds, palette, high contrast, the cache and pinned pixels.

use oled_ui::art::{compose, family_of_ext, Art, ArtCache, Family, CACHE_MAX};
use oled_ui::theme::HcColors;

const SIZES: [u32; 6] = [16, 20, 24, 32, 48, 64];

fn hc() -> HcColors {
    HcColors {
        window: (0, 0, 0),
        window_text: (255, 255, 0),
        highlight: (0, 255, 255),
        highlight_text: (0, 0, 0),
        gray_text: (0, 255, 0),
    }
}

fn rgb_of(p: u32) -> u32 {
    p & 0x00FF_FFFF
}

#[test]
fn every_listed_extension_maps_to_its_family() {
    let table: [(Family, &str); 9] = [
        (Family::Document, "doc docx docm dotx odt rtf"),
        (Family::Pdf, "pdf"),
        (Family::Sheet, "xls xlsx xlsm xlsb ods csv tsv"),
        (Family::Presentation, "ppt pptx pptm odp"),
        (Family::Image, "png jpg jpeg gif bmp webp heic heif tif tiff svg dng"),
        (Family::Audio, "mp3 m4a wav flac aac ogg opus wma aiff mid"),
        (Family::Video, "mp4 mkv mov avi wmv webm m4v mpg mpeg 3gp"),
        (Family::Archive, "zip 7z rar tar gz tgz bz2 xz cab iso"),
        (Family::Text, "txt md log ini cfg json xml yaml yml toml"),
    ];
    for (family, list) in table {
        for ext in list.split(' ') {
            assert_eq!(family_of_ext(ext), Some(family), "{ext}");
            assert_eq!(family_of_ext(&ext.to_uppercase()), Some(family), "{ext} upper");
        }
    }
}

#[test]
fn other_extensions_have_no_family() {
    for ext in ["lnk", "exe", "msi", "", "dll", "url", "bat"] {
        assert_eq!(family_of_ext(ext), None, "{ext:?}");
    }
    assert_eq!(family_of_ext("TXT"), Some(Family::Text));
    assert_eq!(family_of_ext("a.tar.gz"), Some(Family::Archive));
    assert_eq!(family_of_ext(".pdf"), Some(Family::Pdf));
}

#[test]
fn every_art_composes_at_every_size_inside_the_grid() {
    let all = Art::all();
    assert_eq!(all.len(), 29);
    for art in all {
        for px in SIZES {
            let b = compose(art, px, None);
            assert_eq!((b.width, b.height), (px, px));
            assert_eq!(b.pixels.len(), (px * px) as usize);
            assert!(b.has_visible_pixels(), "{art:?} at {px} is empty");
            // The art lives inside 0.5..15.5 units: the ring outside that is empty.
            let ring = (px as f32 * 0.5 / 16.0).floor() as usize;
            let n = px as usize;
            for y in 0..n {
                for x in 0..n {
                    if x < ring || y < ring || x >= n - ring || y >= n - ring {
                        assert_eq!(b.pixels[y * n + x] >> 24, 0, "{art:?} {px}: ({x},{y}) outside the grid");
                    }
                }
            }
        }
    }
}

#[test]
fn pixels_are_premultiplied_and_never_state_colours() {
    for art in Art::all() {
        for px in SIZES {
            for p in compose(art, px, None).pixels {
                let a = p >> 24;
                for c in [(p >> 16) & 255, (p >> 8) & 255, p & 255] {
                    assert!(c <= a, "{art:?} {px}: channel above alpha");
                }
                if a == 255 {
                    assert_ne!(rgb_of(p), 0xFF8C00, "{art:?} uses the warning colour");
                    assert_ne!(rgb_of(p), 0xFF453A, "{art:?} uses the danger colour");
                }
            }
        }
    }
}

#[test]
fn the_palette_is_a_s() {
    let b = compose(Art::Folder, 64, None);
    // Middle of the front plate and of the tab.
    assert_eq!(rgb_of(b.pixels[40 * 64 + 32]), 0xEDBD4E);
    assert_eq!(rgb_of(b.pixels[(2.9 * 4.0) as usize * 64 + 16]), 0xC8962E);
    let pdf = compose(Art::File(Family::Pdf), 64, None);
    assert_eq!(rgb_of(pdf.pixels[(8.0 * 4.0) as usize * 64 + 8]), 0xD9454F);
    assert_eq!(rgb_of(pdf.pixels[(3.0 * 4.0) as usize * 64 + 24]), 0xDADFE6);
}

#[test]
fn high_contrast_uses_only_the_two_system_colours() {
    let h = hc();
    for art in Art::all() {
        for px in SIZES {
            let b = compose(art, px, Some(&h));
            let mut seen = [false, false];
            for p in &b.pixels {
                // Window is black and window text yellow: every pixel lies on the line between them (blue 0,
                // red = green), and the solid ones are exactly one of the two.
                let (r, g, bl) = ((p >> 16) & 255, (p >> 8) & 255, p & 255);
                assert!(bl == 0 && r == g, "{art:?} {px}: {:06X} is not a system colour blend", rgb_of(*p));
                if p >> 24 == 255 {
                    match rgb_of(*p) {
                        0xFFFF00 => seen[0] = true,
                        0x000000 => seen[1] = true,
                        _ => {}
                    }
                }
            }
            assert!(seen[0], "{art:?} {px}: no window text pixel");
        }
    }
    // A page keeps its inset badge readable: both colours appear.
    let b = compose(Art::File(Family::Pdf), 32, Some(&h));
    assert!(b.pixels.iter().any(|p| rgb_of(*p) == 0 && p >> 24 == 255));
}

#[test]
fn the_cache_is_bounded_and_keyed_by_art_size_and_contrast() {
    let h = hc();
    let mut c = ArtCache::new();
    assert!(c.is_empty());
    let a = c.get(Art::Folder, 16, None).clone();
    let _ = c.get(Art::Folder, 16, None);
    assert_eq!(c.len(), 1);
    let _ = c.get(Art::Folder, 20, None);
    let hcb = c.get(Art::Folder, 16, Some(&h)).clone();
    let _ = c.get(Art::Home, 16, None);
    assert_eq!(c.len(), 4);
    assert_ne!(a, hcb);
    assert_eq!(*c.get(Art::Folder, 16, None), a);
    assert_eq!(*c.get(Art::Folder, 16, None), compose(Art::Folder, 16, None));
    for px in 8..8 + 2 * CACHE_MAX as u32 {
        let _ = c.get(Art::Folder, px, None);
        assert!(c.len() <= CACHE_MAX);
    }
    assert_eq!(c.len(), CACHE_MAX);
    c.clear();
    assert!(c.is_empty());
}

fn fnv(pixels: &[u32]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in pixels {
        for b in p.to_le_bytes() {
            h = (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

const PINNED: [u64; 29] = [
    0xfe13b6d6bfe5265d,
    0x0f17e6aa59023838,
    0x3cbd373731ea18a5,
    0x22f52f7c44b10044,
    0x032711fbdefedd89,
    0x9a29f19d31bdef1f,
    0xdd8d912687f32f76,
    0xa7c23d9ef4a9bec1,
    0xa78f330fff80b32d,
    0x0d79cd482229f949,
    0xbaeb087540738f65,
    0xd32064a02803fcfd,
    0x64ceb4421a1816a5,
    0x1a8fc1c7808ede7d,
    0x96d4941c2ed0f2f4,
    0x5088c9c9b2800a34,
    0x1cff2c89752671a3,
    0x103842b0620ed7fb,
    0xaf343eac7f0e81aa,
    0x1174b630cd921098,
    0x186a11d4177d089a,
    0x13cf3dbac5bc9262,
    0x4fb4516f2faa46b8,
    0xd679536b16fc5c94,
    0x4046e9817e0ed032,
    0x23440d281b52243d,
    0x842aeb862d83b055,
    0xb6ccbf260a74b825,
    0x398ffdd13e151155,
];

#[test]
fn every_art_at_16_px_is_pinned() {
    let all = Art::all();
    let got: Vec<u64> = all.iter().map(|a| fnv(&compose(*a, 16, None).pixels)).collect();
    if got.as_slice() != PINNED.as_slice() {
        let lines: Vec<String> = all.iter().zip(&got).map(|(a, g)| format!("    0x{g:016x}, // {a:?}")).collect();
        panic!("pinned hashes differ; now:\n{}", lines.join("\n"));
    }
}
