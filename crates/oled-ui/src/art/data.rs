//! The layers of every art: geometry on the 16 grid and the fixed palette.

use super::shapes::{layer, rr, rr_cut, Layer, Role, Shape};
use super::{Art, Family};

const WHITE: u32 = 0xFFFFFF;
const MW: f32 = 1.1;

const fn on_body(shape: Shape) -> Layer {
    layer(shape, WHITE, Role::MarkOnBody)
}

const fn on_inset(shape: Shape) -> Layer {
    layer(shape, WHITE, Role::MarkOnInset)
}

// ---- folders ----

fn folder(back: u32, front: u32, mark: &[Layer]) -> Vec<Layer> {
    const TAB: &[(f32, f32)] = &[(5.2, 2.75), (6.2, 2.75), (7.7, 4.25), (5.2, 4.25)];
    let b = |s| layer(s, back, Role::Body);
    let mut v = vec![
        b(rr(1.5, 2.75, 4.7, 3.0, 1.0)),
        b(Shape::Poly(TAB)),
        b(rr(1.5, 4.25, 13.0, 9.25, 1.0)),
        layer(rr(1.5, 5.25, 13.0, 8.25, 1.0), front, Role::Body),
    ];
    v.extend_from_slice(mark);
    v
}

const M_DESKTOP: &[Layer] = &[
    on_body(Shape::Line(&[(5.5, 8.25), (10.5, 8.25), (10.5, 11.25), (5.5, 11.25), (5.5, 8.25)], MW)),
    on_body(Shape::Line(&[(8.0, 11.25), (8.0, 12.25)], MW)),
];
const M_DOWNLOAD: &[Layer] = &[
    on_body(Shape::Line(&[(8.0, 7.5), (8.0, 11.5)], MW)),
    on_body(Shape::Line(&[(6.25, 9.75), (8.0, 11.5), (9.75, 9.75)], MW)),
];
const M_DOCUMENTS: &[Layer] = &[
    on_body(Shape::Line(&[(5.75, 8.25), (10.25, 8.25)], MW)),
    on_body(Shape::Line(&[(5.75, 10.0), (10.25, 10.0)], MW)),
    on_body(Shape::Line(&[(5.75, 11.75), (8.75, 11.75)], MW)),
];
const M_PICTURES: &[Layer] = &[
    on_body(Shape::Poly(&[(5.0, 12.0), (7.0, 9.5), (8.5, 11.0), (9.5, 10.0), (11.0, 12.0)])),
    on_body(Shape::Circle(9.75, 8.25, 0.8)),
];
const M_MUSIC: &[Layer] = &[
    on_body(Shape::Line(&[(7.0, 12.25), (7.0, 7.75), (10.0, 7.0), (10.0, 11.0)], MW)),
    on_body(Shape::Circle(6.4, 12.1, 0.9)),
    on_body(Shape::Circle(9.4, 11.1, 0.9)),
];
const M_VIDEOS: &[Layer] = &[on_body(Shape::Poly(&[(7.0, 8.0), (7.0, 12.0), (10.25, 10.0)]))];

// ---- places ----

fn home() -> Vec<Layer> {
    const BODY: &[(f32, f32)] = &[
        (2.0, 7.5),
        (8.0, 2.5),
        (14.0, 7.5),
        (14.0, 13.0),
        (13.71, 13.71),
        (13.0, 14.0),
        (3.0, 14.0),
        (2.29, 13.71),
        (2.0, 13.0),
    ];
    vec![
        layer(Shape::Poly(BODY), 0xC9D3DE, Role::Body),
        layer(Shape::Line(&[(1.5, 7.75), (8.0, 2.25), (14.5, 7.75)], 1.25), 0x8C98A6, Role::Body),
        layer(rr(6.5, 9.5, 3.0, 4.5, 0.5), 0x6B7684, Role::Inset),
    ]
}

