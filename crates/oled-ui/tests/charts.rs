//! The 1.9.0 line charts through the Harness: scale, threshold, read-out (pointer and keys), high contrast, the grid of
//! small multiples. Geometry is the documented one: sample k of 60 sits at plot.l + 0.5 + k * (width - 1) / 59.

use oled_ui::command::CommandTable;
use oled_ui::cx::{EventCx, LayoutCx, PaintCx};
use oled_ui::event::{Event, Reply};
use oled_ui::geom::{PointL, RectP, SizeL, SizeP};
use oled_ui::harness::{Harness, Image};
use oled_ui::host::AppMsg;
use oled_ui::node::{Text, WidgetId};
use oled_ui::screen::{Screen, Widget};
use oled_ui::theme::{HcColors, Ink, SysOverlay, ThemeSpec, Tokens};
use oled_ui::widgets::line_chart::{chip_rect, rate_max, SAMPLES};
use oled_ui::widgets::{ChartStyle, LineChart, LineScale, LineSeries, MultiCell, SmallMultiples};

const BLUE: Ink = Ink::solid(0x4E, 0xA4, 0xE8);
const SIZE: SizeL = SizeL { w: 336, h: 160 };

struct Rig {
    chart: LineChart,
    values: Vec<Vec<f32>>,
    cmds: CommandTable,
}

impl Rig {
    fn new(style: ChartStyle, scale: LineScale, values: Vec<Vec<f32>>) -> Rig {
        let mut chart = LineChart::new(WidgetId(1), Text::from("CPU"), style, scale);
        let ink = [BLUE, Ink::solid(0xD4, 0x5A, 0x92)];
        let area = [true, false];
        let series: Vec<LineSeries> = values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let s = LineSeries::new(v, ink[i % 2]);
                if area[i % 2] {
                    s.with_area()
                } else {
                    s.dashed()
                }
            })
            .collect();
        chart.set(&series);
        chart.set_value_text(Text::from("34 %"));
        chart.set_readout(|age, v| (format!("{age} samples ago"), format!("{:.0} %", v[0])));
        Rig { chart, values, cmds: CommandTable::new() }
    }
}

impl Screen for Rig {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        self.chart.layout(cx, RectP::wh(cx.px(8), cx.px(8), cx.px(320), cx.px(144)));
        avail
    }

    fn paint(&self, cx: &mut PaintCx) {
        self.chart.paint(cx);
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        self.chart.event(cx, ev);
        Reply::None
    }

    fn data(&mut self, cx: &mut EventCx, msg: AppMsg) -> Reply {
        if let Ok(v) = msg.downcast::<Vec<f32>>() {
            self.values[0] = *v;
            let series = [LineSeries::new(&self.values[0], BLUE).with_area()];
            self.chart.update(cx, &series);
        }
        Reply::None
    }

    fn commands(&self) -> &CommandTable {
        &self.cmds
    }
}

fn ramp() -> Vec<f32> {
    (0..60).map(|i| 10.0 + i as f32 * 1.5).collect()
}

fn harness(r: Rig, dpi: u32) -> Harness<Rig> {
    Harness::new(r, SIZE, dpi, Tokens::oled())
}

fn rgb(p: u32) -> (u32, u32, u32) {
    ((p >> 16) & 255, (p >> 8) & 255, p & 255)
}

fn at(img: &Image, x: i32, y: i32) -> u32 {
    img.px[(y * img.w as i32 + x) as usize]
}

/// The window position of sample `k` at value `v` of `max` for a plot.
fn spot(plot: RectP, k: usize, v: f32, max: f32) -> (i32, i32) {
    let x = plot.l as f32 + 0.5 + k as f32 * (plot.w() - 1) as f32 / 59.0;
    let y = plot.b as f32 - 0.5 - v / max * (plot.h() - 1) as f32;
    (x.floor() as i32, y.floor() as i32)
}

fn px_x(h: &Harness<Rig>, k: usize) -> i32 {
    spot(h.screen().chart.plot(), k, 0.0, 100.0).0
}

