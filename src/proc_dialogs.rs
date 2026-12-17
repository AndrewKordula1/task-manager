// The per-process dialogs: Properties (a details grid read from
// /proc at open time), Open Files (/proc/<pid>/fd), and Memory
// Maps (/proc/<pid>/maps). All three are snapshots -- they show
// the process as it was when the dialog opened, they do not
// refresh.

use std::cell::RefCell;

use gtk4::gio;
use gtk4::glib;
use gtk4::glib::Properties;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::format::{fmt1, fmt_cpu_time, fmt_mem, fmt_started};
use crate::proc_source::{self, ProcessRecord};

// ------------------------------------------------------------ row objects

mod file_imp {
    use super::*;

    #[derive(Properties, Default)]
    #[properties(wrapper_type = super::FileRow)]
    pub struct FileRow {
        #[property(get, set)]
        pub fd: RefCell<i32>,
        #[property(get, set)]
        pub kind: RefCell<String>,
        #[property(get, set)]
        pub target: RefCell<String>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FileRow {
        const NAME: &'static str = "TaskmgrFileRow";
        type Type = super::FileRow;
        type ParentType = glib::Object;
    }

    #[glib::derived_properties]
    impl ObjectImpl for FileRow {}
}

glib::wrapper! {
    pub struct FileRow(ObjectSubclass<file_imp::FileRow>);
}

impl FileRow {
    pub fn new() -> Self {
        glib::Object::new()
    }
}

mod map_imp {
    use super::*;

    #[derive(Properties, Default)]
    #[properties(wrapper_type = super::MapRow)]
    pub struct MapRow {
        #[property(get, set)]
        pub range: RefCell<String>,
        #[property(get, set)]
        pub perms: RefCell<String>,
        #[property(get, set)]
        pub offset: RefCell<String>,
        #[property(get, set)]
        pub size_kb: RefCell<i64>,
        #[property(get, set)]
        pub pathname: RefCell<String>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MapRow {
        const NAME: &'static str = "TaskmgrMapRow";
        type Type = super::MapRow;
        type ParentType = glib::Object;
    }

