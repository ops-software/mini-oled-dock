//! LineChart and SmallMultiples (the 1.9.0 charts): anti-aliased lines over 60 samples with the newest at the right
//! edge, a flat area, a threshold stretch, a value read-out on the pointer and the keyboard, and a grid of small
//! one-pixel traces painted in one pass. The hue of a series is the caller's; the one other colour is the attention
//! colour past a threshold. Nothing tweens: a sample is where it is the moment it arrives.

use crate::cx::{EventCx, LayoutCx, PaintCx};
use crate::event::{Event, FocusReason, Key};
use crate::geom::{PointP, RectP, SizeP};
use crate::model::Align;
use crate::node::{Focusable, Node, NodeId, NodeValue, Role, Text, WidgetId};
use crate::screen::Widget;
use crate::text::{LayoutOpts, Trim};
use crate::theme::{ColorTokens, Ink, TypeRole};

/// How many samples a chart shows: the newest at the right edge, the oldest at the left.
pub const SAMPLES: usize = 60;

/// Logical px between the plot and the labels below it.
const LABEL_GAP: i32 = 4;
/// The read-out chip's distance from the line and from the plot top, its radius and its padding (vertical, horizontal).
const CHIP_OFFSET: i32 = 8;
const CHIP_RADIUS: i32 = 7;
const CHIP_PAD: (i32, i32) = (5, 10);
/// The read-out dot: diameter (radius 4.5) and ring width.
const DOT: f32 = 9.0;
const DOT_RING: f32 = 2.0;
/// The alpha of the flat area under a line.
const AREA_ALPHA: u32 = 36;
/// The dash pattern of a dashed series, logical px.
const DASH: (f32, f32) = (4.0, 3.0);

/// The scale of the vertical axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineScale {
    /// 0 to 100, fixed.
    Percent,
    /// 0 to the largest sample of every series, rounded up to 1, 2 or 5 x 10^n, and never below `floor`.
    Rate { floor: f32 },
}

/// What differs between the two looks of a line chart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartStyle {
    /// Grid, baseline, corner labels, read-out and keys; lines 1.5 px.
    Main,
    /// Lines 1.25 px and nothing else; decorative (no node, no read-out).
    Spark,
}

/// One series: its samples (the last 60 are shown, NaN is a gap) and how it is drawn.
#[derive(Clone, Copy)]
pub struct LineSeries<'a> {
    pub values: &'a [f32],
    pub ink: Ink,
    /// A flat area under the line, the hue at alpha 36.
    pub area: bool,
    pub dashed: bool,
    /// Logical px; None is the style's width (1 for a dashed series).
    pub width: Option<f32>,
}

impl<'a> LineSeries<'a> {
    pub fn new(values: &'a [f32], ink: Ink) -> LineSeries<'a> {
        LineSeries { values, ink, area: false, dashed: false, width: None }
    }

    pub fn with_area(mut self) -> LineSeries<'a> {
        self.area = true;
        self
    }

    pub fn dashed(mut self) -> LineSeries<'a> {
        self.dashed = true;
        self
    }

    pub fn width(mut self, logical: f32) -> LineSeries<'a> {
        self.width = Some(logical);
        self
    }
}

/// A series as the chart keeps it.
struct Stored {
    values: Vec<f32>,
    ink: Ink,
    area: bool,
    dashed: bool,
    width: Option<f32>,
}

impl Stored {
    /// The 60 slots of the window: the newest sample in the last one; None before the first sample and at a gap.
    fn window(&self) -> [Option<f32>; SAMPLES] {
        window(&self.values)
    }
}

/// The corner labels of a main chart: the maximum of the scale (from the scale's value), the oldest and the newest.
struct Labels {
    max: Box<dyn Fn(f32) -> String>,
    oldest: Text,
    newest: Text,
}

/// The texts of the read-out for the sample `age` samples before the newest (0 is the newest) with every series' value
/// there (NaN where it has none): (what it says about the moment, the value).
pub type ReadoutFn = Box<dyn Fn(usize, &[f32]) -> (String, String)>;

