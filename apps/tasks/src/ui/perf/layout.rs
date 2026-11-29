//! The geometry of the Performance page: the list on the left, the pane on the right, every rect and node. Rects are
//! physical px; the pane's contents are laid out in its own coordinates and moved by the scroll offset.

use oled_ui::text::TextEngine;
use oled_ui::widgets::{Button, ButtonKind};
use oled_ui::{Actions, Focusable, Glyph, LayoutCx, Node, NodeFlags, NodeId, RectP, Role, Scale, TypeRole, Widget};

use super::data::{self, Page};
use super::{PerfState, PANE, WHO};
use crate::strings::{k, t};
use crate::ui::keys::chord_label;
use crate::ui::screen::TasksScreen;

/// Sizes, logical px.
pub const LIST_W: i32 = 256;
/// The list's width, and the pane width (logical px) under which it takes it: its items then drop the small chart.
pub const LIST_W_COMPACT: i32 = 200;
pub const COMPACT_BELOW: i32 = 420;
/// The pane width (logical px) under which the lower row stacks: the who-list, then the facts block under it.
pub const STACK_BELOW: i32 = 600;
/// A processor cell narrower than this (logical px) in 4 columns is laid out in 2.
pub const CELL_MIN_W: i32 = 72;
/// The grid's cell height and gap, as the kit draws them (logical px), and the cell's text inset.
const CELL_H: i32 = 54;
const CELL_GAP: i32 = 8;
const CELL_PAD_X: i32 = 6;
/// The least width (logical px) an ellipsized spec line keeps.
const SPEC_MIN_W: i32 = 48;
/// A stat's height and the gap between rows of stats, logical px.
const STAT_H: i32 = 36;
const STAT_ROW_GAP: i32 = 8;
const LIST_PAD: i32 = 8;
pub const ITEM_H: i32 = 68;
const ITEM_GAP: i32 = 4;
const ITEM_PAD: i32 = 12;
const SPARK_W: i32 = 92;
const SPARK_H: i32 = 40;
const SPARK_PAD: i32 = 10;
const PANE_PAD: (i32, i32, i32) = (18, 24, 0);
const HEAD_H: i32 = 28;
const HEAD_GLYPH: i32 = 20;
const FIGURES_GAP: i32 = 10;
const FIGURES_H: i32 = 40;
const STAT_GAP: i32 = 34;
const HERO_GAP: i32 = 4;
const TITLE_GAP: i32 = 16;
const LINE: i32 = 16;
const CHART_GAP: i32 = 6;
pub const CHART_H: i32 = 196;
pub const CHART_H_MIN: i32 = 140;
const CORES_GAP: i32 = 16;
const CORES_TITLE_GAP: i32 = 8;
const LOWER_GAP: i32 = 18;
const LOWER_COLS_GAP: i32 = 28;
pub const WHO_ROW_H: i32 = 30;
pub const FACT_ROW_H: i32 = 28;
const LOWER_TITLE_GAP: i32 = 6;
/// The width of the facts block on a page that has no "who uses" list, logical px.
const FACTS_ONLY_W: i32 = 560;
/// The pane width (logical px) from which the processors sit in 8 columns, else 4.
pub const WIDE_PANE: i32 = 900;

/// Every rect the paint and the events need.
#[derive(Default)]
pub struct Geo {
    pub list: RectP,
    pub view: RectP,
    pub items: Vec<RectP>,
    pub item_glyph: Vec<RectP>,
    pub item_name: Vec<RectP>,
    pub item_line: Vec<RectP>,
    pub spark: Vec<RectP>,
    pub head_glyph: RectP,
    pub head_title: RectP,
    pub head_spec: RectP,
    pub button: RectP,
    pub hero_num: RectP,
    pub hero_label: RectP,
    /// (label, value) of each stat, wrapped onto further rows when one does not fit the row.
    pub stats: Vec<(RectP, RectP)>,
    /// The list shows its items without the small chart.
    pub compact: bool,
    /// (label, value) text rects of each processor cell.
    pub cores_cells: Vec<(RectP, RectP)>,
    pub chart_title: RectP,
    pub chart_hint: RectP,
    pub chart: RectP,
    pub cores_title: RectP,
    pub cores_busiest: RectP,
    pub grid: RectP,
    pub cores_more: RectP,
    pub who_title: RectP,
    pub who_hint: RectP,
    pub who_rows: Vec<RectP>,
    pub facts_title: RectP,
    pub facts_rows: Vec<RectP>,
    pub content_h: i64,
}