#[test]
fn a_rate_scale_rounds_up_to_one_two_or_five() {
    for (peak, floor, want) in [
        (0.3, 1.0, 1.0),
        (1.0, 1.0, 1.0),
        (1.1, 1.0, 2.0),
        (2.0, 1.0, 2.0),
        (2.1, 1.0, 5.0),
        (5.0, 1.0, 5.0),
        (5.1, 1.0, 10.0),
        (12.4, 1.0, 20.0),
        (99.0, 1.0, 100.0),
        (100.0, 1.0, 100.0),
        (101.0, 1.0, 200.0),
        (3.0, 8.0, 8.0),
        (0.0, 1.0, 1.0),
        (f32::NAN, 1.0, 1.0),
        (0.0004, 0.0001, 0.0005),
    ] {
        let got = rate_max(peak, floor);
        assert!((got - want).abs() <= want * 1e-5, "peak {peak} floor {floor}: {got} not {want}");
    }
}

#[test]
fn the_scale_changes_only_when_the_rounded_value_does() {
    let mut c = LineChart::new(WidgetId(1), Text::from("Net"), ChartStyle::Main, LineScale::Rate { floor: 1.0 });
    let mut seen = Vec::new();
    for peak in [11.0f32, 12.0, 15.0, 19.0, 20.0, 21.0, 49.0, 50.0, 51.0, 3.0] {
        let v = [0.5, peak, 1.0];
        c.set(&[LineSeries::new(&v, BLUE)]);
        seen.push(c.scale_max());
    }
    assert_eq!(seen, [20.0, 20.0, 20.0, 20.0, 20.0, 50.0, 50.0, 50.0, 100.0, 5.0]);
    // Every series counts, and only the last 60 samples.
    let old = [900.0f32; 1].into_iter().chain([1.0; 60]).collect::<Vec<f32>>();
    let b = [7.0f32, f32::NAN];
    c.set(&[LineSeries::new(&old, BLUE), LineSeries::new(&b, BLUE)]);
    assert_eq!(c.scale_max(), 10.0);
    let p = LineChart::new(WidgetId(2), Text::from("CPU"), ChartStyle::Main, LineScale::Percent);
    assert_eq!(p.scale_max(), 100.0);
}

#[test]
fn the_main_grid_has_its_alphas() {
    let mut h = harness(Rig::new(ChartStyle::Main, LineScale::Percent, vec![vec![]]), 96);
    let img = h.render();
    let plot = h.screen().chart.plot();
    let rows: Vec<i32> = (plot.t..plot.b).filter(|y| (at(&img, plot.l + 2, *y) & 0xFF) > 0).collect();
    let alphas: Vec<u32> = rows.iter().map(|y| at(&img, plot.l + 2, *y) & 0xFF).collect();
    assert_eq!(alphas, [18, 18, 18, 51], "25, 50 and 75 % and the baseline: {rows:?}");
    assert_eq!(*rows.last().unwrap(), plot.b - 1);
    let x = px_x(&h, 49);
    let y = plot.t + 3;
    assert_eq!(at(&img, x, y) & 0xFF, 9, "a vertical every 10 samples");
    assert_eq!(at(&img, px_x(&h, 48), y) & 0xFF, 0);
    // No frame: the plot's left and right columns carry the lines but no vertical.
    assert_eq!(at(&img, plot.l, plot.t + 3) & 0xFF, 0);
    assert_eq!(at(&img, plot.r - 1, plot.t + 3) & 0xFF, 0);
}

#[test]
fn the_corner_labels_come_from_the_caller() {
    let mut r = Rig::new(ChartStyle::Main, LineScale::Percent, vec![ramp()]);
    r.chart.set_labels(|m| format!("{m:.0} %"), Text::from("60 s ago"), Text::from("now"));
    let mut h = harness(r, 96);
    let img = h.render();
    let plot = h.screen().chart.plot();
    assert_eq!(plot.b, 8 + 144 - 4 - 14, "the labels sit below the plot, 4 px out");
    assert_eq!(img.text_rects.len(), 3);
    let top = img.text_rects.iter().find(|t| t.t < plot.t + 10).unwrap();
    assert_eq!(top.r, plot.r, "the maximum is at the top right");
    let mut low: Vec<&RectP> = img.text_rects.iter().filter(|t| t.t >= plot.b + 4).collect();
    low.sort_by_key(|t| t.l);
    assert_eq!((low[0].l, low[1].r), (plot.l, plot.r), "oldest at the left, newest at the right");
}

