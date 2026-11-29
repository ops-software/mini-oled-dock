//! The chart bench: what one frame of the Performance page's charts costs at 4K: one main chart with its grid, area,
//! threshold and read-out, four sparklines and a grid of 16 cells. A frame is a full 3840 x 2160 render through the Harness,
//! reported less the empty screen's frame (see raster.rs), against the same row as the raster bench (frame.raster_4k): a
//! whole page of charts must cost what a whole settings page costs.

use super::raster::{empty_frame_ms, RUNS, WARMUP};
use super::run;
use oled_ui::command::CommandTable;
use oled_ui::cx::{EventCx, LayoutCx, PaintCx};
use oled_ui::event::{Event, Reply};
use oled_ui::geom::{RectP, SizeL, SizeP};
use oled_ui::harness::Harness;
use oled_ui::node::{Text, WidgetId};
use oled_ui::screen::{Screen, Widget};
use oled_ui::theme::{Ink, Tokens};
use oled_ui::widgets::{ChartStyle, LineChart, LineScale, LineSeries, MultiCell, SmallMultiples};

/// The window of the bench in logical px: 3840 x 2160 physical at 192 DPI.
const WINDOW: SizeL = SizeL { w: 1920, h: 1080 };
const CPU: Ink = Ink::solid(0x4E, 0xA4, 0xE8);

/// A repeatable value in 0..100 (no clock, no entropy).
fn wave(i: usize, seed: usize) -> f32 {
    let x = (i + seed * 17) as f32;
    (50.0 + 30.0 * (x / 5.0).sin() + 15.0 * (x / 1.7).cos()).clamp(0.0, 100.0)
}

fn trace(seed: usize) -> Vec<f32> {
    (0..60).map(|i| wave(i, seed)).collect()
}

/// The page: the main chart over the sparklines and the grid.
pub(crate) struct Charts {
    main: LineChart,
    sparks: Vec<LineChart>,
    grid: SmallMultiples,
    cmds: CommandTable,
}

impl Charts {
    pub(crate) fn new() -> Charts {
        let mut main = LineChart::new(WidgetId(1), Text::from("CPU"), ChartStyle::Main, LineScale::Percent);
        main.set(&[LineSeries::new(&trace(1), CPU).with_area()]);
        main.set_threshold(Some(80.0));
        main.set_labels(|m| format!("{m:.0} %"), Text::from("60 seconds ago"), Text::from("now"));
        main.set_readout(|age, v| (format!("{age} seconds ago"), format!("{:.0} %", v[0])));
        main.show_readout(Some(18));
        let sparks = (0..4)
            .map(|i| {
                let mut s =
                    LineChart::new(WidgetId(10 + i), Text::from("Spark"), ChartStyle::Spark, LineScale::Percent);
                s.set(&[LineSeries::new(&trace(2 + i as usize), CPU).with_area()]);
                s
            })
            .collect();
        let mut grid = SmallMultiples::new(WidgetId(30), CPU, 8);
        grid.set_threshold(Some(90.0));
        grid.set(
            (0..16)
                .map(|i| MultiCell {
                    label: Text::from(format!("P{i}")),
                    value: Text::from(format!("{:.0} %", wave(59, i + 9))),
                    values: trace(i + 9),
                    name: Text::from(format!("Logical processor {i}")),
                })
                .collect(),
        );
        Charts { main, sparks, grid, cmds: CommandTable::new() }
    }
}

impl Screen for Charts {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        self.main.layout(cx, RectP::wh(cx.px(24), cx.px(24), cx.px(1400), cx.px(380)));
        for (i, s) in self.sparks.iter_mut().enumerate() {
            s.layout(cx, RectP::wh(cx.px(24 + 120 * i as i32), cx.px(430), cx.px(92), cx.px(40)));
        }
        let h = self.grid.height(cx);
        self.grid.layout(cx, RectP::wh(cx.px(24), cx.px(500), cx.px(1400), h));
        avail
    }

    fn paint(&self, cx: &mut PaintCx) {
        self.main.paint(cx);
        for s in &self.sparks {
            s.paint(cx);
        }
        self.grid.paint(cx);
    }

    fn event(&mut self, _: &mut EventCx, _: &Event) -> Reply {
        Reply::None
    }

    fn commands(&self) -> &CommandTable {
        &self.cmds
    }
}

/// The median ms of one 3840 x 2160 frame of the charts at 192 DPI (20 warm-up renders and 200 measured), less the
/// same frame of an empty screen.
pub fn charts_4k() -> Option<f64> {
    let base = empty_frame_ms(WINDOW, 192);
    let mut h = Harness::new(Charts::new(), WINDOW, 192, Tokens::oled());
    let full = run("charts_4k", WARMUP, RUNS, || {
        std::hint::black_box(h.render());
    });
    println!("charts_4k: frame {full:.3} ms, empty frame {base:.3} ms");
    Some((full - base).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frame_draws_every_chart() {
        let mut h = Harness::new(Charts::new(), WINDOW, 192, Tokens::oled());
        let img = h.render();
        assert_eq!((img.w, img.h), (3840, 2160));
        let lit = |r: RectP| img.crop(r).px.iter().any(|p| p & 0xFF != 0);
        assert!(lit(RectP::wh(48, 48, 2800, 760)), "the main chart");
        assert!(lit(RectP::wh(48, 860, 184, 80)), "a sparkline");
        assert!(lit(RectP::wh(48, 1000, 2800, 300)), "the grid");
    }
}
