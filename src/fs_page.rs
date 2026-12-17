// The File Systems page: a table of mounted filesystems in the
// mold of GNOME System Monitor's File Systems view -- Device,
// Mount point, Type, Total, Free, Available, Used, and a usage bar.
//
// Data comes from /proc/self/mounts plus a statvfs of each mount.
// Only entries whose total size is nonzero are included, which
// naturally keeps real disks and tmpfs while dropping proc, sysfs,
// devpts and the other zero-size pseudo filesystems.

use std::cell::RefCell;
use std::ffi::CString;
use std::rc::Rc;

use gtk4::cairo;
use gtk4::gio;
use gtk4::prelude::*;

use crate::format::{fmt1, fmt_bytes};
use crate::objects::FsObject;

#[derive(Clone, PartialEq)]
pub struct FsRecord {
    pub device: String,
    pub mount_point: String,
    pub fs_type: String,
    pub total: i64,
    /// Free blocks including the root reserve (f_bfree).
    pub free: i64,
    pub avail: i64,
    pub used: i64,
    /// Usage fraction, 0..1.
    pub percent: f64,
}

/// Unescape the octal escapes (\040 space, \011 tab, ...) used in
/// /proc/self/mounts fields.
fn unescape(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && bytes[i + 1].is_ascii_digit()
            && bytes[i + 2].is_ascii_digit()
            && bytes[i + 3].is_ascii_digit()
        {
            let v = (bytes[i + 1] - b'0') as u32 * 64
                + (bytes[i + 2] - b'0') as u32 * 8
                + (bytes[i + 3] - b'0') as u32;
            out.push(v as u8);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn sample_filesystems() -> Vec<FsRecord> {
    let mut records = Vec::new();
    let text = match std::fs::read_to_string("/proc/self/mounts") {
        Ok(t) => t,
        Err(_) => return records,
    };
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 3 {
            continue;
        }
        let device = unescape(fields[0]);
        let mount_point = unescape(fields[1]);
        let fs_type = fields[2].to_string();

        let c_path = match CString::new(mount_point.clone()) {
            Ok(p) => p,
            Err(_) => continue,
        };
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(c_path.as_ptr(), &mut st) } != 0 {
            continue;
        }
        let frsize = if st.f_frsize > 0 {
            st.f_frsize as i64
        } else {
            st.f_bsize as i64
        };
        let total = st.f_blocks as i64 * frsize;
        if total <= 0 {
            continue; // zero-size pseudo filesystem
        }
        let free = st.f_bfree as i64 * frsize;
        let avail = st.f_bavail as i64 * frsize;
        let used = total - free;
        records.push(FsRecord {
            device,
            mount_point,
            fs_type,
            total,
            free,
            avail,
            used,
            percent: used as f64 / total as f64,
        });
    }
    records
}

fn fs_object(rec: &FsRecord) -> FsObject {
    let obj = FsObject::new();
    obj.set_device(rec.device.clone());
    obj.set_mount_point(rec.mount_point.clone());
    obj.set_fs_type(rec.fs_type.clone());
    obj.set_total_bytes(rec.total);
    obj.set_free_bytes(rec.free);
    obj.set_avail_bytes(rec.avail);
    obj.set_used_bytes(rec.used);
    obj.set_percent(rec.percent);
    obj.set_total_text(fmt_bytes(rec.total as f64, false));
    obj.set_free_text(fmt_bytes(rec.free as f64, false));
    obj.set_avail_text(fmt_bytes(rec.avail as f64, false));
    obj.set_used_text(fmt_bytes(rec.used as f64, false));
    obj.set_percent_text(format!("{}%", fmt1(rec.percent * 100.0)));
    obj
}

// ------------------------------------------------------------- factories

fn text_factory(
    get: impl Fn(&FsObject) -> String + 'static,
) -> gtk4::SignalListItemFactory {
    let factory = gtk4::SignalListItemFactory::new();
    factory.connect_setup(|_, obj| {
        if let Some(li) = obj.downcast_ref::<gtk4::ColumnViewCell>() {
            let label = gtk4::Label::new(None);
            label.set_xalign(0.0);
            label.set_margin_start(4);
            label.set_margin_end(4);
            label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            li.set_child(Some(&label));
        }
    });
    factory.connect_bind(move |_, obj| {
        if let Some(li) = obj.downcast_ref::<gtk4::ColumnViewCell>() {
            if let (Some(fs), Some(label)) = (
                li.item().and_then(|o| o.downcast::<FsObject>().ok()),
                li.child().and_downcast::<gtk4::Label>(),
            ) {
                label.set_text(&get(&fs));
                label.set_tooltip_text(Some(&get(&fs)));
            }
        }
    });
    factory
}