#[test]
fn the_stretch_above_the_threshold_is_attention_and_the_area_keeps_its_hue() {
    let mut r = Rig::new(ChartStyle::Main, LineScale::Percent, vec![ramp()]);
    r.chart.set_threshold(Some(60.0));
    let mut h = harness(r, 96);
    let img = h.render();
    let plot = h.screen().chart.plot();
    // The ramp crosses 60 at sample 33.3. The line at sample 50 (value 85) is attention, at sample 10 (25) the hue.
    let lit = |k: usize, v: f32| {
        let (x, y) = spot(plot, k, v, 100.0);
        (y - 2..=y + 2).map(|yy| rgb(at(&img, x, yy))).max_by_key(|c| c.0 + c.1 + c.2).unwrap()
    };
    let hot = lit(50, 85.0);
    assert!(hot.0 > 200 && hot.2 < 80, "attention orange: {hot:?}");
    let cool = lit(10, 25.0);
    assert!(cool.2 > 150 && cool.0 < 120, "the hue: {cool:?}");
    // The area under the hot stretch is still the hue.
    let (x, y) = spot(plot, 50, 85.0, 100.0);
    let below = rgb(at(&img, x, y + 20));
    assert!(below.2 > below.0 && below.2 > 10, "area in the hue: {below:?}");
}

#[test]
fn a_series_never_over_the_threshold_has_no_attention_pixel() {
    let mut r = Rig::new(ChartStyle::Main, LineScale::Percent, vec![ramp()]);
    r.chart.set_threshold(Some(99.0));
    let mut h = harness(r, 96);
    let img = h.render();
    let bad: Vec<(usize, (u32, u32, u32))> = img
        .px
        .iter()
        .enumerate()
        .filter(|(_, p)| rgb(**p).0 > rgb(**p).2 + 4)
        .map(|(i, p)| (i, rgb(*p)))
        .take(5)
        .collect();
    assert!(bad.is_empty(), "orange: {bad:?} width {}", img.w);
}

#[test]
fn the_newest_sample_is_at_the_right_edge_and_a_gap_is_empty() {
    let mut v = vec![50.0f32; 60];
    v[30..40].fill(f32::NAN);
    let mut h = harness(Rig::new(ChartStyle::Spark, LineScale::Percent, vec![v]), 96);
    let img = h.render();
    let plot = h.screen().chart.plot();
    let (xr, yr) = spot(plot, 59, 50.0, 100.0);
    assert_eq!(xr, plot.r - 1, "the newest sample is the last column");
    assert!(rgb(at(&img, xr - 1, yr)).2 > 150, "the line reaches the right edge");
    let (xg, yg) = spot(plot, 34, 50.0, 100.0);
    for y in yg - 3..=yg + 3 {
        assert_eq!(at(&img, xg, y) & 0xFF, 0, "no line in the gap (row {y})");
    }
    assert!(at(&img, plot.l, yg) & 0xFF > 100, "the first sample is on the first column");
}

#[test]
fn fewer_than_sixty_samples_fill_from_the_right() {
    let mut h = harness(Rig::new(ChartStyle::Spark, LineScale::Percent, vec![vec![50.0; 10]]), 96);
    let img = h.render();
    let plot = h.screen().chart.plot();
    let (_, y) = spot(plot, 59, 50.0, 100.0);
    assert!((y - 2..=y + 2).all(|yy| at(&img, plot.l + 20, yy) & 0xFF == 0), "nothing on the left");
    assert!((y - 2..=y + 2).any(|yy| at(&img, plot.r - 10, yy) & 0xFF > 100));
}

