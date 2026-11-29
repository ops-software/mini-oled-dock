//! The drawing of the Performance page: the list with its small charts, then the pane inside its clip.

use oled_ui::model::Align;
use oled_ui::text::Trim;
use oled_ui::{ColorTokens, Glyph, Ink, PaintCx, PointP, RectP, TypeRole, Widget};

use super::layout::Geo;
use super::PerfState;

const BAR_W: i32 = 130;
const BAR_H: i32 = 4;
const VALUE_W: i32 = 52;
/// The value column of a rate (a disk's "who uses" list): "28,3 KB/s" is wider than a percentage.
const RATE_VALUE_W: i32 = 76;
const ROW_PAD: i32 = 8;
const ICON: i32 = 16;
/// The accent bar of the chosen item: its width and height, logical px.
const SELECT_BAR: (i32, i32) = (3, 16);

fn hue_ink(res: super::data::Res, c: &ColorTokens, hc: bool) -> Ink {
    if hc {
        c.fg_primary
    } else {
        let (r, g, b) = res.hue();
        Ink::solid(r, g, b)
    }
}

pub fn paint(st: &PerfState, cx: &mut PaintCx) {
    let g = &st.geo;
    if g.list.is_empty() {
        return;
    }
    let c = cx.tokens().color.clone();
    let hc = cx.tokens().high_contrast;
    paint_list(st, cx, &c, hc);
    let view = g.view;
    if cx.visible(view) {
        cx.with_clip(view, &mut |cx| paint_pane(st, cx, &c, hc));
        st.bar.paint(cx);
    }
}

fn paint_list(st: &PerfState, cx: &mut PaintCx, c: &ColorTokens, hc: bool) {
    let g: &Geo = &st.geo;
    // The items never paint outside the list: they stop above the status line.
    cx.with_clip(g.list, &mut |cx| paint_items(st, cx, c, hc));
    let sep = cx.px(1).max(1);
    cx.fill(RectP { l: g.list.r - sep, ..g.list }, 0, c.separator);
}

fn paint_items(st: &PerfState, cx: &mut PaintCx, c: &ColorTokens, hc: bool) {
    let g: &Geo = &st.geo;
    let radius = cx.px(cx.tokens().radius.s);
    let hot = if hc { c.fg_primary } else { c.fg_hot };
    let active = cx.window_active();
    for (i, item) in st.items.iter().enumerate() {
        let Some(&r) = g.items.get(i) else { break };
        if r.b <= g.list.t || r.t >= g.list.b {
            continue;
        }
        if !cx.visible_ringed(r) {
            continue;
        }
        let id = PerfState::item_node(i);
        let current = item.res == st.sel;
        let t = cx.hover_t(id);
        if hc {
            // A contrast theme draws the chosen and the pointed item by an outline: a fill would hide the lines.
            if current || t > 0.0 {
                cx.stroke(r, radius, cx.px(1).max(1), c.fg_primary);
            }
        } else if cx.pressed(id) {
            cx.fill(r, radius, c.fill_press);
        } else if current {
            // The chosen item is a nav plate: its rim comes only with the pointer.
            cx.fill(r, radius, if active { c.fill_nav_selected } else { c.fill_row_selected_inactive });
            if t > 0.0 {
                cx.stroke(r, radius, cx.px(1).max(1), c.rim_hover.faded(t));
            }
        } else if t > 0.0 {
            cx.fill(r, radius, c.fill_hover.faded(t));
            cx.stroke(r, radius, cx.px(1).max(1), c.rim_hover.faded(t));
        }
        if current {
            let (w, h) = (cx.px(SELECT_BAR.0), cx.px(SELECT_BAR.1));
            let bar = if active { c.nav_bar } else { Ink { a: 128, ..c.fg_primary } };
            cx.fill(RectP::wh(r.l, r.t + (r.h() - h) / 2, w, h), cx.px(2), bar);
        }
        cx.glyph(g.item_glyph[i], item.glyph, hue_ink(item.res, c, hc));
        let fg = if current { hot } else { c.fg_primary };
        cx.text_in(&item.name, TypeRole::BodyStrong, g.item_name[i], Align::Start, Trim::End, fg);
        let line_ink = if item.idle { c.fg_tertiary } else { c.fg_secondary };
        cx.text_in(&item.line, TypeRole::Caption, g.item_line[i], Align::Start, Trim::End, line_ink);
        if g.spark[i].is_empty() {
            // The compact list shows no small chart.
        } else if item.idle {
            // An adapter without a link has no history to draw: its small chart is the baseline.
            let sp = g.spark[i];
            let base = RectP { t: sp.b - cx.px(4) - cx.px(1).max(1), b: sp.b - cx.px(4), ..sp };
            cx.fill(base, 0, if hc { c.fg_primary } else { Ink::white(51) });
        } else if let (Some(spark), false) = (st.sparks.get(i), item.values.is_empty()) {
            spark.paint(cx);
        }
        if cx.focused(id) {
            cx.focus_ring(r, radius, false);
        }
    }
}