/// Where the read-out came from: it is shown while that source still holds (the pointer over the chart, or focus).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Source {
    Pointer,
    Keys,
    /// Set by the caller (a still picture, a chart driven from outside): shown whatever the pointer and focus do.
    Pinned,
}

/// 1, 2 or 5 x 10^n: the smallest of them that is not below `peak`, and never below `floor`.
pub fn rate_max(peak: f32, floor: f32) -> f32 {
    let floor = if floor.is_finite() && floor > 0.0 { floor } else { 1.0 };
    if !peak.is_finite() || peak <= 0.0 {
        return floor;
    }
    let (mut unit, mut m) = (1.0f64, f64::from(peak));
    while m >= 10.0 {
        unit *= 10.0;
        m /= 10.0;
    }
    while m < 1.0 {
        unit /= 10.0;
        m *= 10.0;
    }
    let step = [1.0, 2.0, 5.0, 10.0].into_iter().find(|s| m <= *s + 1e-9).unwrap_or(10.0);
    ((step * unit) as f32).max(floor)
}

/// The chip's rect: 8 px right of the line and 8 px below the top of the plot, flipped to the left of the line when it
/// would cross the right edge of the plot (and kept inside the plot at the left).
pub fn chip_rect(line_x: i32, plot: RectP, size: (i32, i32), gap: i32, top: i32) -> RectP {
    let (w, h) = size;
    let mut l = line_x + gap;
    if l + w > plot.r {
        l = line_x - gap - w;
    }
    l = l.max(plot.l);
    RectP::wh(l, plot.t + top, w, h)
}

/// A line chart: up to 60 samples per series, the newest at the right edge.
pub struct LineChart {
    id: WidgetId,
    name: Text,
    value_text: Text,
    style: ChartStyle,
    scale: LineScale,
    series: Vec<Stored>,
    threshold: Option<f32>,
    labels: Option<Labels>,
    readout_fn: Option<ReadoutFn>,
    readout: Option<(usize, Source)>,
    rect: RectP,
    plot: RectP,
}

impl LineChart {
    /// A chart named `name` (what a screen reader says first).
    pub fn new(id: WidgetId, name: Text, style: ChartStyle, scale: LineScale) -> LineChart {
        LineChart {
            id,
            name,
            value_text: Text::from(""),
            style,
            scale,
            series: Vec::new(),
            threshold: None,
            labels: None,
            readout_fn: None,
            readout: None,
            rect: RectP::EMPTY,
            plot: RectP::EMPTY,
        }
    }

