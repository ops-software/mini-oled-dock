//! The column header of the virtual table (K2a.5, menu K2a.6): cell geometry, painting and the header menu's items.

use super::paint::{paint_plate, PlateState};
use crate::command::CommandId;
use crate::cx::{MenuItem, PaintCx};
use crate::geom::{RectP, Scale};
use crate::glyph::Glyph;
use crate::model::{Align, ColId, Column, SortDir, TableLook};
use crate::node::{NodeId, WidgetId};
use crate::strings::{k, UiLang};
use crate::text::Trim;
use crate::theme::{Ink, TypeRole};

/// A header cell's node slot is this plus the column's index in the columns Vec.
pub(crate) const CELL_SLOT: u32 = 0x4000_0000;
/// A column's resize handle's node slot is this plus the column's index.
pub(crate) const HANDLE_SLOT: u32 = 0x6000_0000;

/// Header menu items: the kit command numbers.
pub(crate) const CMD_SORT_ASC: u16 = 1;
pub(crate) const CMD_SORT_DESC: u16 = 2;
pub(crate) const CMD_HIDE: u16 = 3;
pub(crate) const CMD_LEFT: u16 = 4;
pub(crate) const CMD_RIGHT: u16 = 5;
/// The Columns submenu's items are this plus the column's index.
pub(crate) const CMD_COLUMN_BASE: u16 = 16;

/// A visible column's header cell.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HeaderCell {
    /// The column's index in the columns Vec.
    pub col: usize,
    pub rect: RectP,
    /// The resize zone: COL_RESIZE_HIT wide, centred on the cell's right edge.
    pub handle: RectP,
}

/// The cells of the visible columns laid left to right from `area.l`; `widths` are the columns' physical widths (0 for a
/// hidden one).
pub(crate) fn cells(widths: &[i32], area: RectP, hit: i32) -> Vec<HeaderCell> {
    let mut x = area.l;
    let mut out = Vec::new();
    for (col, w) in widths.iter().enumerate() {
        if *w <= 0 {
            continue;
        }
        let rect = RectP { l: x, t: area.t, r: x + w, b: area.b };
        let handle = RectP { l: rect.r - hit / 2, t: area.t, r: rect.r + hit / 2, b: area.b };
        out.push(HeaderCell { col, rect, handle });
        x += w;
    }
    out
}

pub(crate) fn cell_id(owner: WidgetId, col: usize) -> NodeId {
    NodeId::new(owner, CELL_SLOT + col as u32)
}

pub(crate) fn handle_id(owner: WidgetId, col: usize) -> NodeId {
    NodeId::new(owner, HANDLE_SLOT + col as u32)
}

/// What a header node's slot is: Some(Ok(col)) a cell, Some(Err(col)) a resize handle.
pub(crate) fn slot_col(slot: u32) -> Option<Result<usize, usize>> {
    if (HANDLE_SLOT..HANDLE_SLOT + 0x1000_0000).contains(&slot) {
        Some(Err((slot - HANDLE_SLOT) as usize))
    } else if (CELL_SLOT..CELL_SLOT + 0x1000_0000).contains(&slot) {
        Some(Ok((slot - CELL_SLOT) as usize))
    } else {
        None
    }
}

/// Paints the header: a plate per hot or pressed cell, the titles, the sort chevron, the column separators while the
/// header is hovered, and the line under it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint(
    cx: &mut PaintCx,
    owner: WidgetId,
    cells: &[HeaderCell],
    columns: &[Column],
    header: RectP,
    focus_col: Option<usize>,
    look: TableLook,
    legends: &[(ColId, Ink)],
    first_label: Option<i32>,
) {
    if look == TableLook::A {
        paint_a(cx, owner, cells, columns, header, focus_col, legends, first_label);
        return;
    }
    let scale: Scale = cx.scale();
    let radius = cx.px(cx.tokens().radius.s);
    let c = cx.tokens().color.clone();
    let hovered = cells.iter().any(|h| cx.hot(cell_id(owner, h.col)) || cx.hot(handle_id(owner, h.col)));
    for h in cells {
        let col = &columns[h.col];
        let id = cell_id(owner, h.col);
        let (pressed, hot) = (cx.pressed(id), cx.hot(id));
        if pressed {
            cx.fill(h.rect, radius, c.fill_press);
        } else if hot {
            cx.fill(h.rect, radius, c.fill_hover);
        }
        // Under high contrast the hover and press plates are the highlight colour: its text is the highlight text.
        let ink = if cx.tokens().high_contrast && (pressed || hot) { c.fg_hot } else { c.fg_secondary };
        let pad = cx.px(12);
        let sorted = col.sort.is_some();
        let chev = scale.px(8);
        let gap = scale.px(4);
        let reserve = if sorted { chev + gap } else { 0 };
        let text_r =
            RectP { l: h.rect.l + pad, t: h.rect.t, r: (h.rect.r - pad - reserve).max(h.rect.l + pad), b: h.rect.b };
        let drawn = cx.text_in(&col.title, TypeRole::Caption, text_r, Align::Start, Trim::End, ink);
        if let Some(dir) = col.sort {
            let x = (text_r.l + drawn + gap).min(h.rect.r - pad - chev);
            let g = RectP::wh(x, h.rect.t + (h.rect.h() - chev) / 2, chev, chev);
            cx.glyph(g, if dir == SortDir::Asc { Glyph::LineChevronUp } else { Glyph::LineChevronDown }, ink);
        }
        if focus_col == Some(h.col) && cx.focused(id) {
            cx.focus_ring(h.rect, radius, true);
        }
    }
    if hovered {
        let inset = cx.px(6);
        for h in cells.iter().filter(|h| h.rect.r < header.r) {
            cx.vline(h.rect.r - 1, header.t + inset, header.b - inset, c.separator);
        }
    }
    cx.hline(header.l, header.r, header.b - 1, c.separator);
}