    #[glib::derived_properties]
    impl ObjectImpl for MapRow {}
}

glib::wrapper! {
    pub struct MapRow(ObjectSubclass<map_imp::MapRow>);
}

impl MapRow {
    pub fn new() -> Self {
        glib::Object::new()
    }
}

// ------------------------------------------------------------ dialog shell

/// An AdwDialog with a header bar; returns the dialog and the
/// vertical content box under the header.
fn dialog_shell(title: &str, width: i32, height: i32) -> (adw::Dialog, gtk4::Box) {
    let dialog = adw::Dialog::new();
    dialog.set_title(title);
    dialog.set_content_width(width);
    dialog.set_content_height(height);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    let content = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    content.set_vexpand(true);
    toolbar.set_content(Some(&content));
    dialog.set_child(Some(&toolbar));
    (dialog, content)
}

/// A text column factory for the snapshot tables: the row data
/// never changes while the dialog is open, so bind sets the
/// label once.
fn snapshot_column<T: IsA<glib::Object>>(
    title: &str,
    width: Option<i32>,
    expand: bool,
    get: impl Fn(&T) -> String + 'static,
) -> gtk4::ColumnViewColumn {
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
    let get = std::rc::Rc::new(get);
    factory.connect_bind(move |_, obj| {
        if let Some(li) = obj.downcast_ref::<gtk4::ColumnViewCell>() {
            if let (Some(item), Some(label)) = (
                li.item().and_then(|o| o.downcast::<T>().ok()),
                li.child().and_downcast::<gtk4::Label>(),
            ) {
                let text = get(&item);
                label.set_text(&text);
                label.set_tooltip_text(Some(&text));
            }
        }
    });
    let col = gtk4::ColumnViewColumn::new(Some(title), Some(factory));
    col.set_resizable(true);
    col.set_expand(expand);
    if let Some(w) = width {
        col.set_fixed_width(w);
    }
    col
}

fn scrolled_view<T: IsA<glib::Object>>(
    store: &gio::ListStore,
    columns: Vec<gtk4::ColumnViewColumn>,
) -> gtk4::ScrolledWindow {
    let selection = gtk4::NoSelection::new(Some(store.clone()));
    let view = gtk4::ColumnView::new(Some(selection));
    view.set_show_row_separators(true);
    for col in columns {
        view.append_column(&col);
    }
    let scrolled = gtk4::ScrolledWindow::new();
    scrolled.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);
    scrolled.set_vexpand(true);
    scrolled.set_child(Some(&view));
    scrolled
}

fn na(s: &str) -> String {
    if s.is_empty() {
        "n/a".to_string()
    } else {
        s.to_string()
    }
}

// ------------------------------------------------------------ Properties

/// Show the Properties dialog for one process. `rec` is the
/// latest sampled record; the working directory and the parent's
/// name are read fresh at open time.
pub fn show_properties(parent: &impl IsA<gtk4::Widget>, rec: &ProcessRecord) {
    let (dialog, content) = dialog_shell(&format!("{} — Properties", rec.name), 520, 560);

    let parent_text = if rec.ppid == 0 {
        "n/a".to_string()
    } else {
        match proc_source::comm_of(rec.ppid) {
            Some(name) => format!("{} (PID {})", name, rec.ppid),
            None => format!("PID {}", rec.ppid),
        }
    };
    let cmdline = if !rec.cmdline.is_empty() {
        rec.cmdline.clone()
    } else if !rec.exe.is_empty() {
        rec.exe.clone()
    } else {
        rec.name.clone()
    };

    let rows: Vec<(&str, String)> = vec![
        ("Name", rec.name.clone()),
        ("Process ID", rec.pid.to_string()),
        ("User", rec.user.clone()),
        (
            "State",
            format!(
                "{} ({})",
                proc_source::state_name(rec.state),
                rec.state
            ),
        ),
        ("Command line", cmdline),
        ("Executable", na(&rec.exe)),
        ("Working directory", na(&proc_source::cwd_of(rec.pid))),
        ("Parent process", parent_text),
        ("Started", na(&fmt_started(rec.start_epoch))),
        ("CPU time", fmt_cpu_time(rec.cpu_time_sec)),
        ("CPU", format!("{} %", fmt1(rec.cpu_percent))),
        ("Memory (RSS)", fmt_mem(rec.rss_kb)),
        ("Virtual memory", fmt_mem(rec.vsize_kb)),
        ("Shared memory", fmt_mem(rec.shared_kb)),
        ("Priority (nice)", rec.nice.to_string()),
        ("Threads", rec.threads.to_string()),
    ];

    let grid = gtk4::Grid::new();
    grid.set_column_spacing(18);
    grid.set_row_spacing(7);
    grid.set_margin_start(16);
    grid.set_margin_end(16);
    grid.set_margin_top(14);
    grid.set_margin_bottom(10);
    for (i, (name, value)) in rows.iter().enumerate() {
        let name_lbl = gtk4::Label::new(Some(name));
        name_lbl.set_halign(gtk4::Align::Start);
        name_lbl.set_valign(gtk4::Align::Start);
        name_lbl.add_css_class("dim-label");
        let value_lbl = gtk4::Label::new(Some(value));
        value_lbl.set_halign(gtk4::Align::Start);
        value_lbl.set_selectable(true);
        value_lbl.set_wrap(true);
        value_lbl.set_max_width_chars(58);
        value_lbl.set_xalign(0.0);
        grid.attach(&name_lbl, 0, i as i32, 1, 1);
        grid.attach(&value_lbl, 1, i as i32, 1, 1);
    }

    let scrolled = gtk4::ScrolledWindow::new();
    scrolled.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scrolled.set_vexpand(true);
    scrolled.set_child(Some(&grid));
    content.append(&scrolled);

    // The two deeper inspections for the same process.
    let btn_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    btn_box.set_margin_start(12);
    btn_box.set_margin_end(12);
    btn_box.set_margin_top(8);
    btn_box.set_margin_bottom(12);
    let files_btn = gtk4::Button::with_label("Open Files");
    let maps_btn = gtk4::Button::with_label("Memory Maps");
    btn_box.append(&files_btn);
    btn_box.append(&maps_btn);
    content.append(&btn_box);

    let pid = rec.pid;
    let pname = rec.name.clone();
    {
        let dialog = dialog.clone();
        let pname = pname.clone();
        files_btn.connect_clicked(move |_| {
            show_open_files(&dialog, pid, &pname);
        });
    }
    {
        let dialog = dialog.clone();
        let pname = pname.clone();
        maps_btn.connect_clicked(move |_| {
            show_memory_maps(&dialog, pid, &pname);
        });
    }

    dialog.present(Some(parent));
}

// ------------------------------------------------------------ Open Files

pub fn show_open_files(parent: &impl IsA<gtk4::Widget>, pid: u32, name: &str) {
    let (dialog, content) = dialog_shell(&format!("{} — Open Files", name), 640, 480);
    match proc_source::open_files(pid) {
        Ok(files) if !files.is_empty() => {
            let store = gio::ListStore::new::<FileRow>();
            for f in &files {
                let row = FileRow::new();
                row.set_fd(f.fd);
                row.set_kind(f.kind.clone());
                row.set_target(f.target.clone());
                store.append(&row);
            }
            let view = scrolled_view::<FileRow>(
                &store,
                vec![
                    snapshot_column::<FileRow>("FD", Some(60), false, |r| {
                        r.fd().to_string()
                    }),
                    snapshot_column::<FileRow>("Type", Some(100), false, |r| r.kind()),
                    snapshot_column::<FileRow>("Path / Description", None, true, |r| {
                        r.target()
                    }),
                ],
            );
            content.append(&view);
        }
        Ok(_) => {
            content.append(&empty_label("This process has no open files."));
        }
        Err(e) => {
            let msg = if e.kind() == std::io::ErrorKind::PermissionDenied {
                "The open files of this process cannot be read: permission denied.\n\
                 On most systems a process's file descriptors are only visible\n\
                 to their owner (and to root)."
            } else {
                "The open files of this process cannot be read.\n\
                 The process may have exited."
            };
            content.append(&empty_label(msg));
        }
    }
    dialog.present(Some(parent));
}

// ------------------------------------------------------------ Memory Maps

pub fn show_memory_maps(parent: &impl IsA<gtk4::Widget>, pid: u32, name: &str) {
    let (dialog, content) = dialog_shell(&format!("{} — Memory Maps", name), 720, 520);
    let maps = proc_source::memory_maps(pid);
    if maps.is_empty() {
        content.append(&empty_label(
            "No memory maps could be read for this process.\n\
             The process may have exited, or its maps are not visible\n\
             to your user.",
        ));
    } else {
        let store = gio::ListStore::new::<MapRow>();
        for m in &maps {
            let row = MapRow::new();
            row.set_range(m.range.clone());
            row.set_perms(m.perms.clone());
            row.set_offset(m.offset.clone());
            row.set_size_kb(m.size_kb);
            row.set_pathname(m.pathname.clone());
            store.append(&row);
        }
        let view = scrolled_view::<MapRow>(
            &store,
            vec![
                snapshot_column::<MapRow>("Address Range", Some(215), false, |r| {
                    r.range()
                }),
                snapshot_column::<MapRow>("Perms", Some(70), false, |r| r.perms()),
                snapshot_column::<MapRow>("Offset", Some(90), false, |r| r.offset()),
                snapshot_column::<MapRow>("Size", Some(90), false, |r| {
                    fmt_mem(r.size_kb())
                }),
                snapshot_column::<MapRow>("Path", None, true, |r| {
                    if r.pathname().is_empty() {
                        "(anonymous)".to_string()
                    } else {
                        r.pathname()
                    }
                }),
            ],
        );
        content.append(&view);
    }
    dialog.present(Some(parent));
}

fn empty_label(text: &str) -> gtk4::Label {
    let label = gtk4::Label::new(Some(text));
    label.set_halign(gtk4::Align::Center);
    label.set_valign(gtk4::Align::Center);
    label.set_vexpand(true);
    label.set_justify(gtk4::Justification::Center);
    label.add_css_class("dim-label");
    label
}