fn this_pc() -> Vec<Layer> {
    vec![
        layer(rr(1.5, 2.5, 13.0, 9.0, 1.5), 0x7E8995, Role::Body),
        layer(rr(2.75, 3.75, 10.5, 6.5, 0.75), 0x2B78C2, Role::Inset),
        layer(rr(5.0, 12.5, 6.0, 1.5, 0.75), 0xAEB6C1, Role::Body),
    ]
}

fn recycle_bin() -> Vec<Layer> {
    const CAN: &[(f32, f32)] = &[
        (4.0, 4.75),
        (12.0, 4.75),
        (11.3, 13.35),
        (11.2, 13.8),
        (10.3, 14.25),
        (5.7, 14.25),
        (4.8, 13.8),
        (4.7, 13.35),
    ];
    vec![
        layer(Shape::Poly(CAN), 0x8C98A6, Role::Body),
        layer(rr(2.5, 3.0, 11.0, 2.0, 0.75), 0xB8C2CD, Role::Body),
        layer(rr(6.25, 1.75, 3.5, 1.5, 0.5), 0xB8C2CD, Role::Body),
        layer(Shape::Line(&[(6.5, 7.0), (6.5, 12.0)], 1.0), 0x5F6873, Role::MarkOnBody),
        layer(Shape::Line(&[(9.5, 7.0), (9.5, 12.0)], 1.0), 0x5F6873, Role::MarkOnBody),
    ]
}

// ---- drives ----

fn drive(system: bool) -> Vec<Layer> {
    let mut v = vec![
        layer(rr(1.5, 4.0, 13.0, 8.0, 1.75), 0x7E8995, Role::Body),
        layer(rr_cut(1.5, 4.0, 13.0, 8.0, 1.75, 9.0, 99.0), 0x5F6873, Role::Body),
    ];
    if system {
        v.push(layer(rr(3.5, 5.5, 3.0, 2.0, 0.5), 0xC9D3DE, Role::Inset));
    }
    v.push(layer(Shape::Circle(12.0, 10.5, 0.75), 0x7CE0A0, Role::Led));
    v
}

fn usb() -> Vec<Layer> {
    vec![
        layer(rr(5.0, 1.5, 6.0, 4.0, 0.75), 0xAEB6C1, Role::Body),
        layer(rr(6.5, 2.5, 1.0, 1.0, 0.0), 0x5F6873, Role::MarkOnBody),
        layer(rr(8.5, 2.5, 1.0, 1.0, 0.0), 0x5F6873, Role::MarkOnBody),
        layer(rr(3.5, 5.0, 9.0, 9.5, 1.75), 0x7E8995, Role::Body),
        layer(Shape::Circle(8.0, 11.5, 0.9), 0x7CE0A0, Role::Led),
    ]
}

fn net_drive() -> Vec<Layer> {
    vec![
        layer(rr(1.5, 2.5, 13.0, 7.0, 1.75), 0x7E8995, Role::Body),
        layer(rr_cut(1.5, 2.5, 13.0, 7.0, 1.75, 7.0, 99.0), 0x5F6873, Role::Body),
        layer(Shape::Line(&[(8.0, 9.5), (8.0, 12.0)], 1.25), 0xAEB6C1, Role::Body),
        layer(Shape::Line(&[(3.0, 13.5), (13.0, 13.5)], 1.25), 0xAEB6C1, Role::Body),
        layer(Shape::Circle(8.0, 13.5, 1.25), 0xC9D3DE, Role::Body),
    ]
}

// ---- files ----

fn page() -> Vec<Layer> {
    const PAGE: &[(f32, f32)] = &[
        (3.5, 1.5),
        (9.5, 1.5),
        (13.0, 5.0),
        (13.0, 14.0),
        (12.85, 14.35),
        (12.5, 14.5),
        (3.5, 14.5),
        (3.15, 14.35),
        (3.0, 14.0),
        (3.0, 2.0),
        (3.15, 1.65),
    ];
    const FOLD: &[(f32, f32)] = &[(9.5, 1.5), (9.5, 5.0), (13.0, 5.0)];
    vec![layer(Shape::Poly(PAGE), 0xDADFE6, Role::Body), layer(Shape::Poly(FOLD), 0xAEB6C1, Role::Fold)]
}