fn paint_pane(st: &PerfState, cx: &mut PaintCx, c: &ColorTokens, hc: bool) {
    let g = &st.geo;
    let Some(page) = st.page.as_ref() else { return };
    let hot = if hc { c.fg_primary } else { c.fg_hot };
    let radius = cx.px(cx.tokens().radius.s);
    // The head.
    cx.glyph(g.head_glyph, page.glyph, hue_ink(page.res, c, hc));
    cx.text_in(&page.title, TypeRole::Title, g.head_title, Align::Start, Trim::End, hot);
    if !g.head_spec.is_empty() {
        cx.text_in(&page.spec, TypeRole::Caption, g.head_spec, Align::End, Trim::End, c.fg_secondary);
    }
    if let Some(b) = &st.copy {
        b.paint(cx);
    }
    // The figures.
    cx.text_in(&page.hero, TypeRole::Display, g.hero_num, Align::Start, Trim::End, hot);
    cx.text_in(&page.hero_label, TypeRole::Body, g.hero_label, Align::Start, Trim::End, c.fg_secondary);
    for (stat, (label, value)) in page.stats.iter().zip(&g.stats) {
        cx.text_in(&stat.label, TypeRole::Caption, *label, Align::Start, Trim::End, c.fg_tertiary);
        cx.text_in(&stat.value, TypeRole::BodyStrong, *value, Align::Start, Trim::End, c.fg_primary);
    }
    // The chart.
    cx.text_in(&page.chart_title, TypeRole::Caption, g.chart_title, Align::Start, Trim::End, c.fg_secondary);
    if !g.chart_hint.is_empty() {
        let hint = crate::strings::t(st.lang.unwrap_or_default(), crate::strings::k::TASKS_PERF_CHART_HINT);
        cx.text_in(&hint, TypeRole::Caption, g.chart_hint, Align::End, Trim::End, c.fg_tertiary);
    }
    st.chart.paint(cx);
    // The processors.
    if let Some(cores) = &page.cores {
        if !g.grid.is_empty() {
            cx.text_in(&cores.title, TypeRole::Caption, g.cores_title, Align::Start, Trim::End, c.fg_secondary);
            if !g.cores_busiest.is_empty() {
                cx.text_in(&cores.busiest, TypeRole::Caption, g.cores_busiest, Align::End, Trim::End, c.fg_tertiary);
            }
            st.grid.paint(cx);
            if let Some(more) = &cores.more {
                cx.text_in(more, TypeRole::Caption, g.cores_more, Align::End, Trim::End, c.fg_tertiary);
            }
        }
    }
    // Who uses the resource.
    cx.text_in(&page.who_title, TypeRole::Caption, g.who_title, Align::Start, Trim::End, c.fg_secondary);
    if !g.who_hint.is_empty() {
        let hint = super::data::who_hint(page, st.lang.unwrap_or_default());
        cx.text_in(&hint, TypeRole::Caption, g.who_hint, Align::End, Trim::End, c.fg_tertiary);
    }
    for (i, row) in page.who.iter().enumerate() {
        let Some(&rr) = g.who_rows.get(i) else { break };
        if !cx.visible_ringed(rr) {
            continue;
        }
        let id = PerfState::who_node(i);
        if cx.pressed(id) {
            cx.fill(rr, radius, c.fill_press);
        } else {
            let t = cx.hover_t(id);
            if t > 0.0 {
                cx.fill(rr, radius, c.fill_hover.faded(t));
                cx.stroke(rr, radius, cx.px(1).max(1), c.rim_hover.faded(t));
            }
        }
        let pad = cx.px(ROW_PAD);
        let icon = cx.px(ICON);
        let cy = |h: i32| rr.t + (rr.h() - h) / 2;
        let ir = RectP::wh(rr.l + pad, cy(icon), icon, icon);
        if let Some(bmp) = st.icons.get(i).and_then(Option::as_ref).or(st.tile.as_ref().map(|t| &t.2)) {
            cx.image(bmp, PointP { x: ir.l, y: ir.t }, icon, 255);
        }
        let chev = RectP::wh(rr.r - pad - icon, cy(icon), icon, icon);
        let value_w = if matches!(page.res, super::data::Res::Disk(_)) { RATE_VALUE_W } else { VALUE_W };
        let value = RectP { l: chev.l - cx.px(8) - cx.px(value_w), r: chev.l - cx.px(8), ..rr };
        let bar_r = value.l - cx.px(12);
        let bar_l = bar_r - cx.px(BAR_W);
        let name_l = ir.r + cx.px(8);
        let show_bar = bar_l - cx.px(12) - name_l >= cx.px(60);
        let name_r = if show_bar { bar_l - cx.px(12) } else { value.l - cx.px(8) };
        cx.text_in(
            &row.name,
            TypeRole::Body,
            RectP { l: name_l, r: name_r.max(name_l), ..rr },
            Align::Start,
            Trim::End,
            c.fg_primary,
        );
        if show_bar {
            let bh = cx.px(BAR_H);
            let track = RectP::wh(bar_l, cy(bh), cx.px(BAR_W), bh);
            let fill_ink = if hc { c.fg_primary } else { hue_ink(page.res, c, false) };
            if hc {
                cx.stroke(track, cx.px(2), cx.px(1).max(1), c.fg_primary);
            } else {
                cx.fill(track, cx.px(2), Ink::white(20));
            }
            let fw = ((track.w() as f32) * row.frac).round() as i32;
            if fw > 0 {
                cx.fill(RectP { r: track.l + fw.max(bh), ..track }, cx.px(2), fill_ink);
            }
        }
        cx.text_in(&row.text, TypeRole::Body, value, Align::End, Trim::End, c.fg_primary);
        cx.glyph(chev, Glyph::LineChevronRight, c.fg_tertiary);
        if cx.focused(id) {
            cx.focus_ring(rr, radius, false);
        }
    }
    // The facts.
    cx.text_in(&page.facts_title, TypeRole::Caption, g.facts_title, Align::Start, Trim::End, c.fg_secondary);
    for (fact, r) in page.facts.iter().zip(&g.facts_rows) {
        cx.text_in(&fact.label, TypeRole::Caption, *r, Align::Start, Trim::End, c.fg_tertiary);
        let half = RectP { l: r.l + r.w() / 2, ..*r };
        cx.text_in(&fact.value, TypeRole::Caption, half, Align::End, Trim::End, c.fg_primary);
    }
}