#[test]
fn a_sparkline_is_decorative() {
    let mut h = harness(Rig::new(ChartStyle::Spark, LineScale::Percent, vec![vec![]]), 96);
    let img = h.render();
    assert!(!h.a11y_dump().contains("Image"), "{}", h.a11y_dump());
    assert!(img.text_rects.is_empty());
    let plot = h.screen().chart.plot();
    h.hover(PointL { x: plot.l + 50, y: plot.t + 40 });
    assert_eq!(h.screen().chart.readout_age(), None, "no read-out on a sparkline");
    // No grid: a row away from the line is empty.
    assert_eq!(at(&img, plot.l + 2, plot.b - 1) & 0xFF, 0);
}

#[test]
fn the_pointer_snaps_to_the_nearest_sample() {
    let mut r = Rig::new(ChartStyle::Main, LineScale::Percent, vec![ramp()]);
    r.chart.set_labels(|m| format!("{m}"), Text::from("a"), Text::from("b"));
    let mut h = harness(r, 96);
    let plot = h.screen().chart.plot();
    let step = (plot.w() - 1) as f32 / 59.0;
    for k in [0usize, 1, 17, 30, 58, 59] {
        let x = plot.l + (0.5 + k as f32 * step) as i32;
        h.hover(PointL { x, y: plot.t + 40 });
        assert_eq!(h.screen().chart.readout_age(), Some(59 - k), "on sample {k}");
    }
    // Between two samples: the nearer one.
    let x = plot.l + (0.5 + 20.0 * step + step * 0.3) as i32;
    h.hover(PointL { x, y: plot.t + 40 });
    assert_eq!(h.screen().chart.readout_age(), Some(39));
    let x = plot.l + (0.5 + 20.0 * step + step * 0.7) as i32;
    h.hover(PointL { x, y: plot.t + 40 });
    assert_eq!(h.screen().chart.readout_age(), Some(38));
    // Outside the plot (the label strip): hidden.
    h.hover(PointL { x, y: plot.b + 8 });
    assert_eq!(h.screen().chart.readout_age(), None);
}

#[test]
fn the_keys_move_the_read_out() {
    let mut h = harness(Rig::new(ChartStyle::Main, LineScale::Percent, vec![ramp()]), 96);
    h.key("Tab");
    assert_eq!(h.screen().chart.readout_age(), Some(0), "keyboard focus shows the newest sample");
    let mut seq = Vec::new();
    for key in ["Right", "Left", "Left", "PageUp", "PageDown", "PageDown", "Home", "Left", "End", "Right", "Esc", "Esc"]
    {
        h.key(key);
        seq.push(h.screen().chart.readout_age());
    }
    assert_eq!(
        seq,
        [Some(0), Some(1), Some(2), Some(12), Some(2), Some(0), Some(59), Some(59), Some(0), Some(0), None, None]
    );
    h.key("Left");
    assert_eq!(h.screen().chart.readout_age(), Some(1), "after Esc the keys start from the newest again");
}

#[test]
fn the_read_out_draws_a_line_a_dot_and_a_chip() {
    let mut r = Rig::new(ChartStyle::Main, LineScale::Percent, vec![ramp()]);
    r.chart.show_readout(Some(31));
    let mut h = harness(r, 96);
    h.key("Tab");
    h.key("Home");
    for _ in 0..28 {
        h.key("Right");
    }
    assert_eq!(h.screen().chart.readout_age(), Some(31));
    let img = h.render();
    let plot = h.screen().chart.plot();
    let k = 28;
    let (x, y) = spot(plot, k, ramp()[k], 100.0);
    // The vertical line, white alpha 115 (away from the series).
    let top = at(&img, x, plot.t + 6);
    assert_eq!(top & 0xFF, 115, "line alpha");
    // The dot: black inside, the hue in its ring.
    assert_eq!(at(&img, x, y) & 0xFFFFFF, 0, "black inside the dot");
    let ring = rgb(at(&img, x, y + 3));
    assert!(ring.2 > 180 && ring.0 < 140, "the ring in the series hue: {ring:?}");
    // The chip sits to the right of the line, 8 px below the plot top, with its two lines.
    let chip_text: Vec<&RectP> = img.text_rects.iter().filter(|t| t.t >= plot.t + 8 && t.t < plot.t + 8 + 40).collect();
    assert_eq!(chip_text.len(), 2, "{:?}", img.text_rects);
    assert!(chip_text.iter().all(|t| t.l > x + 8), "right of the line: {chip_text:?} line at {x}");
    assert!(chip_text[0].t < chip_text[1].t, "age over value");
}