const M_TEXT: &[Layer] = &[
    on_inset(Shape::Line(&[(3.25, 9.75), (7.75, 9.75)], MW)),
    on_inset(Shape::Line(&[(3.25, 12.25), (6.25, 12.25)], MW)),
];
const M_PDF: &[Layer] = &[on_inset(Shape::Line(
    &[(3.5, 12.5), (4.9, 10.1), (5.75, 8.25), (6.67, 10.14), (8.0, 11.35), (5.79, 11.49), (3.5, 12.5)],
    MW,
))];
const M_SHEET: &[Layer] = &[
    on_inset(Shape::Line(&[(3.25, 9.75), (7.75, 9.75)], MW)),
    on_inset(Shape::Line(&[(3.25, 12.25), (7.75, 12.25)], MW)),
    on_inset(Shape::Line(&[(5.5, 8.75), (5.5, 13.25)], MW)),
];
const M_SLIDES: &[Layer] = &[
    on_inset(Shape::Line(&[(3.25, 9.0), (7.25, 9.0), (7.25, 11.75), (3.25, 11.75), (3.25, 9.0)], MW)),
    on_inset(Shape::Line(&[(5.25, 11.75), (5.25, 12.75)], MW)),
    on_inset(Shape::Line(&[(4.25, 12.75), (6.25, 12.75)], MW)),
];
const M_IMAGE: &[Layer] = &[
    on_inset(Shape::Poly(&[(2.75, 13.25), (4.75, 10.5), (6.0, 12.0), (6.9, 11.1), (8.5, 13.25)])),
    on_inset(Shape::Circle(7.0, 9.4, 0.75)),
];
const M_AUDIO: &[Layer] = &[
    on_inset(Shape::Line(&[(4.5, 13.0), (4.5, 9.25), (7.25, 8.5), (7.25, 12.0)], MW)),
    on_inset(Shape::Circle(4.0, 12.9, 0.8)),
    on_inset(Shape::Circle(6.75, 12.15, 0.8)),
];
const M_VIDEO: &[Layer] = &[on_inset(Shape::Poly(&[(4.25, 9.0), (4.25, 13.0), (7.5, 11.0)]))];
const M_ZIP: &[Layer] = &[
    on_inset(Shape::Poly(&[(4.8, 8.0), (6.2, 8.0), (6.2, 9.25), (4.8, 9.25)])),
    on_inset(Shape::Poly(&[(4.8, 10.25), (6.2, 10.25), (6.2, 11.25), (4.8, 11.25)])),
    on_inset(Shape::Poly(&[(4.8, 12.25), (6.2, 12.25), (6.2, 13.5), (4.8, 13.5)])),
];

fn file(family: Family) -> Vec<Layer> {
    let (badge, mark) = match family {
        Family::Document => (0x3D7BE8, M_TEXT),
        Family::Pdf => (0xD9454F, M_PDF),
        Family::Sheet => (0x2E9D5C, M_SHEET),
        Family::Presentation => (0xC4612F, M_SLIDES),
        Family::Image => (0x1E9FBF, M_IMAGE),
        Family::Audio => (0x9B5BE0, M_AUDIO),
        Family::Video => (0xC9478F, M_VIDEO),
        Family::Archive => (0xA67C52, M_ZIP),
        Family::Text => (0x7D8794, M_TEXT),
    };
    let mut v = page();
    v.push(layer(rr(1.5, 7.5, 8.0, 7.0, 1.25), badge, Role::Inset));
    v.extend_from_slice(mark);
    v
}

// ---- programs and process tiles ----

