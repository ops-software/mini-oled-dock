//! Colour art (direction A): folders, known folders, places, drives, file families and process tiles.
//!
//! Every art is an ordered list of flat layers on a 16-unit grid (see `data`), composed once per (art, device px, high
//! contrast on or off) into a premultiplied square `IconBitmap` with 4x4 supersampling and drawn with `PaintCx::image`.
//! The art never depends on the accent. Hidden and cut items are drawn by the caller at image opacity 128.

mod data;
mod shapes;

use crate::gfx::image::IconBitmap;
use crate::theme::HcColors;
use shapes::Role;

/// The family of a file, by extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    Document,
    Pdf,
    Sheet,
    Presentation,
    Image,
    Audio,
    Video,
    Archive,
    Text,
}

impl Family {
    /// Every family.
    pub const ALL: [Family; 9] = [
        Family::Document,
        Family::Pdf,
        Family::Sheet,
        Family::Presentation,
        Family::Image,
        Family::Audio,
        Family::Video,
        Family::Archive,
        Family::Text,
    ];
}

/// One piece of colour art.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Art {
    Folder,
    Desktop,
    Downloads,
    Documents,
    Pictures,
    Music,
    Videos,
    Home,
    ThisPc,
    DriveSystem,
    DriveFixed,
    DriveRemovable,
    DriveNetwork,
    RecycleBin,
    File(Family),
    FileGeneric,
    Program,
    ProcWindows,
    ProcService,
    ProcHardware,
    ProcPending,
}

impl Art {
    /// Every art (each file family once).
    pub fn all() -> Vec<Art> {
        let mut v = vec![
            Art::Folder,
            Art::Desktop,
            Art::Downloads,
            Art::Documents,
            Art::Pictures,
            Art::Music,
            Art::Videos,
            Art::Home,
            Art::ThisPc,
            Art::DriveSystem,
            Art::DriveFixed,
            Art::DriveRemovable,
            Art::DriveNetwork,
            Art::RecycleBin,
        ];
        v.extend(Family::ALL.iter().map(|f| Art::File(*f)));
        v.extend([
            Art::FileGeneric,
            Art::Program,
            Art::ProcWindows,
            Art::ProcService,
            Art::ProcHardware,
            Art::ProcPending,
        ]);
        v
    }
}

const EXTENSIONS: [(Family, &[&str]); 9] = [
    (Family::Document, &["doc", "docx", "docm", "dotx", "odt", "rtf"]),
    (Family::Pdf, &["pdf"]),
    (Family::Sheet, &["xls", "xlsx", "xlsm", "xlsb", "ods", "csv", "tsv"]),
    (Family::Presentation, &["ppt", "pptx", "pptm", "odp"]),
    (Family::Image, &["png", "jpg", "jpeg", "gif", "bmp", "webp", "heic", "heif", "tif", "tiff", "svg", "dng"]),
    (Family::Audio, &["mp3", "m4a", "wav", "flac", "aac", "ogg", "opus", "wma", "aiff", "mid"]),
    (Family::Video, &["mp4", "mkv", "mov", "avi", "wmv", "webm", "m4v", "mpg", "mpeg", "3gp"]),
    (Family::Archive, &["zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz", "cab", "iso"]),
    (Family::Text, &["txt", "md", "log", "ini", "cfg", "json", "xml", "yaml", "yml", "toml"]),
];

/// The family of an extension (the text after the last dot of a file name, with or without the dot itself), case
/// insensitive; `None` for anything the art does not cover.
pub fn family_of_ext(ext: &str) -> Option<Family> {
    let e = ext.rsplit('.').next().unwrap_or(ext);
    EXTENSIONS.iter().find(|(_, list)| list.iter().any(|x| x.eq_ignore_ascii_case(e))).map(|(f, _)| *f)
}

const SS: usize = 4;

fn rgb_of(c: u32) -> [u32; 3] {
    [(c >> 16) & 255, (c >> 8) & 255, c & 255]
}

fn tuple(c: (u32, u32, u32)) -> u32 {
    ((c.0 & 255) << 16) | ((c.1 & 255) << 8) | (c.2 & 255)
}

/// Composes `art` into a square premultiplied bitmap of `device_px` px. With `hc` the roles collapse to the two
/// system colours.
pub fn compose(art: Art, device_px: u32, hc: Option<&HcColors>) -> IconBitmap {
    let n = device_px as usize;
    let mut out = IconBitmap::new(device_px, device_px);
    if n == 0 {
        return out;
    }
    let layers: Vec<(shapes::Shape, u32)> = data::layers(art)
        .into_iter()
        .map(|l| {
            let rgb = match hc {
                None => l.rgb,
                Some(h) => match l.role {
                    Role::Body | Role::MarkOnInset => tuple(h.window_text),
                    Role::Fold | Role::Inset | Role::MarkOnBody | Role::Led => tuple(h.window),
                },
            };
            (l.shape, rgb)
        })
        .collect();
    let unit = 16.0 / n as f32;
    let step = unit / SS as f32;
    for y in 0..n {
        for x in 0..n {
            let (mut hits, mut sum) = (0u32, [0u32; 3]);
            for sy in 0..SS {
                for sx in 0..SS {
                    let (px, py) =
                        (x as f32 * unit + (sx as f32 + 0.5) * step, y as f32 * unit + (sy as f32 + 0.5) * step);
                    if let Some((_, rgb)) = layers.iter().rev().find(|(s, _)| s.hit(px, py)) {
                        hits += 1;
                        let c = rgb_of(*rgb);
                        sum.iter_mut().zip(c).for_each(|(s, c)| *s += c);
                    }
                }
            }
            if hits == 0 {
                continue;
            }
            let all = (SS * SS) as u32;
            let a = (hits * 255 + all / 2) / all;
            let ch = |s: u32| ((s + all / 2) / all).min(a);
            out.pixels[y * n + x] = (a << 24) | (ch(sum[0]) << 16) | (ch(sum[1]) << 8) | ch(sum[2]);
        }
    }
    out
}

/// The most entries the cache keeps.
pub const CACHE_MAX: usize = 64;

/// A bounded cache of composed art, keyed by (art, device px, high contrast on or off). It does not depend on the
/// accent; call `clear` when the DPI or the high-contrast state changes.
#[derive(Default)]
pub struct ArtCache {
    entries: Vec<((Art, u32, bool), IconBitmap)>,
}

impl ArtCache {
    /// An empty cache.
    pub fn new() -> ArtCache {
        ArtCache::default()
    }

    /// The composed art, composing it on a miss (the oldest entry goes when the cache is full).
    pub fn get(&mut self, art: Art, device_px: u32, hc: Option<&HcColors>) -> &IconBitmap {
        let key = (art, device_px, hc.is_some());
        let i = match self.entries.iter().position(|(k, _)| *k == key) {
            Some(i) => i,
            None => {
                if self.entries.len() >= CACHE_MAX {
                    self.entries.remove(0);
                }
                self.entries.push((key, compose(art, device_px, hc)));
                self.entries.len() - 1
            }
        };
        &self.entries[i].1
    }

    /// Entries held.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Drops everything (DPI or high-contrast change).
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}