#[test]
fn the_chip_flips_left_at_the_right_edge() {
    let plot = RectP::wh(8, 8, 320, 120);
    let size = (70, 40);
    let near = chip_rect(100, plot, size, 8, 8);
    assert_eq!((near.l, near.t, near.w(), near.h()), (108, 16, 70, 40));
    let edge = chip_rect(plot.r - 1, plot, size, 8, 8);
    assert_eq!(edge.r, plot.r - 1 - 8, "left of the line");
    let tight = chip_rect(plot.r - 70 - 8, plot, size, 8, 8);
    assert_eq!(tight.l, plot.r - 70 - 8 + 8, "still fits at the right");
    let just = chip_rect(plot.r - 70 - 8 + 1, plot, size, 8, 8);
    assert!(just.r < plot.r - 70 - 8 + 1, "one px more and it flips");
    // In the picture: at the newest sample the chip text is left of the line.
    let mut r = Rig::new(ChartStyle::Main, LineScale::Percent, vec![ramp()]);
    r.chart.show_readout(Some(0));
    let mut h = harness(r, 96);
    h.key("Tab");
    let img = h.render();
    let x = px_x(&h, 59);
    let chip_text: Vec<&RectP> = img.text_rects.iter().filter(|t| t.t >= 16 && t.t < 60).collect();
    assert_eq!(chip_text.len(), 2);
    assert!(chip_text.iter().all(|t| t.r < x), "{chip_text:?} line at {x}");
}

#[test]
fn a_read_out_over_an_empty_stretch_shows_nothing() {
    let mut r = Rig::new(ChartStyle::Main, LineScale::Percent, vec![vec![40.0; 5]]);
    // The caller pins the read-out on an empty slot (the keys never go there).
    r.chart.show_readout(Some(30));
    let mut h = harness(r, 96);
    let img = h.render();
    assert!(img.text_rects.is_empty(), "no chip: {:?}", img.text_rects);
    let plot = h.screen().chart.plot();
    assert_eq!(at(&img, plot.l, plot.t + 2) & 0xFF, 0, "no line");
}

#[test]
fn the_read_out_keeps_its_age_while_samples_arrive() {
    let mut h = harness(Rig::new(ChartStyle::Main, LineScale::Percent, vec![ramp()]), 96);
    h.key("Tab");
    h.key("PageUp");
    assert_eq!(h.screen().chart.readout_age(), Some(10));
    let mut v = ramp();
    v.push(33.0);
    h.send(Box::new(v));
    assert_eq!(h.screen().chart.readout_age(), Some(10));
}

#[test]
fn the_node_is_named_and_says_what_the_read_out_says() {
    let mut h = harness(Rig::new(ChartStyle::Main, LineScale::Percent, vec![ramp()]), 96);
    h.assert_named();
    let dump = h.a11y_dump();
    assert!(dump.contains("Image") && dump.contains("CPU") && dump.contains("34 %"), "{dump}");
    h.key("Tab").key("Left");
    h.hover(PointL { x: 2, y: 2 });
    let dump = h.a11y_dump();
    assert!(dump.contains("1 samples ago"), "{dump}");
}

#[test]
fn the_focus_ring_surrounds_the_plot() {
    let mut h = harness(Rig::new(ChartStyle::Main, LineScale::Percent, vec![vec![]]), 96);
    let before = h.render();
    h.key("Tab");
    h.key("Esc");
    let after = h.render();
    let plot = h.screen().chart.plot();
    let row = plot.t + plot.h() / 2;
    assert_ne!(at(&before, plot.l + 1, row), at(&after, plot.l + 1, row), "the ring is inside the plot's left edge");
}

