// The history graph used for the Performance page's big graph and
// the resource-list sparklines: a GtkDrawingArea whose draw func
// renders one History series, Cairo-drawn at the 1 Hz refresh.
// The big CPU graph can instead be pointed at a MultiHistory, in
// which case it draws one line per core in palette colors with a
// small legend in the corner.
//
// Samples are right-aligned (the newest sample sits at the right
// edge, as in Windows Task Manager). Percentage series scale to
// 100; rate series (disk, network) have no natural range, so they
// scale to the peak of the visible window.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::cairo;
use gtk4::gdk;
use gtk4::prelude::*;

use crate::history::{History, MultiHistory, CAPACITY};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ScaleMode {
    Percent,
    AutoPeak,
}

enum SourceData {
    Single(Rc<RefCell<History>>),
    Multi(Rc<RefCell<MultiHistory>>),
}

struct Source {
    data: SourceData,
    mode: ScaleMode,
}

#[derive(Clone)]
pub struct Graph {
    area: gtk4::DrawingArea,
    source: Rc<RefCell<Source>>,
}

/// Distinct line colors for the per-core graph, cycled by core
/// index. Chosen to stay distinguishable on both light and dark
/// themes.
const PALETTE: &[(f64, f64, f64)] = &[
    (0.85, 0.20, 0.20),
    (0.20, 0.55, 0.95),
    (0.15, 0.70, 0.30),
    (0.95, 0.60, 0.10),
    (0.60, 0.30, 0.85),
    (0.10, 0.70, 0.75),
    (0.90, 0.35, 0.65),
    (0.55, 0.45, 0.15),
    (0.35, 0.35, 0.90),
    (0.65, 0.25, 0.10),
    (0.20, 0.75, 0.55),
    (0.80, 0.75, 0.20),
    (0.45, 0.65, 0.95),
    (0.95, 0.45, 0.25),
    (0.50, 0.80, 0.25),
    (0.70, 0.50, 0.85),
];

pub fn palette_color(i: usize) -> (f64, f64, f64) {
    PALETTE[i % PALETTE.len()]
}

pub fn palette_hex(i: usize) -> String {
    let (r, g, b) = palette_color(i);
    format!(
        "#{:02x}{:02x}{:02x}",
        (r * 255.0).round() as u32,
        (g * 255.0).round() as u32,
        (b * 255.0).round() as u32
    )
}

impl Graph {
    pub fn new(hist: Rc<RefCell<History>>, mode: ScaleMode) -> Graph {
        Self::make(Source {
            data: SourceData::Single(hist),
            mode,
        })
    }

    pub fn new_multi(hist: Rc<RefCell<MultiHistory>>) -> Graph {
        Self::make(Source {
            data: SourceData::Multi(hist),
            mode: ScaleMode::Percent,
        })
    }

    fn make(source: Source) -> Graph {
        let source = Rc::new(RefCell::new(source));
        let area = gtk4::DrawingArea::new();
        let draw_source = source.clone();
        area.set_draw_func(move |area, cr, w, h| {
            let src = draw_source.borrow();
            match &src.data {
                SourceData::Single(hist) => {
                    draw_graph(area, cr, w, h, &hist.borrow(), src.mode)
                }
                SourceData::Multi(hist) => draw_multi(area, cr, w, h, &hist.borrow()),
            }
        });
        Graph { area, source }
    }

    pub fn widget(&self) -> &gtk4::DrawingArea {
        &self.area
    }

    /// Point the graph at another history (the big Performance
    /// graph follows the selected resource).
    pub fn set_source(&self, hist: Rc<RefCell<History>>, mode: ScaleMode) {
        *self.source.borrow_mut() = Source {
            data: SourceData::Single(hist),
            mode,
        };
        self.area.queue_draw();
    }

    /// Point the graph at a per-core multi history (the big
    /// Performance graph when CPU is the selected resource).
    pub fn set_source_multi(&self, hist: Rc<RefCell<MultiHistory>>) {
        *self.source.borrow_mut() = Source {
            data: SourceData::Multi(hist),
            mode: ScaleMode::Percent,
        };
        self.area.queue_draw();
    }

    pub fn queue_draw(&self) {
        self.area.queue_draw();
    }
}

#[allow(deprecated)] // StyleContext is deprecated since GTK 4.10 but
                     // remains the way to read theme colors for Cairo drawing.
fn draw_grid(area: &gtk4::DrawingArea, cr: &cairo::Context, w: f64, h: f64) {
    let ctx = area.style_context();
    let fg = ctx.color();
    // Fine grid: verticals every 10 samples, horizontals at
    // 0 / 25 / 50 / 75 / 100 %.
    cr.set_source_rgba(fg.red() as f64, fg.green() as f64, fg.blue() as f64, 0.18);
    cr.set_line_width(1.0);
    for i in 0..=6 {
        let x = w * i as f64 / 6.0;
        cr.move_to(x, 0.0);
        cr.line_to(x, h);
    }
    for i in 0..=4 {
        let y = h * i as f64 / 4.0;
        cr.move_to(0.0, y);
        cr.line_to(w, y);
    }
    let _ = cr.stroke();
}

