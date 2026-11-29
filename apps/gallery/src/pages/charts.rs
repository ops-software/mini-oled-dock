//! The charts page (K4.1): the strips and the area chart of the tasks app's headers, drawn from fixed data so the
//! pictures never change: a quiet trace, a lone spike, a noisy load past its threshold, two series and the narrow
//! widths the peak-keeping resampling is for. No hue but the attention colour past a threshold. Under them the line
//! charts of the Performance page: a percent chart with a threshold and its read-out, a two-series rate chart, the
//! sparklines in the four resource hues and a grid of 16 small traces.

use super::{s, Page};
use oled_ui::command::CommandTable;
use oled_ui::cx::{EventCx, LayoutCx, PaintCx};
use oled_ui::event::{Event, Reply};
use oled_ui::geom::{RectP, SizeL, SizeP};
use oled_ui::model::FgRole;
use oled_ui::node::{Text, WidgetId};
use oled_ui::screen::{Screen, Widget};
use oled_ui::strings::UiLang;
use oled_ui::theme::{Ink, Tokens, TypeRole};
use oled_ui::widgets::chart::{AreaChart, Series, Sparkline};
use oled_ui::widgets::line_chart::{ChartStyle, LineChart, LineScale, LineSeries, MultiCell, SmallMultiples};
use oled_ui::widgets::TextLabel;

const SIZE: SizeL = SizeL { w: 480, h: 1040 };

/// The resource hues, literal here: the gallery shows the kit, not the app's tokens.
const RES_CPU: Ink = Ink::solid(0x4E, 0xA4, 0xE8);
const RES_MEM: Ink = Ink::solid(0x91, 0x63, 0xD5);
const RES_DISK: Ink = Ink::solid(0x4C, 0xCB, 0x9A);
const RES_NET: Ink = Ink::solid(0xD4, 0x5A, 0x92);

/// A widget and where it goes, logical px.
struct Placed {
    w: Box<dyn Widget<Out = ()>>,
    rect: (i32, i32, i32, i32),
}

struct Charts {
    items: Vec<Placed>,
    commands: CommandTable,
}

impl Charts {
    fn add<W: Widget<Out = ()> + 'static>(&mut self, w: W, rect: (i32, i32, i32, i32)) {
        self.items.push(Placed { w: Box::new(w), rect });
    }
}

impl Screen for Charts {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        for p in &mut self.items {
            let (x, y, w, h) = p.rect;
            p.w.layout(cx, RectP::wh(cx.px(x), cx.px(y), cx.px(w), cx.px(h)));
        }
        avail
    }

    fn paint(&self, cx: &mut PaintCx) {
        for p in &self.items {
            p.w.paint(cx);
        }
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        for p in &mut self.items {
            p.w.event(cx, ev);
        }
        Reply::None
    }

    fn commands(&self) -> &CommandTable {
        &self.commands
    }
}

/// A repeatable pseudo-random value in 0..100 (no clock, no entropy: the page must render the same every time).
fn noise(i: u32) -> f32 {
    let x = i.wrapping_mul(2_654_435_761).rotate_left(13).wrapping_mul(40_503);
    (x >> 8) as f32 % 100.0
}

/// A smooth load that wanders between about 10 and 70, with a little noise.
fn load(n: u32) -> Vec<f32> {
    (0..n).map(|i| 40.0 + 25.0 * (i as f32 / 7.0).sin() + 8.0 * (i as f32 / 2.3).cos() + noise(i) / 25.0).collect()
}

fn heading(id: u32, text: Text, y: i32) -> (TextLabel, (i32, i32, i32, i32)) {
    (TextLabel::new(WidgetId(id), text, TypeRole::Section, FgRole::Secondary), (16, y, 440, 18))
}