/// The direction the first click on a column sorts: the sorted column flips, another starts at its first direction.
pub(crate) fn click_dir(col: &Column) -> SortDir {
    match col.sort {
        Some(SortDir::Asc) => SortDir::Desc,
        Some(SortDir::Desc) => SortDir::Asc,
        None => col.first_sort,
    }
}

/// The chevron of a sort direction (up ascending).
fn dir_glyph(dir: SortDir) -> Glyph {
    if dir == SortDir::Asc {
        Glyph::LineChevronUp
    } else {
        Glyph::LineChevronDown
    }
}

/// One header label at `weight` (None: the role's), starting at `x`, centred in `h.rect`'s height; returns its width.
fn label(cx: &mut PaintCx, s: &str, weight: Option<u16>, x: i32, max_w: i32, h: RectP, ink: Ink) -> i32 {
    let (scale, ts) = (cx.scale(), cx.tokens().text_scale);
    let font = cx.res.text.font(TypeRole::Caption, weight, scale, ts);
    let opts = crate::text::LayoutOpts { max_width: Some(max_w.max(0)), trim: Trim::End, wrap: false };
    let l = cx.res.text.layout(s, font, &opts);
    cx.text(&l, crate::geom::PointP { x, y: h.t + (h.h() - l.height) / 2 }, ink);
    l.width
}

/// The label's width as it would be drawn (at `weight`), trimmed to `max_w`.
fn label_w(cx: &mut PaintCx, s: &str, weight: Option<u16>, max_w: i32) -> i32 {
    let (scale, ts) = (cx.scale(), cx.tokens().text_scale);
    let font = cx.res.text.font(TypeRole::Caption, weight, scale, ts);
    cx.res.text.width(s, font).min(max_w.max(0))
}