    /// The series to draw. The scale of a rate chart follows them.
    pub fn set(&mut self, series: &[LineSeries<'_>]) {
        self.series = series
            .iter()
            .map(|s| Stored { values: s.values.to_vec(), ink: s.ink, area: s.area, dashed: s.dashed, width: s.width })
            .collect();
    }

    /// `set`, and damages the chart's rect: nothing outside it is painted again.
    pub fn update(&mut self, cx: &mut EventCx, series: &[LineSeries<'_>]) {
        self.set(series);
        cx.damage(self.rect);
    }

    /// The stretch above `threshold` is drawn in the attention colour.
    pub fn set_threshold(&mut self, threshold: Option<f32>) {
        self.threshold = threshold;
    }

    /// The corner labels of a main chart: the maximum of the scale as text, the oldest and the newest.
    pub fn set_labels(&mut self, max: impl Fn(f32) -> String + 'static, oldest: Text, newest: Text) {
        self.labels = Some(Labels { max: Box::new(max), oldest, newest });
    }

    /// The texts of the read-out.
    pub fn set_readout(&mut self, f: impl Fn(usize, &[f32]) -> (String, String) + 'static) {
        self.readout_fn = Some(Box::new(f));
    }

    /// What a screen reader says as the value of the chart while no read-out is shown.
    pub fn set_value_text(&mut self, t: Text) {
        self.value_text = t;
    }

    /// The top of the vertical axis.
    pub fn scale_max(&self) -> f32 {
        match self.scale {
            LineScale::Percent => 100.0,
            LineScale::Rate { floor } => {
                let peak = self
                    .series
                    .iter()
                    .flat_map(|s| s.values[s.values.len().saturating_sub(SAMPLES)..].iter().copied())
                    .filter(|v| !v.is_nan())
                    .fold(0.0f32, f32::max);
                rate_max(peak, floor)
            }
        }
    }

    /// Shows the read-out at the sample `age` samples before the newest (None hides it) whatever the pointer and the
    /// focus do, until the pointer or the keys take it over.
    pub fn show_readout(&mut self, age: Option<usize>) {
        self.readout = age.map(|a| (a.min(SAMPLES - 1), Source::Pinned));
    }

    /// The age of the sample the read-out is on, whatever moved it.
    pub fn readout_age(&self) -> Option<usize> {
        self.readout.map(|r| r.0)
    }

    /// The plot (where the lines go), after layout.
    pub fn plot(&self) -> RectP {
        self.plot
    }

    pub fn rect(&self) -> RectP {
        self.rect
    }

    /// The chart's node.
    pub fn node_id(&self) -> NodeId {
        NodeId::new(self.id, 0)
    }

    fn main(&self) -> bool {
        self.style == ChartStyle::Main
    }

    /// The x of sample slot `k` (0 the oldest, 59 the newest): the first and the last slot sit on the first and the
    /// last pixel column of the plot.
    fn x_of(&self, k: usize) -> f32 {
        let span = (self.plot.w() - 1).max(0) as f32;
        self.plot.l as f32 + 0.5 + k as f32 * span / (SAMPLES - 1) as f32
    }

    /// The y of value `v` (a value of 0 is the bottom pixel row, the maximum the top one).
    fn y_of(&self, v: f32, max: f32) -> f32 {
        let r = if max > 0.0 { (v / max).clamp(0.0, 1.0) } else { 0.0 };
        self.plot.b as f32 - 0.5 - r * (self.plot.h() - 1).max(0) as f32
    }

    /// The slot nearest to window x.
    fn slot_at(&self, x: i32) -> usize {
        let span = (self.plot.w() - 1).max(1) as f32;
        let k = ((x as f32 - self.plot.l as f32 - 0.5) / span * (SAMPLES - 1) as f32).round();
        k.clamp(0.0, (SAMPLES - 1) as f32) as usize
    }

    /// The value of every series at slot `k`.
    fn values_at(&self, k: usize) -> Vec<f32> {
        self.series.iter().map(|s| s.window()[k].unwrap_or(f32::NAN)).collect()
    }

    fn texts(&self, age: usize) -> Option<(String, String)> {
        let f = self.readout_fn.as_ref()?;
        Some(f(age, &self.values_at(SAMPLES - 1 - age)))
    }

    /// Whether the read-out has a sample to stand on: some series has a value there.
    fn has_sample(&self, age: usize) -> bool {
        self.series.iter().any(|s| s.window()[SAMPLES - 1 - age].is_some())
    }

    fn ink_of(&self, s: &Stored, c: &ColorTokens, hc: bool) -> Ink {
        if hc {
            c.fg_primary
        } else {
            s.ink
        }
    }

    /// The age of the oldest slot that holds a sample (0 with none): the keys never go further back.
    fn oldest_age(&self) -> usize {
        (0..SAMPLES).rev().find(|&age| self.has_sample(age)).unwrap_or(0)
    }

    /// Moves the read-out to `age`.
    fn move_to(&mut self, cx: &mut EventCx, age: usize) {
        let age = age.min(SAMPLES - 1);
        if self.readout != Some((age, Source::Keys)) {
            self.readout = Some((age, Source::Keys));
            cx.damage(self.rect);
            // The node says what the read-out says: a screen reader needs the new value.
            cx.relayout_nodes();
        }
    }

    fn paint_grid(&self, cx: &mut PaintCx, c: &ColorTokens, hc: bool) {
        let plot = self.plot;
        let ink = |a: u32| if hc { c.fg_primary } else { Ink::white(a) };
        for q in [0.25f32, 0.5, 0.75] {
            let row = (plot.b as f32 - 0.5 - q * (plot.h() - 1) as f32).floor() as i32;
            cx.hline(plot.l, plot.r, row, ink(18));
        }
        for j in 1..=5usize {
            let x = self.x_of(SAMPLES - 1 - 10 * j).floor() as i32;
            cx.vline(x, plot.t, plot.b, ink(9));
        }
        cx.hline(plot.l, plot.r, plot.b - 1, ink(51));
        if let Some(l) = &self.labels {
            let line = cx.px(TypeRole::Small.spec().line);
            let gap = cx.px(LABEL_GAP);
            let top = RectP { l: plot.l, t: plot.t + gap, r: plot.r, b: plot.t + gap + line };
            let low = RectP { t: plot.b + gap, b: plot.b + gap + line, ..top };
            cx.text_in(&(l.max)(self.scale_max()), TypeRole::Small, top, Align::End, Trim::End, c.fg_tertiary);
            cx.text_in(&l.oldest, TypeRole::Small, low, Align::Start, Trim::End, c.fg_tertiary);
            cx.text_in(&l.newest, TypeRole::Small, low, Align::End, Trim::End, c.fg_tertiary);
        }
    }

    /// The area of every series that has one: one run per device column, from the line down to the plot's bottom.
    fn paint_areas(&self, cx: &mut PaintCx, max: f32) {
        let plot = self.plot;
        let cols = plot.w().max(0) as usize;
        for s in self.series.iter().filter(|s| s.area) {
            let win = s.window();
            let pts: Vec<Option<(f32, f32)>> =
                win.iter().enumerate().map(|(k, v)| v.map(|v| (self.x_of(k), self.y_of(v, max)))).collect();
            let mut spans = vec![(0i16, 0i16); cols];
            for (i, span) in spans.iter_mut().enumerate() {
                let xc = (plot.l + i as i32) as f32 + 0.5;
                let k =
                    (((xc - plot.l as f32 - 0.5) / (self.plot.w() - 1).max(1) as f32) * (SAMPLES - 1) as f32).floor();
                let k = (k.max(0.0) as usize).min(SAMPLES - 2);
                if let (Some(a), Some(b)) = (pts[k], pts[k + 1]) {
                    let t = ((xc - a.0) / (b.0 - a.0)).clamp(0.0, 1.0);
                    let y = a.1 + (b.1 - a.1) * t;
                    *span = (y.round() as i16, plot.b as i16);
                }
            }
            cx.spans(plot.l, &spans, Ink { a: AREA_ALPHA, ..s.ink });
        }
    }

    fn paint_lines(&self, cx: &mut PaintCx, c: &ColorTokens, hc: bool, max: f32) {
        let default_w = if self.main() { 1.5 } else { 1.25 };
        for s in &self.series {
            let win = s.window();
            let width = s.width.unwrap_or(if s.dashed { 1.0 } else { default_w });
            let dash = s.dashed.then_some(DASH);
            let ink = self.ink_of(s, c, hc);
            let pts: Vec<Option<(f32, f32, f32)>> =
                win.iter().enumerate().map(|(i, v)| v.map(|v| (self.x_of(i), self.y_of(v, max), v))).collect();
            for (hot, run) in split_by_threshold(&pts, self.threshold) {
                cx.polyline(&run, width, if hot { c.accent_attention } else { ink }, dash);
            }
        }
    }

    fn shown(&self, cx: &PaintCx) -> Option<usize> {
        let (age, from) = self.readout?;
        let on = match from {
            Source::Pointer => cx.hot(self.node_id()),
            Source::Keys => cx.focused(self.node_id()),
            Source::Pinned => true,
        };
        (on && self.has_sample(age)).then_some(age)
    }

    fn paint_readout(&self, cx: &mut PaintCx, c: &ColorTokens, hc: bool, age: usize, max: f32) {
        let k = SAMPLES - 1 - age;
        let plot = self.plot;
        let x = self.x_of(k);
        let xi = x.floor() as i32;
        cx.vline(xi, plot.t, plot.b, if hc { c.fg_primary } else { Ink::white(115) });
        if let Some((s, v)) = self.series.iter().find_map(|s| s.window()[k].map(|v| (s, v))) {
            let scale = cx.scale().scale();
            let d = (DOT * scale).round() as i32;
            let ring = ((DOT_RING * scale).round() as i32).max(1);
            let (cx0, cy0) = (x, self.y_of(v, max));
            let (l, t) = ((cx0 - d as f32 / 2.0).round() as i32, (cy0 - d as f32 / 2.0).round() as i32);
            let outer = RectP::wh(l, t, d, d);
            let hue = if hc { c.rim_focus } else { Ink { a: 255, ..s.ink } };
            cx.fill(outer, d / 2, hue);
            cx.fill(outer.inset(ring, ring), (d / 2 - ring).max(0), Ink { a: 255, ..c.bg });
        }
        let Some((when, what)) = self.texts(age) else { return };
        let (small, strong) = (TypeRole::Small, TypeRole::BodyStrong);
        let (scale, ts) = (cx.scale(), cx.tokens().text_scale);
        let (fs, fb) = (cx.res.text.font(small, None, scale, ts), cx.res.text.font(strong, None, scale, ts));
        let (ws, wb) = (cx.res.text.width(&when, fs), cx.res.text.width(&what, fb));
        let (padv, padh) = (cx.px(CHIP_PAD.0), cx.px(CHIP_PAD.1));
        let (ls, lb) = (cx.px(small.spec().line), cx.px(strong.spec().line));
        let size = (ws.max(wb) + 2 * padh, ls + lb + 2 * padv);
        let chip = chip_rect(xi, plot, size, cx.px(CHIP_OFFSET), cx.px(CHIP_OFFSET));
        let rim = if hc { c.fg_primary } else { Ink::white(51) };
        cx.fill(chip, cx.px(CHIP_RADIUS), Ink { a: 255, ..c.bg });
        cx.stroke(chip, cx.px(CHIP_RADIUS), cx.px(1), rim);
        let first = RectP { l: chip.l + padh, t: chip.t + padv, r: chip.r - padh, b: chip.t + padv + ls };
        cx.text_in(&when, small, first, Align::Start, Trim::End, c.fg_tertiary);
        let second = RectP { t: first.b, b: first.b + lb, ..first };
        cx.text_in(&what, strong, second, Align::Start, Trim::End, c.fg_primary);
    }
}

/// The runs of a series, each with whether it lies above `threshold`: a run ends where the series crosses it, at the
/// crossing, which both neighbours share. A gap ends the run. Without a threshold, or with nothing above it, the runs
/// are the stretches between gaps.
fn split_by_threshold(pts: &[Option<(f32, f32, f32)>], threshold: Option<f32>) -> Vec<(bool, Vec<(f32, f32)>)> {
    let mut out: Vec<(bool, Vec<(f32, f32)>)> = Vec::new();
    let mut cur: Vec<(f32, f32)> = Vec::new();
    let mut cur_hot = false;
    let mut prev: Option<(f32, f32, f32)> = None;
    let above = |v: f32| threshold.is_some_and(|t| v > t);
    for p in pts {
        let Some(p) = *p else {
            if !cur.is_empty() {
                out.push((cur_hot, std::mem::take(&mut cur)));
            }
            prev = None;
            continue;
        };
        match prev {
            Some(q) if above(p.2) != cur_hot => {
                let t = threshold.unwrap_or(0.0);
                let f = if p.2 != q.2 { ((t - q.2) / (p.2 - q.2)).clamp(0.0, 1.0) } else { 0.0 };
                let cross = (q.0 + (p.0 - q.0) * f, q.1 + (p.1 - q.1) * f);
                cur.push(cross);
                out.push((cur_hot, std::mem::take(&mut cur)));
                cur_hot = above(p.2);
                cur.push(cross);
                cur.push((p.0, p.1));
            }
            Some(_) => cur.push((p.0, p.1)),
            None => {
                cur_hot = above(p.2);
                cur.push((p.0, p.1));
            }
        }
        prev = Some(p);
    }
    if !cur.is_empty() {
        out.push((cur_hot, cur));
    }
    out
}

impl Widget for LineChart {
    type Out = ();

    fn layout(&mut self, cx: &mut LayoutCx, rect: RectP) {
        self.rect = rect;
        self.plot = rect;
        if self.main() && self.labels.is_some() {
            self.plot.b = rect.b - cx.px(LABEL_GAP) - cx.px(TypeRole::Small.spec().line);
        }
        if !self.main() {
            return;
        }
        let value = match self.readout.and_then(|(a, _)| self.texts(a)) {
            Some((when, what)) => Text::from(format!("{what}, {when}")), // lint: not UI, joins the caller's texts
            None => self.value_text.clone(),
        };
        cx.push(
            Node::new(self.node_id(), Role::Image, rect)
                .focus(Focusable::Tab)
                .label(self.name.clone())
                .value(NodeValue::Text(value)),
        );
    }

    fn paint(&self, cx: &mut PaintCx) {
        if self.rect.is_empty() || self.plot.is_empty() || !cx.visible(self.rect) {
            return;
        }
        let c = cx.tokens().color.clone();
        let hc = cx.tokens().high_contrast;
        let max = self.scale_max();
        if self.main() {
            self.paint_grid(cx, &c, hc);
        }
        if !hc {
            self.paint_areas(cx, max);
        }
        let plot = self.plot;
        cx.with_clip(plot, &mut |cx| self.paint_lines(cx, &c, hc, max));
        if self.main() {
            if let Some(age) = self.shown(cx) {
                // Nothing leaves the chart's rect, so a new sample's damage is the whole of what changes.
                cx.with_clip(self.rect, &mut |cx| self.paint_readout(cx, &c, hc, age, max));
            }
            if cx.focused(self.node_id()) {
                cx.focus_ring(plot, cx.px(4), true);
            }
        }
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Option<()> {
        if !self.main() {
            return None;
        }
        let node = self.node_id();
        match ev {
            Event::PointerMove { pos, .. } if cx.target() == Some(node) => {
                if self.plot.contains(*pos) {
                    let age = SAMPLES - 1 - self.slot_at(pos.x);
                    if self.readout != Some((age, Source::Pointer)) {
                        self.readout = Some((age, Source::Pointer));
                        cx.damage(self.rect);
                        // The node says what the read-out says.
                        cx.relayout_nodes();
                    }
                } else if matches!(self.readout, Some((_, Source::Pointer))) {
                    self.readout = None;
                    cx.damage(self.rect);
                    cx.relayout_nodes();
                }
                None
            }
            Event::PointerLeave => {
                if matches!(self.readout, Some((_, Source::Pointer))) {
                    self.readout = None;
                    cx.damage(self.rect);
                    cx.relayout_nodes();
                }
                None
            }
            Event::FocusIn(FocusReason::Keyboard) if cx.target() == Some(node) => {
                self.move_to(cx, 0);
                None
            }
            Event::FocusOut => {
                if matches!(self.readout, Some((_, Source::Keys))) {
                    self.readout = None;
                    cx.damage(self.rect);
                }
                None
            }
            Event::Key { key, down: true, mods, .. } if cx.target() == Some(node) => {
                // Chords belong to the application.
                if mods.ctrl() || mods.alt() || mods.win() {
                    return None;
                }
                let age = self.readout.map_or(0, |r| r.0);
                let to = match *key {
                    Key::LEFT => age + 1,
                    Key::RIGHT => age.saturating_sub(1),
                    Key::PAGE_UP => age + 10,
                    Key::PAGE_DOWN => age.saturating_sub(10),
                    Key::HOME => self.oldest_age(),
                    Key::END => 0,
                    Key::ESC => {
                        self.readout?;
                        self.readout = None;
                        cx.damage(self.rect);
                        cx.relayout_nodes();
                        cx.consume();
                        return Some(());
                    }
                    _ => return None,
                };
                cx.consume();
                self.move_to(cx, to.min(self.oldest_age()));
                Some(())
            }
            _ => None,
        }
    }

    fn preferred(&mut self, cx: &mut LayoutCx) -> SizeP {
        if self.main() {
            SizeP { w: cx.px(240), h: cx.px(120) }
        } else {
            SizeP { w: cx.px(92), h: cx.px(40) }
        }
    }
}

/// One cell of a grid of small multiples.
pub struct MultiCell {
    /// Top left, Small Ink 3 ("P0").
    pub label: Text,
    /// Top right, Small Ink 2 (the figure now: "42 %").
    pub value: Text,
    /// The trace; the last 60 samples are shown.
    pub values: Vec<f32>,
    /// What a screen reader says of the cell ("Logical processor 5: 92 %").
    pub name: Text,
}

/// The height of a cell and the gap between cells, logical px.
const CELL_H: i32 = 54;
const CELL_GAP: i32 = 8;

/// A grid of small traces: each cell is a label, a figure and a one pixel line in the hue of the grid; the stretch over
/// the threshold, and the figure when the newest sample is over it, take the attention colour. Painted in one pass.
pub struct SmallMultiples {
    id: WidgetId,
    ink: Ink,
    columns: usize,
    max: f32,
    threshold: Option<f32>,
    cells: Vec<MultiCell>,
    rect: RectP,
}

impl SmallMultiples {
    /// A grid of 0 to 100 traces in `ink`, `columns` wide.
    pub fn new(id: WidgetId, ink: Ink, columns: usize) -> SmallMultiples {
        SmallMultiples {
            id,
            ink,
            columns: columns.max(1),
            max: 100.0,
            threshold: None,
            cells: Vec::new(),
            rect: RectP::EMPTY,
        }
    }

    pub fn set_columns(&mut self, columns: usize) {
        self.columns = columns.max(1);
    }

    pub fn set_threshold(&mut self, threshold: Option<f32>) {
        self.threshold = threshold;
    }

    /// The value at the top of every cell.
    pub fn set_max(&mut self, max: f32) {
        self.max = max;
    }

    pub fn set(&mut self, cells: Vec<MultiCell>) {
        self.cells = cells;
    }

    /// `set`, and damages the grid's rect.
    pub fn update(&mut self, cx: &mut EventCx, cells: Vec<MultiCell>) {
        self.set(cells);
        cx.damage(self.rect);
    }

    pub fn rows(&self) -> usize {
        self.cells.len().div_ceil(self.columns)
    }

    /// The height the grid needs, physical px.
    pub fn height(&self, cx: &LayoutCx) -> i32 {
        let rows = self.rows() as i32;
        if rows == 0 {
            0
        } else {
            rows * cx.px(CELL_H) + (rows - 1) * cx.px(CELL_GAP)
        }
    }

    /// The rect of cell `i` for a grid at `rect`, `gap` and `height` in physical px.
    pub fn cell_rect(rect: RectP, columns: usize, i: usize, gap: i32, height: i32) -> RectP {
        let columns = columns.max(1) as i32;
        let (col, row) = (i as i32 % columns, i as i32 / columns);
        let w = rect.w() + gap;
        let l = rect.l + col * w / columns;
        let r = rect.l + (col + 1) * w / columns - gap;
        let t = rect.t + row * (height + gap);
        RectP { l, t, r, b: t + height }
    }

    fn cell(&self, cx: &PaintCx, i: usize) -> RectP {
        Self::cell_rect(self.rect, self.columns, i, cx.px(CELL_GAP), cx.px(CELL_H))
    }
}

impl Widget for SmallMultiples {
    type Out = ();

    fn layout(&mut self, cx: &mut LayoutCx, rect: RectP) {
        self.rect = rect;
        let (gap, h) = (cx.px(CELL_GAP), cx.px(CELL_H));
        for (i, cell) in self.cells.iter().enumerate() {
            let r = Self::cell_rect(rect, self.columns, i, gap, h);
            cx.push(Node::new(NodeId::new(self.id, i as u32), Role::Image, r).label(cell.name.clone()));
        }
    }

    fn paint(&self, cx: &mut PaintCx) {
        if self.rect.is_empty() || !cx.visible(self.rect) {
            return;
        }
        let c = cx.tokens().color.clone();
        let hc = cx.tokens().high_contrast;
        let (radius, one) = (cx.px(4), cx.px(1));
        let line = cx.px(TypeRole::Small.spec().line);
        let (padx, pady) = (cx.px(6), cx.px(3));
        let hue = if hc { c.fg_primary } else { self.ink };
        let rim = if hc { c.fg_primary } else { Ink::white(20) };
        for (i, cell) in self.cells.iter().enumerate() {
            let r = self.cell(cx, i);
            if !cx.visible(r) {
                continue;
            }
            cx.stroke(r, radius, one, rim);
            let win = window(&cell.values);
            let newest_hot = win.iter().rev().find_map(|v| *v).is_some_and(|v| self.threshold.is_some_and(|t| v > t));
            let row = RectP { l: r.l + padx, t: r.t + pady, r: r.r - padx, b: r.t + pady + line };
            cx.text_in(&cell.label, TypeRole::Small, row, Align::Start, Trim::End, c.fg_tertiary);
            if newest_hot {
                semibold(cx, &cell.value, TypeRole::Small, 600, row, c.accent_attention);
            } else {
                cx.text_in(&cell.value, TypeRole::Small, row, Align::End, Trim::End, c.fg_secondary);
            }
            let inner = r.inset(one, one);
            let (top, bottom) = (r.t + pady + line + one, r.b - cx.px(4));
            let step = (inner.w() - 1).max(1) as f32 / (SAMPLES - 1) as f32;
            let y_of = |v: f32| {
                let q = if self.max > 0.0 { (v / self.max).clamp(0.0, 1.0) } else { 0.0 };
                bottom as f32 - 0.5 - q * (bottom - top - 1).max(0) as f32
            };
            let pts: Vec<Option<(f32, f32, f32)>> = win
                .iter()
                .enumerate()
                .map(|(k, v)| v.map(|v| (inner.l as f32 + 0.5 + k as f32 * step, y_of(v), v)))
                .collect();
            cx.with_clip(inner, &mut |cx| {
                for (hot, run) in split_by_threshold(&pts, self.threshold) {
                    cx.polyline(&run, 1.0, if hot { c.accent_attention } else { hue }, None);
                }
            });
        }
    }

    fn event(&mut self, _cx: &mut EventCx, _ev: &Event) -> Option<()> {
        None
    }

    fn preferred(&mut self, cx: &mut LayoutCx) -> SizeP {
        SizeP { w: cx.px(240), h: self.height(cx) }
    }
}

/// The 60 slots of a trace (see Stored::window).
fn window(values: &[f32]) -> [Option<f32>; SAMPLES] {
    let mut out = [None; SAMPLES];
    let shown = &values[values.len().saturating_sub(SAMPLES)..];
    let first = SAMPLES - shown.len();
    for (i, v) in shown.iter().enumerate() {
        out[first + i] = (!v.is_nan()).then_some(*v);
    }
    out
}

/// Text of a role at another weight, right-aligned in `r`.
fn semibold(cx: &mut PaintCx, s: &str, role: TypeRole, weight: u16, r: RectP, ink: Ink) {
    let (scale, ts) = (cx.scale(), cx.tokens().text_scale);
    let font = cx.res.text.font(role, Some(weight), scale, ts);
    let opts = LayoutOpts { max_width: Some(r.w().max(0)), trim: Trim::End, wrap: false };
    let l = cx.res.text.layout(s, font, &opts);
    let at = PointP { x: r.r - l.width, y: r.t + (r.h() - l.height) / 2 };
    cx.text(&l, at, ink);
}