fn usage_factory() -> gtk4::SignalListItemFactory {
    let factory = gtk4::SignalListItemFactory::new();
    factory.connect_setup(|_, obj| {
        if let Some(li) = obj.downcast_ref::<gtk4::ColumnViewCell>() {
            let area = gtk4::DrawingArea::new();
            area.set_content_width(90);
            area.set_content_height(14);
            area.set_valign(gtk4::Align::Center);
            area.set_draw_func(|area, cr, w, h| {
                let frac = unsafe {
                    area.data::<f64>("fraction").map(|d| *d.as_ref())
                }
                .unwrap_or(0.0);
                draw_usage_bar(area, cr, w, h, frac);
            });
            let label = gtk4::Label::new(None);
            label.set_xalign(0.0);
            let cell = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            cell.set_margin_start(4);
            cell.set_margin_end(4);
            cell.append(&area);
            cell.append(&label);
            unsafe {
                cell.set_data("area", area);
                cell.set_data("label", label);
            }
            li.set_child(Some(&cell));
        }
    });
    factory.connect_bind(|_, obj| {
        if let Some(li) = obj.downcast_ref::<gtk4::ColumnViewCell>() {
            if let (Some(fs), Some(cell)) = (
                li.item().and_then(|o| o.downcast::<FsObject>().ok()),
                li.child().and_downcast::<gtk4::Box>(),
            ) {
                let area = unsafe {
                    cell.data::<gtk4::DrawingArea>("area")
                        .map(|d| d.as_ref().clone())
                };
                let label = unsafe {
                    cell.data::<gtk4::Label>("label")
                        .map(|d| d.as_ref().clone())
                };
                if let Some(area) = area {
                    unsafe {
                        area.set_data("fraction", fs.percent());
                    }
                    area.queue_draw();
                }
                if let Some(label) = label {
                    label.set_text(&fs.percent_text());
                }
            }
        }
    });
    factory
}

/// A rounded usage bar: a faint track with the used fraction
/// filled in the theme accent color.
#[allow(deprecated)] // StyleContext: see graph.rs.
fn draw_usage_bar(area: &gtk4::DrawingArea, cr: &cairo::Context, w: i32, h: i32, frac: f64) {
    let (w, h) = (w as f64, h as f64);
    if w < 4.0 || h < 4.0 {
        return;
    }
    let ctx = area.style_context();
    let fg = ctx.color();
    let acc = ctx
        .lookup_color("theme_selected_bg_color")
        .unwrap_or_else(|| gtk4::gdk::RGBA::new(0.25, 0.55, 0.95, 1.0));
    let r = h / 2.0;

    let rounded = |cr: &cairo::Context, x: f64, width: f64| {
        let width = width.max(h);
        cr.new_path();
        cr.arc(x + r, r, r, std::f64::consts::FRAC_PI_2, 3.0 * std::f64::consts::FRAC_PI_2);
        cr.arc(
            x + width - r,
            r,
            r,
            3.0 * std::f64::consts::FRAC_PI_2,
            std::f64::consts::FRAC_PI_2,
        );
        cr.close_path();
    };

    cr.set_source_rgba(fg.red() as f64, fg.green() as f64, fg.blue() as f64, 0.18);
    rounded(cr, 0.0, w);
    let _ = cr.fill();

    let filled = (w * frac.clamp(0.0, 1.0)).max(if frac > 0.0 { h } else { 0.0 });
    if filled > 0.0 {
        // Clip to the track so the fill keeps the rounded left end
        // and never spills past the right end.
        rounded(cr, 0.0, w);
        cr.clip();
        cr.set_source_rgba(acc.red() as f64, acc.green() as f64, acc.blue() as f64, 1.0);
        cr.rectangle(0.0, 0.0, filled, h);
        let _ = cr.fill();
    }
}