#[allow(deprecated)] // StyleContext: see draw_grid.
fn draw_graph(
    area: &gtk4::DrawingArea,
    cr: &cairo::Context,
    w: i32,
    h: i32,
    hist: &History,
    mode: ScaleMode,
) {
    let (w, h) = (w as f64, h as f64);
    if w < 4.0 || h < 4.0 {
        return;
    }
    draw_grid(area, cr, w, h);

    let n = hist.count();
    if n == 0 {
        return;
    }

    // Accent line: the theme's selected-background color, with a
    // fixed steel-blue fallback.
    let ctx = area.style_context();
    let acc = ctx
        .lookup_color("theme_selected_bg_color")
        .unwrap_or_else(|| gdk::RGBA::new(0.25, 0.55, 0.95, 1.0));
    let scale = match mode {
        ScaleMode::Percent => 100.0,
        ScaleMode::AutoPeak => hist.peak(),
    };

    let step = w / (CAPACITY - 1) as f64;
    let samples: Vec<f64> = hist.samples().collect();
    let x_of = |i: usize| w - (n - 1 - i) as f64 * step;
    let y_of = |v: f64| h - (v / scale).min(1.0) * h;

    // Filled area under the line.
    cr.set_source_rgba(
        acc.red() as f64,
        acc.green() as f64,
        acc.blue() as f64,
        0.25,
    );
    cr.move_to(x_of(0), h);
    for (i, v) in samples.iter().enumerate() {
        cr.line_to(x_of(i), y_of(*v));
    }
    cr.line_to(w, h);
    cr.close_path();
    let _ = cr.fill();

    // The line itself.
    cr.set_source_rgba(acc.red() as f64, acc.green() as f64, acc.blue() as f64, 1.0);
    cr.set_line_width(1.5);
    for (i, v) in samples.iter().enumerate() {
        if i == 0 {
            cr.move_to(x_of(i), y_of(*v));
        } else {
            cr.line_to(x_of(i), y_of(*v));
        }
    }
    let _ = cr.stroke();
}

/// The per-core CPU graph: one line per series, no fill (a dozen
/// translucent fills would turn to mud), plus a legend in the
/// top-left corner naming the cores in their line colors.
#[allow(deprecated)] // StyleContext: see draw_grid.
fn draw_multi(
    area: &gtk4::DrawingArea,
    cr: &cairo::Context,
    w: i32,
    h: i32,
    hist: &MultiHistory,
) {
    let (w, h) = (w as f64, h as f64);
    if w < 4.0 || h < 4.0 {
        return;
    }
    draw_grid(area, cr, w, h);

    let series = hist.series_count();
    let n = hist.count();
    if series == 0 || n == 0 {
        return;
    }

    let step = w / (CAPACITY - 1) as f64;
    let x_of = |i: usize| w - (n - 1 - i) as f64 * step;
    let y_of = |v: f64| h - (v / 100.0).min(1.0) * h;

    for s in 0..series {
        let (r, g, b) = palette_color(s);
        cr.set_source_rgba(r, g, b, 0.9);
        cr.set_line_width(1.5);
        for (i, v) in hist.samples(s).iter().enumerate() {
            if i == 0 {
                cr.move_to(x_of(i), y_of(*v));
            } else {
                cr.line_to(x_of(i), y_of(*v));
            }
        }
        let _ = cr.stroke();
    }

    draw_legend(area, cr, series);
}

/// Legend for the per-core graph: up to six entries per row,
/// each a short colored line sample followed by "CPU n".
#[allow(deprecated)] // StyleContext: see draw_grid.
fn draw_legend(area: &gtk4::DrawingArea, cr: &cairo::Context, series: usize) {
    let ctx = area.style_context();
    let fg = ctx.color();
    cr.select_font_face("sans", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
    cr.set_font_size(10.0);

    let per_row = 6usize;
    let rows = series.div_ceil(per_row);
    let item_w = 62.0;
    let row_h = 15.0;
    let box_w = per_row.min(series) as f64 * item_w + 8.0;
    let box_h = rows as f64 * row_h + 6.0;

    cr.set_source_rgba(
        fg.red() as f64,
        fg.green() as f64,
        fg.blue() as f64,
        0.08,
    );
    cr.rectangle(4.0, 4.0, box_w, box_h);
    let _ = cr.fill();
    cr.set_source_rgba(
        fg.red() as f64,
        fg.green() as f64,
        fg.blue() as f64,
        0.35,
    );
    cr.set_line_width(1.0);
    cr.rectangle(4.0, 4.0, box_w, box_h);
    let _ = cr.stroke();

    for s in 0..series {
        let col = (s % per_row) as f64;
        let row = (s / per_row) as f64;
        let x = 8.0 + col * item_w;
        let y = 8.0 + row * row_h;
        let (r, g, b) = palette_color(s);
        cr.set_source_rgba(r, g, b, 1.0);
        cr.set_line_width(2.0);
        cr.move_to(x, y + 5.0);
        cr.line_to(x + 14.0, y + 5.0);
        let _ = cr.stroke();
        cr.set_source_rgba(
            fg.red() as f64,
            fg.green() as f64,
            fg.blue() as f64,
            1.0,
        );
        cr.move_to(x + 18.0, y + 9.0);
        let _ = cr.show_text(&format!("CPU {}", s));
    }
}
