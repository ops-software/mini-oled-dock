//! The art of folders, drives, places and file families (spec 4.3, 4.5): which piece every kind of item draws, from
//! pure functions over made-up paths. No window, no file system.

use files_engine::drives::{DriveInfo, DriveKind};
use files_engine::icons::{
    art_at, art_index, drive_art, file_art, location_art, place_art, wants_class_icon, ArtBook, ArtKey, ART_COUNT,
};
use files_engine::knownfolders::{KnownFolders, KnownName};
use files_engine::listing::WidePath;
use oled_trust::frame::files::Location;
use oled_ui::art::{Art, Family};
use oled_ui::theme::HcColors;

fn wp(s: &str) -> WidePath {
    WidePath::parse(s).expect("a made-up path parses")
}

/// Every extension of the families, as the spec lists them.
const FAMILIES: [(Family, &[&str]); 9] = [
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

#[test]
fn every_family_extension_draws_its_art_and_asks_for_no_class_icon() {
    for (family, exts) in FAMILIES {
        for ext in exts {
            for e in [ext.to_string(), ext.to_uppercase()] {
                assert_eq!(file_art(e.as_bytes()), Art::File(family), "{e}");
                assert!(!wants_class_icon(e.as_bytes()), "{e}: the art is its icon");
            }
        }
    }
}

#[test]
fn programs_and_other_kinds() {
    for ext in ["exe", "scr", "EXE"] {
        assert_eq!(file_art(ext.as_bytes()), Art::Program, "{ext}");
        assert!(!wants_class_icon(ext.as_bytes()), "{ext}: its own icon, else the program art");
    }
    for ext in ["lnk", "url", "msi", "bat", "cmd", "ps1", "vbs", "ico", "cur", "ani", "bin", "dll"] {
        assert_eq!(file_art(ext.as_bytes()), Art::FileGeneric, "{ext}: the generic page until Windows' icon");
        assert!(wants_class_icon(ext.as_bytes()), "{ext}");
    }
    assert_eq!(file_art(b""), Art::FileGeneric, "no extension: the generic page");
    assert!(!wants_class_icon(b""), "no extension: never the class icon, which can be a folder's");
    assert_eq!(file_art(&[0xFF, 0xFE]), Art::FileGeneric, "an extension that is not Unicode");
}

#[test]
fn drives_by_kind_and_the_system_drive() {
    assert_eq!(drive_art(DriveKind::Fixed, b'C', Some(b'C')), Art::DriveSystem);
    assert_eq!(drive_art(DriveKind::Fixed, b'c', Some(b'C')), Art::DriveSystem, "any case");
    assert_eq!(drive_art(DriveKind::Fixed, b'D', Some(b'C')), Art::DriveFixed);
    assert_eq!(drive_art(DriveKind::Removable, b'E', Some(b'C')), Art::DriveRemovable);
    assert_eq!(drive_art(DriveKind::Network, b'Z', Some(b'C')), Art::DriveNetwork);
    for k in [DriveKind::Optical, DriveKind::Ram, DriveKind::Unknown] {
        assert_eq!(drive_art(k, b'F', Some(b'C')), Art::DriveFixed, "{k:?}: any other local kind");
    }
    assert_eq!(drive_art(DriveKind::Fixed, b'C', None), Art::DriveFixed, "the system drive unknown");
}

fn known() -> KnownFolders {
    KnownFolders::new(
        vec![
            (KnownName::Downloads, wp(r"C:\Users\made-up\Downloads")),
            (KnownName::Pictures, wp(r"D:\made-up\Pictures")),
            (KnownName::Profile, wp(r"C:\Users\made-up")),
        ],
        Some(b'C'),
    )
}

fn drives() -> Vec<DriveInfo> {
    let d = |letter, kind| DriveInfo { letter, label: None, kind, free: None, total: None, ready: true };
    vec![d(b'C', DriveKind::Fixed), d(b'E', DriveKind::Removable), d(b'Z', DriveKind::Network)]
}

#[test]
fn places_by_path_never_by_name() {
    let (k, d) = (known(), drives());
    let art = |p: &str| place_art(&wp(p), &k, &d);
    assert_eq!(art(r"C:\Users\made-up\Downloads"), Art::Downloads);
    assert_eq!(art(r"c:\users\MADE-UP\downloads"), Art::Downloads, "the same path in another case");
    assert_eq!(art(r"D:\made-up\Pictures"), Art::Pictures, "a known folder moved to another drive");
    assert_eq!(art(r"D:\made-up\Downloads"), Art::Folder, "a folder named Downloads elsewhere is a plain folder");
    assert_eq!(art(r"C:\Users\made-up\Pictures"), Art::Folder, "the default place of a moved known folder");
    assert_eq!(art(r"C:\Users\made-up"), Art::Folder, "the profile draws the folder");
    assert_eq!(art(r"C:\"), Art::DriveSystem);
    assert_eq!(art(r"E:\"), Art::DriveRemovable);
    assert_eq!(art(r"Z:\"), Art::DriveNetwork);
    assert_eq!(art(r"Q:\"), Art::DriveFixed, "a drive the scan has not reported");
    assert_eq!(art(r"\\made-up-server\share"), Art::DriveNetwork, "a share's root");
    assert_eq!(art(r"\\made-up-server\share\Downloads"), Art::Folder);
}

#[test]
fn locations() {
    let (k, d) = (known(), drives());
    assert_eq!(location_art(&Location::Home, &k, &d), Art::Home);
    assert_eq!(location_art(&Location::Options, &k, &d), Art::Program);
    let search = Location::Search { root: wp(r"C:\Users\made-up\Downloads"), query: "x".into() };
    assert_eq!(location_art(&search, &k, &d), Art::Downloads, "a search draws its root's art");
    assert_eq!(location_art(&Location::Fs(wp(r"E:\")), &k, &d), Art::DriveRemovable);
}

#[test]
fn art_indices_are_dense() {
    for i in 0..ART_COUNT {
        let a = art_at(i).expect("every index names an art");
        assert_eq!(art_index(a), i);
    }
    assert_eq!(art_at(ART_COUNT), None);
    assert_eq!(Art::all().len(), ART_COUNT, "every art has an index");
}

#[test]
fn the_book_composes_once_per_size_and_follows_high_contrast() {
    let book = ArtBook::new(ArtKey { small: 24, large: 48, hc: None });
    assert!(book.is_empty());
    let a = book.shared(Art::Folder, 24);
    let b = book.shared(Art::Folder, 24);
    assert!(std::rc::Rc::ptr_eq(&a, &b), "composed once, shared after");
    assert_eq!((a.width, a.height), (24, 24));
    assert_eq!(book.image(Art::Folder, 48).map(|b| b.width), Some(48));
    assert!(book.image(Art::Folder, 30).is_none(), "a size the book does not keep");
    assert_eq!(book.shared(Art::Folder, 30).width, 30, "composed for the caller alone");
    assert_eq!(book.len(), 2);
    let hc = HcColors {
        window: (0, 0, 0),
        window_text: (255, 255, 255),
        highlight: (26, 235, 255),
        highlight_text: (0, 0, 0),
        gray_text: (63, 242, 63),
    };
    let dark = ArtBook::new(ArtKey { small: 16, large: 32, hc: Some(hc) });
    let px = &dark.small(Art::Downloads).pixels;
    // Only the two system colours, and their blends where an edge falls inside a pixel: no hue.
    let grey = |p: u32| (p >> 16) & 255 == p & 255 && (p >> 8) & 255 == p & 255;
    assert!(px.iter().filter(|p| **p >> 24 == 255).all(|p| grey(*p)), "a hue under high contrast");
    assert!(px.contains(&0xFFFF_FFFF), "the body in the window text colour");
}