/// The page: strips, an area chart and the narrow widths.
pub fn page(lang: UiLang) -> Option<Page> {
    let ink = Tokens::oled().color;
    let mut t = Charts { items: Vec::new(), commands: CommandTable::new() };
    let mut id = 0;
    let mut next = || {
        id += 1;
        WidgetId(id)
    };

    let (h, r) = heading(next().0, s(lang, "Strips", "Strisce"), 10);
    t.add(h, r);
    let quiet = vec![2.0f32; 60];
    let mut spike = vec![3.0f32; 60];
    spike[31] = 100.0;
    let busy: Vec<f32> = (0..60).map(noise).collect();
    let strips: [(&Vec<f32>, Option<f32>, Text); 3] = [
        (&quiet, None, s(lang, "Idle, 2 % for 60 s", "Inattivo, 2 % per 60 s")),
        (&spike, None, s(lang, "One spike of 100 % in the last 60 s", "Un picco al 100 % negli ultimi 60 s")),
        (&busy, Some(80.0), s(lang, "Busy, past 80 % now and then", "Occupato, oltre l'80 % a tratti")),
    ];
    for (i, (values, threshold, summary)) in strips.into_iter().enumerate() {
        let mut sp = Sparkline::new(next(), summary);
        sp.set(&[Series { values, ink: ink.fg_secondary }], 100.0, threshold);
        t.add(sp, (16 + 152 * i as i32, 34, 144, 24));
    }

    let (h, r) = heading(next().0, s(lang, "Area chart", "Grafico ad area"), 72);
    t.add(h, r);
    let cpu = load(120);
    let mem: Vec<f32> = (0..120).map(|i| 30.0 + i as f32 / 6.0).collect();
    let mut ch = AreaChart::new(
        next(),
        s(lang, "CPU 23 %, memory 31 % in the last 2 minutes", "CPU 23 %, memoria 31 % negli ultimi 2 minuti"),
    );
    ch.set(
        &[Series { values: &cpu, ink: ink.fg_secondary }, Series { values: &mem, ink: ink.fg_tertiary }],
        100.0,
        Some(60.0),
    );
    ch.set_labels(s(lang, "100 %", "100 %"), s(lang, "0", "0"));
    t.add(ch, (16, 96, 448, 112));

    let (h, r) =
        heading(next().0, s(lang, "Narrow, one spike in 10,000 samples", "Stretto, un picco in 10.000 campioni"), 220);
    t.add(h, r);
    let mut long = vec![0.0f32; 10_000];
    long[4_321] = 100.0;
    for (i, w) in [37, 120, 400].into_iter().enumerate() {
        let x = 16 + [0, 52, 184][i];
        let mut sp = Sparkline::new(next(), s(lang, "One spike among 10,000 samples", "Un picco fra 10.000 campioni"));
        sp.set(&[Series { values: &long, ink: ink.fg_secondary }], 100.0, None);
        t.add(sp, (x, 248, w.min(264), 24));
    }
    let (h, r) = heading(next().0, s(lang, "Trace (12 px)", "Traccia (12 px)"), 284);
    t.add(h, r);
    let trace = load(300);
    let mut sp = Sparkline::new(next(), s(lang, "CPU trace, 12 px", "Traccia CPU, 12 px")).trace(true);
    sp.set(&[Series { values: &trace, ink: ink.fg_primary }], 100.0, None);
    t.add(sp, (16, 308, 200, 12));
    line_charts(&mut t, lang, &mut id);
    Some(Page { name: "charts", size: SIZE, states: 1, screen: Box::new(t) })
}

/// A decimal figure with one decimal, comma in Italian.
fn one_decimal(v: f32, lang: UiLang) -> String {
    let s = format!("{v:.1}");
    if lang.italian {
        s.replace('.', ",")
    } else {
        s
    }
}