fn program() -> Vec<Layer> {
    vec![
        layer(rr(1.5, 2.5, 13.0, 11.0, 1.75), 0x56657A, Role::Body),
        layer(rr_cut(1.5, 2.5, 13.0, 11.0, 1.75, -1.0, 5.5), 0x8FA2BC, Role::Fold),
        on_body(Shape::Line(&[(5.0, 8.25), (7.0, 10.0), (5.0, 11.75)], MW)),
        on_body(Shape::Line(&[(8.5, 11.75), (11.0, 11.75)], MW)),
    ]
}

const TW: f32 = 1.35;

fn tile(mark: &[Layer]) -> Vec<Layer> {
    let mut v = vec![layer(rr(0.5, 0.5, 15.0, 15.0, 4.0), 0x39404A, Role::Body)];
    v.extend_from_slice(mark);
    v
}

const M_WIN: &[Layer] = &[
    on_body(Shape::Line(&[(3.5, 4.0), (12.5, 4.0), (12.5, 12.0), (3.5, 12.0), (3.5, 4.0)], TW)),
    on_body(Shape::Line(&[(3.5, 6.25), (12.5, 6.25)], TW)),
];
const M_SVC: &[Layer] = &[
    on_body(Shape::Line(&[(8.0, 3.5), (12.5, 5.5), (8.0, 7.5), (3.5, 5.5), (8.0, 3.5)], TW)),
    on_body(Shape::Line(&[(3.5, 8.25), (8.0, 10.25), (12.5, 8.25)], TW)),
    on_body(Shape::Line(&[(3.5, 10.75), (8.0, 12.75), (12.5, 10.75)], TW)),
];
const M_HW: &[Layer] = &[
    on_body(Shape::Line(&[(5.0, 5.0), (11.0, 5.0), (11.0, 11.0), (5.0, 11.0), (5.0, 5.0)], TW)),
    on_body(Shape::Line(&[(6.75, 3.0), (6.75, 5.0)], TW)),
    on_body(Shape::Line(&[(9.25, 3.0), (9.25, 5.0)], TW)),
    on_body(Shape::Line(&[(6.75, 11.0), (6.75, 13.0)], TW)),
    on_body(Shape::Line(&[(9.25, 11.0), (9.25, 13.0)], TW)),
    on_body(Shape::Line(&[(3.0, 6.75), (5.0, 6.75)], TW)),
    on_body(Shape::Line(&[(3.0, 9.25), (5.0, 9.25)], TW)),
    on_body(Shape::Line(&[(11.0, 6.75), (13.0, 6.75)], TW)),
    on_body(Shape::Line(&[(11.0, 9.25), (13.0, 9.25)], TW)),
];

/// The layers of `art`, back to front.
pub fn layers(art: Art) -> Vec<Layer> {
    match art {
        Art::Folder => folder(0xC8962E, 0xEDBD4E, &[]),
        Art::Desktop => folder(0x1C8C9C, 0x2BB3C6, M_DESKTOP),
        Art::Downloads => folder(0x24894F, 0x33B26A, M_DOWNLOAD),
        Art::Documents => folder(0x2F62C4, 0x4C86EA, M_DOCUMENTS),
        Art::Pictures => folder(0x1F7FB8, 0x3AA6E0, M_PICTURES),
        Art::Music => folder(0xB23F62, 0xDB5C82, M_MUSIC),
        Art::Videos => folder(0x6247C9, 0x8566EC, M_VIDEOS),
        Art::Home => home(),
        Art::ThisPc => this_pc(),
        Art::DriveSystem => drive(true),
        Art::DriveFixed => drive(false),
        Art::DriveRemovable => usb(),
        Art::DriveNetwork => net_drive(),
        Art::RecycleBin => recycle_bin(),
        Art::File(f) => file(f),
        Art::FileGeneric => page(),
        Art::Program => program(),
        Art::ProcWindows => tile(M_WIN),
        Art::ProcService => tile(M_SVC),
        Art::ProcHardware => tile(M_HW),
        Art::ProcPending => tile(&[]),
    }
}