/// The widths that decide the layout: the spec line, the hero's figure (its label follows it) and label, and each
/// stat's label and value.
pub fn signature(eng: &mut dyn TextEngine, scale: Scale, ts: f32, p: &Page) -> Vec<i32> {
    let cap = eng.font(TypeRole::Caption, None, scale, ts);
    let strong = eng.font(TypeRole::BodyStrong, None, scale, ts);
    let body = eng.font(TypeRole::Body, None, scale, ts);
    let display = eng.font(TypeRole::Display, None, scale, ts);
    let mut out = vec![eng.width(&p.spec, cap), eng.width(&p.hero, display), eng.width(&p.hero_label, body)];
    for s in &p.stats {
        out.push(eng.width(&s.label, cap).max(eng.width(&s.value, strong)));
    }
    out
}

fn rect_l(l: i32, t: i32, r: i32, h: i32) -> RectP {
    RectP { l, t, r, b: t + h }
}

/// Where each stat goes: its left edge and its row. The first row starts after the hero; a stat that does not fit moves to
/// the next row, which starts under the first stat (or at the pane's left edge when the first did not fit or the stat
/// does not fit there). Row 0 has no stat if the first one does not fit.
fn place_stats(cols: &[i32], first_x: i32, l: i32, r: i32, gap: i32) -> Vec<(i32, usize)> {
    let mut out = Vec::with_capacity(cols.len());
    let (mut x, mut row) = (first_x, 0usize);
    let mut wrap_x = first_x;
    for (i, &col) in cols.iter().enumerate() {
        if x + col > r {
            // Nothing placed on this row yet means the hero's row has no room for the first stat.
            if i == 0 {
                wrap_x = l;
            }
            row += 1;
            x = if wrap_x + col > r { l } else { wrap_x };
        }
        out.push((x, row));
        x += col + gap;
    }
    out
}