/// The line charts, from y 336 down: percent with a threshold and the read-out on, a rate chart with two series and the
/// read-out at the newest sample (the chip flips left), four sparklines and sixteen small traces.
fn line_charts(t: &mut Charts, lang: UiLang, id: &mut u32) {
    let mut next = || {
        *id += 1;
        WidgetId(*id)
    };
    let (h, r) = heading(
        next().0,
        s(lang, "Line chart, percent with a threshold", "Grafico a linee, percentuale con soglia"),
        336,
    );
    t.add(h, r);
    let cpu: Vec<f32> = (0..60).map(|i| 55.0 + 35.0 * (i as f32 / 8.0).sin() + noise(i) / 25.0).collect();
    let mut ch = LineChart::new(next(), s(lang, "CPU", "CPU"), ChartStyle::Main, LineScale::Percent);
    ch.set(&[LineSeries::new(&cpu, RES_CPU).with_area()]);
    ch.set_threshold(Some(80.0));
    ch.set_labels(|m| format!("{m:.0} %"), s(lang, "60 seconds ago", "60 secondi fa"), s(lang, "now", "adesso"));
    ch.set_value_text(s(lang, "34 %, peak 91 % in the last 60 seconds", "34 %, massimo 91 % negli ultimi 60 secondi"));
    let it = lang.italian;
    ch.set_readout(move |age, v| {
        let when = match (age, it) {
            (0, false) => "now".to_string(),
            (0, true) => "adesso".to_string(),
            (a, false) => format!("{a} seconds ago"),
            (a, true) => format!("{a} secondi fa"),
        };
        (when, format!("{:.0} %", v[0]))
    });
    ch.show_readout(Some(18));
    t.add(ch, (16, 360, 448, 150));

    let (h, r) = heading(next().0, s(lang, "Rate, received and sent", "Velocità, ricevuti e inviati"), 520);
    t.add(h, r);
    let down: Vec<f32> = (0..60).map(|i| 8.0 + 5.0 * (i as f32 / 6.0).sin() + noise(i + 7) / 40.0).collect();
    let up: Vec<f32> = (0..60).map(|i| 1.0 + 0.5 * (i as f32 / 4.0).cos() + noise(i + 3) / 200.0).collect();
    let mut net = LineChart::new(next(), s(lang, "Network", "Rete"), ChartStyle::Main, LineScale::Rate { floor: 1.0 });
    net.set(&[LineSeries::new(&down, RES_NET).with_area(), LineSeries::new(&up, RES_NET).dashed()]);
    net.set_labels(|m| format!("{m:.0} Mbit/s"), s(lang, "60 seconds ago", "60 secondi fa"), s(lang, "now", "adesso"));
    net.set_readout(move |age, v| {
        let when = match (age, it) {
            (0, false) => "now".to_string(),
            (0, true) => "adesso".to_string(),
            (a, false) => format!("{a} seconds ago"),
            (a, true) => format!("{a} secondi fa"),
        };
        (when, format!("↓ {} Mbit/s  ↑ {} Mbit/s", one_decimal(v[0], lang), one_decimal(v[1], lang)))
    });
    net.show_readout(Some(0));
    t.add(net, (16, 544, 448, 130));

    let (h, r) = heading(next().0, s(lang, "Sparklines", "Sparkline"), 684);
    t.add(h, r);
    for (i, hue) in [RES_CPU, RES_MEM, RES_DISK, RES_NET].into_iter().enumerate() {
        let v: Vec<f32> = (0..60)
            .map(|k| 40.0 + 30.0 * ((k + 9 * i) as f32 / 7.0).sin() + noise(k as u32 + i as u32) / 25.0)
            .collect();
        let mut sp = LineChart::new(next(), s(lang, "Sparkline", "Sparkline"), ChartStyle::Spark, LineScale::Percent);
        sp.set(&[LineSeries::new(&v, hue).with_area()]);
        t.add(sp, (16 + 112 * i as i32, 708, 100, 40));
    }

    let (h, r) = heading(next().0, s(lang, "Small multiples, 16 cells", "Piccoli grafici, 16 celle"), 758);
    t.add(h, r);
    let mut grid = SmallMultiples::new(next(), RES_CPU, 4);
    grid.set_threshold(Some(90.0));
    let cells = (0..16usize)
        .map(|i| {
            let mut v: Vec<f32> = (0..60)
                .map(|k| 35.0 + 20.0 * ((k + 5 * i) as f32 / 6.0).sin() + noise((k + i) as u32) / 30.0)
                .collect();
            if i == 5 {
                v[40..].iter_mut().enumerate().for_each(|(k, x)| *x = 82.0 + k as f32 / 2.0);
            }
            let now = *v.last().unwrap_or(&0.0);
            MultiCell {
                label: Text::from(format!("P{i}")),
                value: Text::from(format!("{now:.0} %")),
                name: Text::from(if it {
                    format!("Processore logico {i}: {now:.0} %")
                } else {
                    format!("Logical processor {i}: {now:.0} %")
                }),
                values: v,
            }
        })
        .collect();
    grid.set(cells);
    t.add(grid, (16, 782, 448, 240));
}

#[cfg(test)]
mod tests {
    use super::*;
    use oled_ui::harness::Harness;
    use oled_ui::strings::Lang;

    #[test]
    fn the_page_names_every_chart_in_both_languages() {
        for (lang, l) in [(UiLang::EN, Lang::En), (UiLang::IT, Lang::It)] {
            let p = page(lang).unwrap();
            let h = Harness::new(p.screen, p.size, 96, Tokens::oled()).lang(l);
            h.assert_named();
            let dump = h.a11y_dump();
            assert!(dump.matches("Image").count() >= 7 + 2 + 16, "{dump}");
        }
    }

    #[test]
    fn the_spike_shows_at_every_width() {
        let p = page(UiLang::EN).unwrap();
        let mut h = Harness::new(p.screen, p.size, 96, Tokens::oled());
        let img = h.render();
        // The three narrow strips sit at y 248..272; each has a stroke reaching the top rows of its strip.
        for (x, w) in [(16, 37), (68, 120), (200, 264)] {
            let top = RectP::wh(x, 248, w, 6);
            let lit = img.crop(top).px.iter().any(|px| px & 0xFF > 100);
            assert!(lit, "no spike in the strip at x {x}");
        }
    }
}