// ---------------------------------------------------------------- the page

pub struct FsPage {
    pub widget: gtk4::ScrolledWindow,
    store: gio::ListStore,
    last: RefCell<Vec<FsRecord>>,
}

impl FsPage {
    pub fn new() -> Rc<FsPage> {
        let store = gio::ListStore::new::<FsObject>();
        let sort_model = gtk4::SortListModel::new(
            Some(store.clone()),
            None::<gtk4::Sorter>,
        );
        let selection = gtk4::NoSelection::new(Some(sort_model.clone()));
        let view = gtk4::ColumnView::new(Some(selection));
        view.set_show_row_separators(true);
        // As on the Processes page: the view's ColumnViewSorter
        // must be the sort model's sorter for sorting to engage.
        sort_model.set_sorter(view.sorter().as_ref());

        let sorter = |f: fn(&FsObject, &FsObject) -> std::cmp::Ordering| {
            gtk4::CustomSorter::new(move |a, b| -> gtk4::Ordering {
                let (a, b) = (
                    a.downcast_ref::<FsObject>(),
                    b.downcast_ref::<FsObject>(),
                );
                match (a, b) {
                    (Some(x), Some(y)) => f(x, y).into(),
                    _ => std::cmp::Ordering::Equal.into(),
                }
            })
        };

        let add_column = |title: &str,
                          factory: gtk4::SignalListItemFactory,
                          sort: gtk4::CustomSorter,
                          expand: bool,
                          fixed: Option<i32>| {
            let col = gtk4::ColumnViewColumn::new(Some(title), Some(factory));
            col.set_sorter(Some(&sort));
            col.set_resizable(true);
            col.set_expand(expand);
            if let Some(w) = fixed {
                col.set_fixed_width(w);
            }
            view.append_column(&col);
            col
        };

        add_column(
            "Device",
            text_factory(|fs| fs.device()),
            sorter(|a, b| a.device().cmp(&b.device())),
            false,
            Some(180),
        );
        let mount_col = add_column(
            "Mount point",
            text_factory(|fs| fs.mount_point()),
            sorter(|a, b| a.mount_point().cmp(&b.mount_point())),
            true,
            None,
        );
        add_column(
            "Type",
            text_factory(|fs| fs.fs_type()),
            sorter(|a, b| a.fs_type().cmp(&b.fs_type())),
            false,
            Some(80),
        );
        add_column(
            "Total",
            text_factory(|fs| fs.total_text()),
            sorter(|a, b| a.total_bytes().cmp(&b.total_bytes())),
            false,
            Some(100),
        );
        add_column(
            "Free",
            text_factory(|fs| fs.free_text()),
            sorter(|a, b| a.free_bytes().cmp(&b.free_bytes())),
            false,
            Some(100),
        );
        add_column(
            "Available",
            text_factory(|fs| fs.avail_text()),
            sorter(|a, b| a.avail_bytes().cmp(&b.avail_bytes())),
            false,
            Some(100),
        );
        add_column(
            "Used",
            text_factory(|fs| fs.used_text()),
            sorter(|a, b| a.used_bytes().cmp(&b.used_bytes())),
            false,
            Some(100),
        );
        add_column(
            "Usage",
            usage_factory(),
            sorter(|a, b| {
                a.percent()
                    .partial_cmp(&b.percent())
                    .unwrap_or(std::cmp::Ordering::Equal)
            }),
            false,
            Some(170),
        );

        view.sort_by_column(Some(&mount_col), gtk4::SortType::Ascending);

        let scrolled = gtk4::ScrolledWindow::new();
        scrolled.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);
        scrolled.set_vexpand(true);
        scrolled.set_child(Some(&view));

        let page = Rc::new(FsPage {
            widget: scrolled,
            store,
            last: RefCell::new(Vec::new()),
        });
        page.refresh();
        page
    }

    /// Re-sample the mounts; the model is rebuilt only when the
    /// data actually changed (mounts and sizes move slowly, and a
    /// rebuild every second would churn the view for nothing).
    pub fn refresh(&self) {
        let records = sample_filesystems();
        if records != *self.last.borrow() {
            self.store.remove_all();
            for rec in &records {
                self.store.append(&fs_object(rec));
            }
            *self.last.borrow_mut() = records;
        }
    }
}