fn hc() -> Tokens {
    let hc = HcColors {
        window: (0, 0, 0),
        window_text: (255, 255, 255),
        highlight: (26, 235, 255),
        highlight_text: (0, 0, 0),
        gray_text: (63, 242, 63),
    };
    Tokens::resolve(&ThemeSpec::oled(), &SysOverlay { high_contrast: Some(hc), ..SysOverlay::none() })
}

#[test]
fn high_contrast_has_no_hue_no_area_and_a_highlight_dot() {
    let mut r = Rig::new(ChartStyle::Main, LineScale::Percent, vec![ramp()]);
    r.chart.show_readout(Some(31));
    let mut h = Harness::new(r, SIZE, 96, hc());
    h.key("Tab");
    h.key("Home");
    for _ in 0..28 {
        h.key("Right");
    }
    let img = h.render();
    let plot = h.screen().chart.plot();
    let allowed = [(0, 0, 0), (255, 255, 255), (26, 235, 255)];
    for p in &img.px {
        let c = rgb(*p);
        let grey = c.0 == c.1 && c.1 == c.2;
        // Edges blend the system colours into the black: c = a * white + b * Highlight, a + b <= 1.
        let b = (c.2 as f32 - c.1 as f32) / 20.0;
        let a = (c.0 as f32 - 26.0 * b) / 255.0;
        let mix = a >= -0.02 && b >= -0.02 && a + b <= 1.02 && (255.0 * a + 235.0 * b - c.1 as f32).abs() <= 10.0;
        assert!(grey || allowed.contains(&c) || mix, "a colour that is not a system colour: {c:?}");
    }
    let k = 28;
    let (x, y) = spot(plot, k, ramp()[k], 100.0);
    assert_eq!(rgb(at(&img, x, y + 3)), (26, 235, 255), "the ring is Highlight");
    assert_eq!(at(&img, x, y) & 0xFFFFFF, 0, "Window inside");
    assert_eq!(rgb(at(&img, x, plot.t + 6)), (255, 255, 255), "the line is WindowText");
    // No area: below the line, away from the read-out, nothing.
    let (bx, by) = spot(plot, 10, ramp()[10], 100.0);
    assert_eq!(at(&img, bx + 4, by + 15) & 0xFFFFFF, 0);
}

#[test]
fn a_new_sample_changes_the_chart_rect_only() {
    let mut h = harness(Rig::new(ChartStyle::Main, LineScale::Percent, vec![ramp()]), 96);
    let before = h.render();
    let mut v = ramp();
    v.push(80.0);
    h.send(Box::new(v));
    let after = h.render();
    let rect = h.screen().chart.rect();
    let mut changed = 0;
    for y in 0..before.h as i32 {
        for x in 0..before.w as i32 {
            if at(&before, x, y) != at(&after, x, y) {
                changed += 1;
                assert!(rect.contains(oled_ui::geom::PointP { x, y }), "{x},{y} is outside the chart");
            }
        }
    }
    assert!(changed > 0);
}

fn cells(n: usize, hot: usize) -> Vec<MultiCell> {
    (0..n)
        .map(|i| {
            let level = if i == hot { 95.0 } else { 40.0 };
            MultiCell {
                label: Text::from(format!("P{i}")),
                value: Text::from(format!("{level:.0} %")),
                values: vec![level; 60],
                name: Text::from(format!("Logical processor {i}: {level:.0} %")),
            }
        })
        .collect()
}

struct Grid {
    g: SmallMultiples,
    cmds: CommandTable,
}

impl Screen for Grid {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        let h = self.g.height(cx);
        self.g.layout(cx, RectP::wh(cx.px(8), cx.px(8), cx.px(480), h));
        avail
    }

    fn paint(&self, cx: &mut PaintCx) {
        self.g.paint(cx);
    }

    fn event(&mut self, _: &mut EventCx, _: &Event) -> Reply {
        Reply::None
    }

    fn commands(&self) -> &CommandTable {
        &self.cmds
    }
}