/// Lays the page out in area (the window right of the left bar, down to the status line).
pub fn layout(s: &mut TasksScreen, cx: &mut LayoutCx, area: RectP) {
    let lang = cx.lang();
    if s.perf.dirty || s.perf.page.is_none() || s.perf.lang != Some(lang) || !s.perf.shown {
        super::refresh(s, lang);
    }
    s.perf.shown = true;
    let sc = cx.scale();
    let p = move |v: i32| sc.px(v);
    let hc = cx.tokens().high_contrast;
    // The placeholder tile of a "who uses" row without an icon.
    let tile_px = p(16).max(1) as u32;
    if s.perf.tile.as_ref().is_none_or(|t| t.0 != tile_px || t.1 != hc) {
        let colors = hc.then(|| {
            let c = &cx.tokens().color;
            oled_ui::theme::HcColors {
                window: c.bg.rgb,
                window_text: c.fg_primary.rgb,
                highlight: c.fill_selected.rgb,
                highlight_text: c.fg_hot.rgb,
                gray_text: c.fg_disabled.rgb,
            }
        });
        let bmp = s.perf.art.get(oled_ui::art::Art::Program, tile_px, colors.as_ref()).clone();
        s.perf.tile = Some((tile_px, hc, bmp));
    }
    let compact = sc.logical(area.w()) - LIST_W < COMPACT_BELOW;
    let list = RectP { r: (area.l + p(if compact { LIST_W_COMPACT } else { LIST_W })).min(area.r), ..area };
    let view = RectP { l: list.r, ..area };
    let st = &mut s.perf;
    let mut g = Geo { list, view, compact, ..Geo::default() };
    let ts = cx.tokens().text_scale;
    st.sig = st.page.as_ref().map_or_else(Vec::new, |pg| signature(cx.text(), sc, ts, pg));
    // The pane covers the whole page so a wheel or a click anywhere on it finds a node.
    cx.push(Node::new(NodeId::new(PANE, 0), Role::Pane, area).label(t(lang, k::TASKS_PERF_PANE_NAME)));

    // ---- the list
    let sep = p(1).max(1);
    let item_h = p(ITEM_H);
    let selected = st.items.iter().position(|i| i.res == st.sel);
    // The items scroll inside the list when they do not all fit above the status line.
    let n_items = st.items.len() as i32;
    let items_h = if n_items > 0 { n_items * item_h + (n_items - 1) * p(ITEM_GAP) } else { 0 };
    st.list_max = i64::from((2 * p(LIST_PAD) + items_h - list.h()).max(0));
    st.list_off = st.list_off.clamp(0, st.list_max);
    for (i, item) in st.items.iter().enumerate() {
        let top = list.t + p(LIST_PAD) + i as i32 * (item_h + p(ITEM_GAP)) - st.list_off as i32;
        let r = RectP { l: list.l + p(LIST_PAD), t: top, r: list.r - p(LIST_PAD) - sep, b: top + item_h };
        let spark = if compact {
            RectP::EMPTY
        } else {
            RectP::wh(r.r - p(SPARK_PAD) - p(SPARK_W), r.t + (item_h - p(SPARK_H)) / 2, p(SPARK_W), p(SPARK_H))
        };
        let gl = RectP::wh(r.l + p(ITEM_PAD), r.t + p(15) + (p(20) - p(16)) / 2, p(16), p(16));
        let text_l = gl.r + p(8);
        let text_r = if compact { r.r - p(ITEM_PAD) } else { spark.l - p(8) }.max(text_l);
        g.items.push(r);
        g.item_glyph.push(gl);
        g.item_name.push(rect_l(text_l, r.t + p(15), text_r, p(20)));
        g.item_line.push(rect_l(text_l, r.t + p(15) + p(20) + p(2), text_r, p(LINE)));
        g.spark.push(spark);
        let current = selected == Some(i);
        let label = oled_sys::i18n::subst(
            &t(lang, k::TASKS_PERF_LIST_ITEM),
            &[("name", item.name.as_str()), ("line", item.line.as_str())],
        );
        let mut flags = NodeFlags::HOVER_FADE;
        if current {
            flags = flags | NodeFlags::SELECTED;
        }
        // An item below or above the fold keeps its tab stop: it takes no pointer (an empty rect at the edge).
        let hit = r.intersect(list);
        let hit = if hit.is_empty() { RectP { l: r.l, t: list.b, r: r.r, b: list.b } } else { hit };
        cx.push(
            Node::new(PerfState::item_node(i), Role::ListItem, hit)
                .flags(flags)
                .focus(if current { Focusable::Tab } else { Focusable::Roving })
                .label(label.into())
                .actions(Actions::CLICK | Actions::FOCUS),
        );
    }
    for (c, r) in st.sparks.iter_mut().zip(&g.spark) {
        if !r.is_empty() {
            c.layout(cx, *r);
        }
    }

    // ---- the pane
    let Some(page) = st.page.as_ref() else {
        st.geo = g;
        return;
    };
    let pad = (p(PANE_PAD.0), p(PANE_PAD.1));
    let (l, r) = (view.l + pad.1, view.r - pad.1);
    let w = (r - l).max(0);
    let wide = sc.logical(view.w()) >= WIDE_PANE;
    let n_cores = page.cores.as_ref().map_or(0, |c| c.cells.len());
    let base_cols = if wide { 8 } else { 4 }.min(n_cores.max(1));
    // A cell of the 4 columns narrower than CELL_MIN_W would put its figure over its label: 2 columns then.
    // It also has to hold the widest label and figure side by side.
    let small = cx.font(TypeRole::Small);
    let small_semi = cx.text().font(TypeRole::Small, Some(600), sc, ts);
    let core_w: Vec<(i32, i32)> = page.cores.as_ref().map_or_else(Vec::new, |c| {
        c.cells.iter().map(|x| (cx.text().width(&x.label, small), cx.text().width(&x.value, small_semi))).collect()
    });
    let need = core_w.iter().map(|&(a, b)| a + b).max().unwrap_or(0) + 2 * p(CELL_PAD_X) + p(CELL_PAD_X);
    let cell_w = |cols: usize| (w + p(CELL_GAP)) / cols.max(1) as i32 - p(CELL_GAP);
    let mut cols = base_cols;
    while cols > 2 && cell_w(cols) < p(CELL_MIN_W).max(need) {
        cols /= 2;
    }
    st.grid.set_columns(cols);
    let stacked = sc.logical(view.w()) < STACK_BELOW;
    let grid_h = st.grid.height(cx);
    let has_cores = page.cores.is_some() && n_cores > 0;
    let more_h = if page.cores.as_ref().is_some_and(|c| c.more.is_some()) { p(6) + p(LINE) } else { 0 };
    let cores_h = if has_cores { p(CORES_GAP) + p(LINE) + p(CORES_TITLE_GAP) + grid_h + more_h } else { 0 };
    let has_who = !page.who_title.is_empty();
    let facts_h = p(LINE) + p(LOWER_TITLE_GAP) + p(FACT_ROW_H) * page.facts.len() as i32;
    let who_h = p(LINE) + p(LOWER_TITLE_GAP) + p(WHO_ROW_H) * data::WHO_ROWS as i32;
    let lower_h = match (has_who, stacked) {
        (true, true) => who_h + p(LOWER_GAP) + facts_h,
        (true, false) => who_h.max(facts_h),
        (false, _) => facts_h,
    };
    // The figures: the hero, then the stats in order, each on the row where it fits.
    let cap_font = cx.font(TypeRole::Caption);
    let strong = cx.font(TypeRole::BodyStrong);
    let display = cx.font(TypeRole::Display);
    let body = cx.font(TypeRole::Body);
    let num_w = cx.text().width(&page.hero, display);
    let worst_w = cx.text().width("100", display).max(num_w);
    let label_w = cx.text().width(&page.hero_label, body);
    let stat_cols: Vec<i32> =
        page.stats.iter().map(|s| cx.text().width(&s.label, cap_font).max(cx.text().width(&s.value, strong))).collect();
    let first_x = l + worst_w + p(HERO_GAP) + label_w + p(STAT_GAP);
    let slots = place_stats(&stat_cols, first_x, l, r, p(STAT_GAP));
    let stat_rows = slots.iter().map(|s| s.1).max().unwrap_or(0) as i32;
    let fig_extra = stat_rows * (p(STAT_H) + p(STAT_ROW_GAP));
    let total = |ch: i32| {
        pad.0
            + p(HEAD_H)
            + p(FIGURES_GAP)
            + p(FIGURES_H)
            + fig_extra
            + p(TITLE_GAP)
            + p(LINE)
            + p(CHART_GAP)
            + ch
            + cores_h
            + p(LOWER_GAP)
            + lower_h
            + p(LOWER_GAP)
    };
    let overflow = total(p(CHART_H)) - view.h();
    let chart_h = (p(CHART_H) - overflow.max(0)).clamp(p(CHART_H_MIN), p(CHART_H));
    let content_h = i64::from(total(chart_h));
    st.off = st.off.clamp(0, (content_h - i64::from(view.h())).max(0));
    g.content_h = content_h;
    let mut y = view.t + pad.0 - st.off as i32;

    // The head: the resource's glyph and name, the spec line and the data copy button.
    if st.copy.is_none() || st.copy_lang != Some(lang) {
        let mut b = Button::new(super::COPY, t(lang, k::TASKS_PERF_COPY), ButtonKind::Plate).with_glyph(Glyph::CmdCopy);
        let tip = format!("{}  {}", t(lang, k::TASKS_PERF_COPY), chord_label("Ctrl+C", lang));
        b.set_tip(Some(tip.into()));
        st.copy = Some(b);
        st.copy_lang = Some(lang);
    }
    let head_b = y + p(HEAD_H);
    g.head_glyph = RectP::wh(l, y + (p(HEAD_H) - p(HEAD_GLYPH)) / 2, p(HEAD_GLYPH), p(HEAD_GLYPH));
    let title_font = cx.font(TypeRole::Title);
    let title_w = cx.text().width(&page.title, title_font);
    let title_l = g.head_glyph.r + p(8);
    if let Some(b) = st.copy.as_mut() {
        let size = b.preferred(cx);
        g.button = RectP::wh(r - size.w, y + (p(HEAD_H) - size.h) / 2, size.w, size.h);
        b.layout(cx, g.button);
    }
    // The command button keeps its label; the spec line yields first (it is cut, then goes), the title after it.
    let spec_w = cx.text().width(&page.spec, cap_font);
    let spec_r = g.button.l - p(12);
    let title_room = (spec_r - title_l).max(0);
    g.head_title = rect_l(title_l, y, title_l + title_w.min(title_room), p(HEAD_H));
    let spec_room = spec_r - g.head_title.r - p(16);
    if spec_w > 0 && title_w <= title_room && spec_room >= p(SPEC_MIN_W).min(spec_w) {
        g.head_spec = rect_l(spec_r - spec_w.min(spec_room), y, spec_r, p(HEAD_H));
    }
    y = head_b + p(FIGURES_GAP);

    // The figures: the hero, then each stat that fits.
    let fig_b = y + p(FIGURES_H);
    g.hero_num = rect_l(l, y, l + num_w, p(FIGURES_H));
    let label_l = l + num_w + p(HERO_GAP);
    g.hero_label = RectP { l: label_l, t: fig_b - p(28), r: (label_l + label_w).min(r), b: fig_b - p(8) };
    for (&col, &(x, row)) in stat_cols.iter().zip(&slots) {
        let top = fig_b - p(STAT_H) + row as i32 * (p(STAT_H) + p(STAT_ROW_GAP));
        let col = col.min((r - x).max(0));
        g.stats.push((rect_l(x, top, x + col, p(LINE)), rect_l(x, top + p(16), x + col, p(20))));
    }
    y = fig_b + fig_extra + p(TITLE_GAP);

    // The chart's title and hint, then the chart.
    g.chart_title = rect_l(l, y, r, p(LINE));
    let hint = t(lang, k::TASKS_PERF_CHART_HINT);
    let hint_w = cx.text().width(&hint, cap_font);
    let title_w = cx.text().width(&page.chart_title, cap_font);
    if title_w + hint_w + p(24) <= w {
        g.chart_hint = rect_l(r - hint_w, y, r, p(LINE));
    }
    y += p(LINE) + p(CHART_GAP);
    g.chart = RectP { l, t: y, r, b: y + chart_h };
    st.chart.layout(cx, g.chart);
    y += chart_h;

    // The processors.
    if has_cores {
        y += p(CORES_GAP);
        g.cores_title = rect_l(l, y, r, p(LINE));
        if let Some(c) = &page.cores {
            let bw = cx.text().width(&c.busiest, cap_font);
            let tw = cx.text().width(&c.title, cap_font);
            if bw > 0 && tw + bw + p(24) <= w {
                g.cores_busiest = rect_l(r - bw, y, r, p(LINE));
            }
        }
        y += p(LINE) + p(CORES_TITLE_GAP);
        g.grid = RectP { l, t: y, r, b: y + grid_h };
        st.grid.layout(cx, g.grid);
        if let Some(c) = &page.cores {
            let line = p(TypeRole::Small.spec().line);
            for i in 0..c.cells.len() {
                let cr = oled_ui::widgets::SmallMultiples::cell_rect(g.grid, cols, i, p(CELL_GAP), p(CELL_H));
                let (lw, vw) = core_w.get(i).copied().unwrap_or((0, 0));
                let (ml, mr) = (cr.l + p(CELL_PAD_X), cr.r - p(CELL_PAD_X));
                let tt = cr.t + p(3);
                g.cores_cells.push((rect_l(ml, tt, (ml + lw).min(mr), line), rect_l((mr - vw).max(ml), tt, mr, line)));
            }
        }
        y += grid_h;
        if more_h > 0 {
            g.cores_more = rect_l(l, y + p(6), r, p(LINE));
            y += more_h;
        }
    }

    // The lower row: who uses the resource, and the facts.
    y += p(LOWER_GAP);
    let gap = p(LOWER_COLS_GAP);
    let who_w = match (has_who, stacked) {
        (false, _) => 0,
        (true, true) => w,
        (true, false) => (i64::from(w - gap) * 115 / 215) as i32,
    };
    let facts_l = if has_who && !stacked { l + who_w + gap } else { l };
    let facts_r = if has_who { r } else { r.min(l + p(FACTS_ONLY_W)) };
    // Stacked, the facts block sits under the who-list, a gap below its last row.
    let facts_t = if has_who && stacked { y + who_h + p(LOWER_GAP) } else { y };
    if has_who {
        g.who_title = rect_l(l, y, l + who_w, p(LINE));
    }
    let who_title_w = cx.text().width(&page.who_title, cap_font);
    let who_hint = data::who_hint(page, lang);
    let who_hint_w = cx.text().width(&who_hint, cap_font);
    if has_who && who_title_w + who_hint_w + p(24) <= who_w {
        g.who_hint = rect_l(l + who_w - who_hint_w, y, l + who_w, p(LINE));
    }
    let rows_t = y + p(LINE) + p(LOWER_TITLE_GAP);
    st.who_cur = st.who_cur.min(page.who.len().saturating_sub(1));
    for (i, row) in page.who.iter().enumerate() {
        let rr = rect_l(l, rows_t + i as i32 * p(WHO_ROW_H), l + who_w, p(WHO_ROW_H));
        g.who_rows.push(rr);
        // A row below or above the fold keeps its tab stop: it takes no pointer (an empty rect at the edge) and the
        // focus scrolls the pane to it.
        let hit = rr.intersect(view);
        let hit = if hit.is_empty() { RectP { l: rr.l, t: view.b, r: rr.r, b: view.b } } else { hit };
        let name = oled_sys::i18n::subst(
            &t(lang, k::TASKS_PERF_WHO_ROW),
            &[("name", row.name.as_str()), ("value", row.text.as_str())],
        );
        cx.push(
            Node::new(NodeId::new(WHO, 1 + i as u32), Role::Button, hit)
                .flags(NodeFlags::HOVER_FADE)
                .focus(if i == st.who_cur { Focusable::Tab } else { Focusable::Roving })
                .label(name.into())
                .actions(Actions::CLICK | Actions::FOCUS),
        );
    }
    g.facts_title = rect_l(facts_l, facts_t, facts_r, p(LINE));
    let facts_rows_t = facts_t + p(LINE) + p(LOWER_TITLE_GAP);
    for i in 0..page.facts.len() {
        g.facts_rows.push(rect_l(facts_l, facts_rows_t + i as i32 * p(FACT_ROW_H), facts_r, p(FACT_ROW_H)));
    }
    y += lower_h;
    let _ = y;
    st.bar.set(view, content_h, st.off);
    st.bar.layout(cx, view);
    st.geo = g;
}