/// The header in the A look: no plate at rest; a hovered cell has the hover plate with its rim and a ghost chevron
/// that points the way the first click sorts; a pressed one the press plate and the label in Ink 1; the sorted one
/// its label in Ink 1 at weight 600 and its chevron in Ink 1. Numbers are right-aligned; a column with a legend has
/// its 7 x 7 square before the label. `first_label`: the x where the first cell's label starts (a file list lines it up
/// with the names), when it lies inside that cell.
#[allow(clippy::too_many_arguments)]
fn paint_a(
    cx: &mut PaintCx,
    owner: WidgetId,
    cells: &[HeaderCell],
    columns: &[Column],
    header: RectP,
    focus_col: Option<usize>,
    legends: &[(ColId, Ink)],
    first_label: Option<i32>,
) {
    let s: Scale = cx.scale();
    let radius = cx.px(cx.tokens().radius.s);
    let c = cx.tokens().color.clone();
    for h in cells {
        let col = &columns[h.col];
        let id = cell_id(owner, h.col);
        let (pressed, hot) = (cx.pressed(id), cx.hot(id));
        let t = cx.hover_t(id);
        let plate = h.rect.inset(0, s.px(2));
        let state = if pressed {
            PlateState::Pressed
        } else if hot || t > 0.0 {
            PlateState::Hover(t.max(if hot { 1.0 } else { 0.0 }))
        } else {
            PlateState::Rest
        };
        paint_plate(cx, plate, radius, state);
        let hc_hot = cx.tokens().high_contrast && (pressed || hot);
        let sorted = col.sort;
        let (ink, weight) = if hc_hot {
            (c.fg_hot, None)
        } else if sorted.is_some() {
            (c.fg_primary, Some(600))
        } else if pressed {
            (c.fg_primary, None)
        } else {
            (c.fg_secondary, None)
        };
        let pad = s.px(12);
        let lead = first_label.filter(|_| cells.first().is_some_and(|f| f.col == h.col));
        let inner_l = lead.map_or(h.rect.l + pad, |x| x.clamp(h.rect.l + pad, (h.rect.r - pad).max(h.rect.l + pad)));
        let inner_r = h.rect.r - pad;
        let chev = s.px(12);
        let gap = s.px(6);
        let hc = cx.tokens().high_contrast;
        let legend = legends.iter().find(|(id, _)| *id == col.id).map(|(_, ink)| if hc { c.fg_primary } else { *ink });
        let sq = s.px(7);
        let lead = if legend.is_some() { sq + gap } else { 0 };
        // The chevron: the sorted one always; the ghost one while the pointer is on the cell.
        let (dir, chev_ink) = match sorted {
            Some(d) => (Some(d), if hc_hot { c.fg_hot } else { c.fg_primary }),
            None if hot && !pressed => (Some(click_dir(col)), c.fg_tertiary),
            None => (None, c.fg_tertiary),
        };
        let right = col.align == Align::End;
        let room = (inner_r - inner_l - lead).max(0);
        let w = label_w(cx, &col.title, weight, room - if sorted.is_some() { chev + gap } else { 0 });
        let block = lead + w + if dir.is_some() { gap + chev } else { 0 };
        let mut x = if right { (inner_r - block).max(inner_l) } else { inner_l };
        let ys = h.rect.t + (h.rect.h() - sq) / 2;
        if let Some(ink) = legend {
            cx.fill(RectP::wh(x, ys, sq, sq), s.px(2), ink);
            x += lead;
        }
        let drawn = label(cx, &col.title, weight, x, room - if sorted.is_some() { chev + gap } else { 0 }, h.rect, ink);
        if let Some(d) = dir {
            let gx = x + drawn + gap;
            // The ghost never covers the next cell: it needs the room.
            if gx + chev <= h.rect.r - s.px(4) {
                let g = RectP::wh(gx, h.rect.t + (h.rect.h() - chev) / 2, chev, chev);
                cx.glyph(g, dir_glyph(d), chev_ink);
            }
        }
        if focus_col == Some(h.col) && cx.focused(id) {
            cx.focus_ring(h.rect, radius, true);
        }
    }
    cx.hline(header.l, header.r, header.b - 1, c.separator);
}

/// The header menu of column `col` (an index in `columns`): sort, hide, move, and the Columns submenu.
pub(crate) fn menu_items(owner: WidgetId, columns: &[Column], col: usize, lang: UiLang) -> Vec<MenuItem> {
    let visible: Vec<usize> = (0..columns.len()).filter(|&i| columns[i].visible).collect();
    let pos = visible.iter().position(|&i| i == col);
    let id = |n: u16| CommandId::kit(owner, n);
    let item = |n: u16, label: crate::node::Text, enabled: bool, checked: Option<bool>| MenuItem::Custom {
        id: id(n),
        label,
        glyph: None,
        chord: None,
        enabled,
        checked,
        note: None,
        danger: false,
    };
    let can_hide = columns[col].hideable && visible.len() > 1;
    let mut columns_menu = Vec::new();
    for (i, c) in columns.iter().enumerate().filter(|(_, c)| c.hideable) {
        let last = c.visible && visible.len() <= 1;
        columns_menu.push(item(CMD_COLUMN_BASE + i as u16, c.title.clone(), !last, Some(c.visible)));
    }
    vec![
        item(CMD_SORT_ASC, lang.kit(k::KIT_SORT_ASCENDING), true, None),
        item(CMD_SORT_DESC, lang.kit(k::KIT_SORT_DESCENDING), true, None),
        MenuItem::Separator,
        item(CMD_HIDE, lang.kit(k::KIT_HIDE_COLUMN), can_hide, None),
        item(CMD_LEFT, lang.kit(k::KIT_MOVE_LEFT), pos.is_some_and(|p| p > 0), None),
        item(CMD_RIGHT, lang.kit(k::KIT_MOVE_RIGHT), pos.is_some_and(|p| p + 1 < visible.len()), None),
        MenuItem::Separator,
        MenuItem::Submenu { label: lang.kit(k::KIT_COLUMNS), glyph: None, items: columns_menu },
    ]
}