#[test]
fn the_grid_has_its_columns_rows_and_gaps() {
    let rect = RectP::wh(10, 20, 840, 200);
    let mut seen = Vec::new();
    for i in 0..16 {
        seen.push(SmallMultiples::cell_rect(rect, 8, i, 8, 54));
    }
    assert_eq!((seen[0].l, seen[0].t, seen[0].h()), (10, 20, 54));
    assert_eq!(seen[7].r, rect.r, "the last column ends at the right edge");
    assert_eq!(seen[8].t, 20 + 54 + 8, "the second row is 8 below");
    for row in seen.chunks(8) {
        for w in row.windows(2) {
            assert_eq!(w[1].l - w[0].r, 8, "8 apart");
        }
    }
    assert!(seen.iter().all(|c| (c.w() - seen[0].w()).abs() <= 1));
    let four = SmallMultiples::cell_rect(rect, 4, 5, 8, 54);
    assert_eq!((four.t, four.l > rect.l), (20 + 62, true), "4 columns: cell 5 is in row 1");
}

#[test]
fn a_cell_over_the_threshold_turns_attention_and_the_others_stay_calm() {
    let mut g = SmallMultiples::new(WidgetId(5), BLUE, 4);
    g.set_threshold(Some(90.0));
    g.set(cells(8, 5));
    let mut h = Harness::new(Grid { g, cmds: CommandTable::new() }, SizeL { w: 496, h: 140 }, 96, Tokens::oled());
    let img = h.render();
    let orange = |r: RectP| {
        img.crop(r).px.iter().filter(|p| rgb(**p).0 > 200 && rgb(**p).2 < 80 && rgb(**p).0 > rgb(**p).1 + 60).count()
    };
    let rect = RectP::wh(8, 8, 480, 124);
    let cell = |i| SmallMultiples::cell_rect(rect, 4, i, 8, 54);
    assert!(orange(cell(5)) > 40, "cell 5 is hot: {}", orange(cell(5)));
    for i in [0, 1, 4, 7] {
        assert_eq!(orange(cell(i)), 0, "cell {i} is calm");
    }
    // One line in the hue in every cell, no area: the pixel under the line is empty.
    let c = cell(0);
    let blue = img.crop(c).px.iter().filter(|p| rgb(**p).2 > 60 && rgb(**p).2 > rgb(**p).0 + 25).count();
    assert!(blue >= c.w() as usize - 12, "a line across the cell: {blue}");
    let under = at(&img, c.l + c.w() / 2, c.b - 2);
    assert_eq!(under & 0xFFFFFF, 0, "no area under the line");
    // The rim, white alpha 20, in the corner-free middle of the top edge.
    assert_eq!(at(&img, c.l + c.w() / 2, c.t) & 0xFF, 20);
}

#[test]
fn every_cell_is_named() {
    let mut g = SmallMultiples::new(WidgetId(5), BLUE, 4);
    g.set(cells(6, 99));
    let h = Harness::new(Grid { g, cmds: CommandTable::new() }, SizeL { w: 496, h: 140 }, 96, Tokens::oled());
    let dump = h.a11y_dump();
    for i in 0..6 {
        assert!(dump.contains(&format!("Logical processor {i}: 40 %")), "{dump}");
    }
    assert_eq!(dump.matches("Image").count(), 6);
    assert_eq!(SAMPLES, 60);
}

#[test]
fn the_grid_is_the_same_at_every_dpi_in_cells() {
    for dpi in [96, 120, 144, 192] {
        let mut g = SmallMultiples::new(WidgetId(5), BLUE, 8);
        g.set(cells(16, 3));
        let mut h = Harness::new(Grid { g, cmds: CommandTable::new() }, SizeL { w: 496, h: 140 }, dpi, Tokens::oled());
        let img = h.render();
        assert_eq!(img.w as i32, 496 * dpi as i32 / 96);
    }
}
