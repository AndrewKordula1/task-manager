// The Processes page: processes grouped by application (or, in
// the dependencies view, arranged as a parent-child tree) in a
// GtkColumnView over a GtkTreeListModel, with a filter entry,
// view selectors, End Task / Force Kill / Stop / Continue /
// Set Priority / Properties actions, and a status callback for
// action outcomes.
//
// Grouping, aggregation, and the refresh's expansion/selection
// preservation follow the Ada app: group rows show `name (count)`
// with aggregated CPU %, memory, and disk; a single-process group
// row IS the process; expansion state and selection survive the
// per-second refresh by identity (group key / PID).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;

use crate::app_icons::IconResolver;
use crate::format::{fmt1, fmt_bytes, fmt_cpu_time, fmt_mem, fmt_rate, fmt_started};
use crate::objects::RowObject;
use crate::proc_dialogs;
use crate::proc_source::{state_name, ProcessRecord};
use crate::settings::{Settings, ViewFilter, ViewMode, COLUMN_DEFS};

// ---------------------------------------------------------------- grouping

struct GroupData {
    key: String,
    name: String,
    exe: String,
    members: Vec<ProcessRecord>,
    tot_cpu: f64,
    tot_rss_kb: i64,
    tot_virt_kb: i64,
    tot_shared_kb: i64,
    tot_cpu_time: f64,
    first_start: i64,
    tot_rd: f64,
    tot_wr: f64,
    tot_rd_total: i64,
    tot_wr_total: i64,
    any_disk: bool,
    /// The members' nice value when they all agree, else None.
    nice: Option<i32>,
}

fn build_groups(processes: &[ProcessRecord]) -> Vec<GroupData> {
    let mut groups: Vec<GroupData> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for rec in processes {
        let key = rec.group_key();
        let i = match index.get(&key) {
            Some(&i) => i,
            None => {
                groups.push(GroupData {
                    key: key.clone(),
                    name: rec.group_name(),
                    exe: rec.exe.clone(),
                    members: Vec::new(),
                    tot_cpu: 0.0,
                    tot_rss_kb: 0,
                    tot_virt_kb: 0,
                    tot_shared_kb: 0,
                    tot_cpu_time: 0.0,
                    first_start: 0,
                    tot_rd: 0.0,
                    tot_wr: 0.0,
                    tot_rd_total: 0,
                    tot_wr_total: 0,
                    any_disk: false,
                    nice: Some(rec.nice),
                });
                index.insert(key, groups.len() - 1);
                groups.len() - 1
            }
        };
        let g = &mut groups[i];
        g.members.push(rec.clone());
        g.tot_cpu += rec.cpu_percent;
        g.tot_rss_kb += rec.rss_kb;
        g.tot_virt_kb += rec.vsize_kb;
        g.tot_shared_kb += rec.shared_kb;
        g.tot_cpu_time += rec.cpu_time_sec;
        if rec.start_epoch > 0 && (g.first_start == 0 || rec.start_epoch < g.first_start) {
            g.first_start = rec.start_epoch;
        }
        if g.nice != Some(rec.nice) {
            g.nice = None;
        }
        if rec.has_disk {
            g.tot_rd += rec.read_bps;
            g.tot_wr += rec.write_bps;
            g.tot_rd_total += rec.read_total;
            g.tot_wr_total += rec.write_total;
            g.any_disk = true;
        }
    }
    groups
}

fn tooltip_of(rec: &ProcessRecord) -> String {
    if !rec.cmdline.is_empty() {
        rec.cmdline.clone()
    } else if !rec.exe.is_empty() {
        rec.exe.clone()
    } else {
        rec.name.clone()
    }
}

/// Set a RowObject property only when the value actually
/// changed. An unconditional set emits a notify, and every bound
/// cell listens to all properties, so re-setting unchanged
/// values would re-render the whole table on every refresh.
macro_rules! set_if {
    ($obj:expr, $get:ident, $set:ident, $v:expr) => {{
        let v = $v;
        if $obj.$get() != v {
            $obj.$set(v);
        }
    }};
}

/// The four disk figures of one row. When the process's io
/// counters are unreadable the texts read "-" and the sort keys
/// are -1, as the old combined Disk column behaved.
fn set_io(obj: &RowObject, has: bool, rd: f64, wr: f64, rd_total: i64, wr_total: i64) {
    if has {
        set_if!(obj, rd_text, set_rd_text, fmt_rate(rd));
        set_if!(obj, rd_bps, set_rd_bps, rd);
        set_if!(obj, wr_text, set_wr_text, fmt_rate(wr));
        set_if!(obj, wr_bps, set_wr_bps, wr);
        set_if!(obj, rd_total_text, set_rd_total_text, fmt_bytes(rd_total as f64, false));
        set_if!(obj, rd_total, set_rd_total, rd_total as f64);
        set_if!(obj, wr_total_text, set_wr_total_text, fmt_bytes(wr_total as f64, false));
        set_if!(obj, wr_total, set_wr_total, wr_total as f64);
    } else {
        set_if!(obj, rd_text, set_rd_text, "-".to_string());
        set_if!(obj, rd_bps, set_rd_bps, -1.0);
        set_if!(obj, wr_text, set_wr_text, "-".to_string());
        set_if!(obj, wr_bps, set_wr_bps, -1.0);
        set_if!(obj, rd_total_text, set_rd_total_text, "-".to_string());
        set_if!(obj, rd_total, set_rd_total, -1.0);
        set_if!(obj, wr_total_text, set_wr_total_text, "-".to_string());
        set_if!(obj, wr_total, set_wr_total, -1.0);
    }
}

/// Fill a row object from one process record. `cpu_div` is the
/// Solaris-mode divisor (the core count, or 1.0 when off).
fn set_proc_row(obj: &RowObject, rec: &ProcessRecord, key: &str, cpu_div: f64) {
    let cpu = rec.cpu_percent / cpu_div;
    set_if!(obj, key, set_key, key.to_string());
    set_if!(obj, pid, set_pid, rec.pid as i32);
    set_if!(obj, name, set_name, rec.name.clone());
    set_if!(obj, display_name, set_display_name, rec.name.clone());
    set_if!(obj, user, set_user, rec.user.clone());
    set_if!(obj, user_id, set_user_id, rec.uid as i32);
    set_if!(obj, cpu, set_cpu, cpu);
    set_if!(obj, cpu_text, set_cpu_text, format!("{} %", fmt1(cpu)));
    set_if!(obj, mem_mb, set_mem_mb, rec.rss_kb as f64 / 1024.0);
    set_if!(obj, mem_text, set_mem_text, fmt_mem(rec.rss_kb));
    set_if!(obj, virt_mb, set_virt_mb, rec.vsize_kb as f64 / 1024.0);
    set_if!(obj, virt_text, set_virt_text, fmt_mem(rec.vsize_kb));
    set_if!(obj, shared_mb, set_shared_mb, rec.shared_kb as f64 / 1024.0);
    set_if!(obj, shared_text, set_shared_text, fmt_mem(rec.shared_kb));
    set_if!(obj, cpu_time, set_cpu_time, rec.cpu_time_sec);
    set_if!(obj, cpu_time_text, set_cpu_time_text, fmt_cpu_time(rec.cpu_time_sec));
    set_if!(obj, started, set_started, rec.start_epoch);
    set_if!(obj, started_text, set_started_text, fmt_started(rec.start_epoch));
    set_if!(obj, nice, set_nice, rec.nice);
    set_if!(obj, nice_text, set_nice_text, rec.nice.to_string());
    set_io(obj, rec.has_disk, rec.read_bps, rec.write_bps, rec.read_total, rec.write_total);
    set_if!(obj, state, set_state, state_name(rec.state).to_string());
    set_if!(obj, tooltip, set_tooltip, tooltip_of(rec));
    set_if!(obj, count, set_count, 1);
    obj.set_targets(vec![(rec.pid, rec.uid)]);
}

fn update_group_row(obj: &RowObject, g: &GroupData, cpu_div: f64) {
    let count = g.members.len();
    set_if!(obj, key, set_key, g.key.clone());
    set_if!(obj, is_group, set_is_group, true);
    set_if!(obj, icon_key, set_icon_key, g.name.clone());
    set_if!(obj, count, set_count, count as i32);
    obj.set_targets(
        g.members.iter().map(|r| (r.pid, r.uid)).collect(),
    );
    obj.set_members(g.members.clone());

    if count == 1 {
        // A single-process app: the top-level row IS the process.
        let rec = &g.members[0];
        set_proc_row(obj, rec, &g.key, cpu_div);
        set_if!(obj, is_group, set_is_group, true);
        set_if!(obj, icon_key, set_icon_key, g.name.clone());
        set_if!(obj, count, set_count, 1);
        obj.set_targets(vec![(rec.pid, rec.uid)]);
        obj.set_members(g.members.clone());
    } else {
        let cpu = g.tot_cpu / cpu_div;
        set_if!(obj, pid, set_pid, 0);
        set_if!(obj, name, set_name, g.name.clone());
        set_if!(obj, display_name, set_display_name, format!("{} ({})", g.name, count));
        // User column: the shared owner if all members agree.
        let first_uid = g.members[0].uid;
        if g.members.iter().all(|r| r.uid == first_uid) {
            set_if!(obj, user, set_user, g.members[0].user.clone());
            set_if!(obj, user_id, set_user_id, first_uid as i32);
        } else {
            set_if!(obj, user, set_user, String::new());
            set_if!(obj, user_id, set_user_id, -1);
        }
        set_if!(obj, cpu, set_cpu, cpu);
        set_if!(obj, cpu_text, set_cpu_text, format!("{} %", fmt1(cpu)));
        set_if!(obj, mem_mb, set_mem_mb, g.tot_rss_kb as f64 / 1024.0);
        set_if!(obj, mem_text, set_mem_text, fmt_mem(g.tot_rss_kb));
        set_if!(obj, virt_mb, set_virt_mb, g.tot_virt_kb as f64 / 1024.0);
        set_if!(obj, virt_text, set_virt_text, fmt_mem(g.tot_virt_kb));
        set_if!(obj, shared_mb, set_shared_mb, g.tot_shared_kb as f64 / 1024.0);
        set_if!(obj, shared_text, set_shared_text, fmt_mem(g.tot_shared_kb));
        set_if!(obj, cpu_time, set_cpu_time, g.tot_cpu_time);
        set_if!(obj, cpu_time_text, set_cpu_time_text, fmt_cpu_time(g.tot_cpu_time));
        set_if!(obj, started, set_started, g.first_start);
        set_if!(obj, started_text, set_started_text, fmt_started(g.first_start));
        match g.nice {
            Some(n) => {
                set_if!(obj, nice, set_nice, n);
                set_if!(obj, nice_text, set_nice_text, n.to_string());
            }
            None => {
                set_if!(obj, nice, set_nice, 0);
                set_if!(obj, nice_text, set_nice_text, String::new());
            }
        }
        set_io(obj, g.any_disk, g.tot_rd, g.tot_wr, g.tot_rd_total, g.tot_wr_total);
        set_if!(obj, state, set_state, String::new());
        set_if!(obj, tooltip, set_tooltip, if !g.exe.is_empty() {
            g.exe.clone()
        } else {
            g.name.clone()
        });
    }
}

/// Reconcile the children of a multi-process group row.
fn reconcile_children(obj: &RowObject, g: &GroupData, cpu_div: f64) {
    let store = obj.child_store();
    let mut map = obj.child_map().borrow_mut();
    let mut seen: HashSet<i32> = HashSet::new();
    for rec in &g.members {
        seen.insert(rec.pid as i32);
        if let Some(child) = map.get(&(rec.pid as i32)) {
            set_proc_row(child, rec, &g.key, cpu_div);
            set_if!(child, is_group, set_is_group, false);
            set_if!(child, icon_key, set_icon_key, String::new());
        } else {
            let child = RowObject::new();
            set_proc_row(&child, rec, &g.key, cpu_div);
            child.set_is_group(false);
            child.set_icon_key(String::new());
            store.append(&child);
            map.insert(rec.pid as i32, child);
        }
    }
    let dead: Vec<i32> = map
        .keys()
        .filter(|pid| !seen.contains(pid))
        .copied()
        .collect();
    for pid in dead {
        if let Some(child) = map.remove(&pid) {
            if let Some(pos) = find_position(&store, &child) {
                store.remove(pos);
            }
        }
    }
}

fn find_position(store: &gio::ListStore, target: &RowObject) -> Option<u32> {
    let n = store.n_items();
    for i in 0..n {
        if let Some(item) = store.item(i) {
            if item == target.clone().upcast::<glib::Object>() {
                return Some(i);
            }
        }
    }
    None
}

// ------------------------------------------------------- cell bind plumbing

struct Bound {
    obj: RowObject,
    id: glib::SignalHandlerId,
}

/// Set a cell widget's content from `obj` now, and again whenever
/// any of the object's properties change; unbind_cell disconnects.
fn bind_cell<W: IsA<gtk4::Widget>>(
    widget: &W,
    obj: &RowObject,
    update: impl Fn(&RowObject, &W) + 'static,
) {
    // A recycled cell can be re-bound without an intervening
    // unbind (e.g. when a re-sort shuffles items between cells);
    // drop any previous binding first so notify handlers never
    // accumulate on the row object.
    unbind_cell(widget);
    update(obj, widget);
    let w = widget.clone();
    let id = obj.connect_notify_local(None, move |o, _| update(o, &w));
    unsafe {
        widget.set_data("bound", Bound { obj: obj.clone(), id });
    }
}

fn unbind_cell<W: IsA<gtk4::Widget>>(widget: &W) {
    if let Some(b) = unsafe { widget.steal_data::<Bound>("bound") } {
        b.obj.disconnect(b.id);
    }
}

fn cell_of(obj: &glib::Object) -> Option<gtk4::ColumnViewCell> {
    obj.downcast_ref::<gtk4::ColumnViewCell>().cloned()
}

fn item_row(cell: &gtk4::ColumnViewCell) -> Option<RowObject> {
    // The cell's item is the view-model item: a TreeListRow whose
    // own item is the RowObject.
    let item = cell.item()?;
    if let Ok(tlr) = item.clone().downcast::<gtk4::TreeListRow>() {
        tlr.item()?.downcast::<RowObject>().ok()
    } else {
        item.downcast::<RowObject>().ok()
    }
}

type CellUpdate<W> = Rc<dyn Fn(&RowObject, &W)>;

/// A plain text column whose label follows one string property of
/// the row object.
fn text_column(
    title: &str,
    fixed_width: Option<i32>,
    expand: bool,
    update: CellUpdate<gtk4::Label>,
    sorter: gtk4::CustomSorter,
) -> gtk4::ColumnViewColumn {
    let factory = gtk4::SignalListItemFactory::new();
    factory.connect_setup(|_, obj| {
        if let Some(li) = cell_of(obj) {
            let label = gtk4::Label::new(None);
            label.set_xalign(0.0);
            label.set_margin_start(4);
            label.set_margin_end(4);
            li.set_child(Some(&label));
        }
    });
    let bind_update = update.clone();
    factory.connect_bind(move |_, obj| {
        if let Some(li) = cell_of(obj) {
            if let (Some(row), Some(label)) = (item_row(&li), li.child()) {
                if let Ok(label) = label.downcast::<gtk4::Label>() {
                    let u = bind_update.clone();
                    bind_cell(&label, &row, move |o, w| u(o, w));
                }
            }
        }
    });
    factory.connect_unbind(|_, obj| {
        if let Some(li) = cell_of(obj) {
            if let Some(label) = li.child().and_downcast::<gtk4::Label>() {
                unbind_cell(&label);
            }
        }
    });
    let col = gtk4::ColumnViewColumn::new(Some(title), Some(factory));
    col.set_sorter(Some(&sorter));
    col.set_resizable(true);
    col.set_expand(expand);
    if let Some(w) = fixed_width {
        col.set_fixed_width(w);
    }
    col
}

fn cmp_str(a: &str, b: &str) -> std::cmp::Ordering {
    a.cmp(b)
}

fn cmp_f64(a: f64, b: f64) -> std::cmp::Ordering {
    a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal)
}

fn sort_obj(obj: &glib::Object) -> Option<RowObject> {
    if let Some(tlr) = obj.downcast_ref::<gtk4::TreeListRow>() {
        return tlr.item()?.downcast::<RowObject>().ok();
    }
    obj.downcast_ref::<RowObject>().cloned()
}

fn make_sorter<F: Fn(&RowObject, &RowObject) -> std::cmp::Ordering + 'static>(
    f: F,
) -> gtk4::CustomSorter {
    gtk4::CustomSorter::new(move |a, b| -> gtk4::Ordering {
        match (sort_obj(a), sort_obj(b)) {
            (Some(x), Some(y)) => f(&x, &y).into(),
            _ => std::cmp::Ordering::Equal.into(),
        }
    })
}

fn contains_ci(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().contains(needle)
}

// ---------------------------------------------------------------- the page

pub struct ProcessPage {
    pub widget: gtk4::Box,
    window: adw::ApplicationWindow,
    selection: gtk4::SingleSelection,
    root_store: gio::ListStore,
    groups: RefCell<HashMap<String, RowObject>>,
    /// Dependencies-view state: one node per process, its
    /// current parent (None = root), and whether it had children
    /// at the last refresh (for expandability splices).
    tree_nodes: RefCell<HashMap<u32, RowObject>>,
    tree_parent: RefCell<HashMap<u32, Option<u32>>>,
    tree_has_children: RefCell<HashMap<u32, bool>>,
    /// Latest record per PID from the full (unfiltered) sample,
    /// for the Properties dialog.
    last_records: RefCell<HashMap<u32, ProcessRecord>>,
    expanded_memory: RefCell<HashSet<String>>,
    filter_text: Rc<RefCell<String>>,
    filter: gtk4::CustomFilter,
    view_sorter: Option<gtk4::Sorter>,
    columns: HashMap<String, gtk4::ColumnViewColumn>,
    settings: Rc<RefCell<Settings>>,
    view_mode: Rc<RefCell<ViewMode>>,
    my_uid: u32,
    status_fn: Rc<dyn Fn(&str)>,
    refresh_fn: Rc<dyn Fn()>,
}

impl ProcessPage {
    pub fn new(
        window: &adw::ApplicationWindow,
        status_fn: Rc<dyn Fn(&str)>,
        refresh_fn: Rc<dyn Fn()>,
        settings: Rc<RefCell<Settings>>,
    ) -> Rc<ProcessPage> {
        let icons = Rc::new(RefCell::new(IconResolver::new()));
        let filter_text: Rc<RefCell<String>> = Rc::new(RefCell::new(String::new()));
        let view_mode: Rc<RefCell<ViewMode>> =
            Rc::new(RefCell::new(settings.borrow().view_mode));
        let my_uid = unsafe { libc::getuid() };

        // ---- model stack: store -> filter -> tree -> sort -> selection
        let root_store = gio::ListStore::new::<RowObject>();

        let needle = filter_text.clone();
        let filter = gtk4::CustomFilter::new(move |obj| {
            let needle = needle.borrow();
            if needle.is_empty() {
                return true;
            }
            let needle = needle.to_lowercase();
            let row = match obj.downcast_ref::<RowObject>() {
                Some(r) => r,
                None => return false,
            };
            // A row matches when its name matches, or any member
            // (group member, or tree subtree member) matches by
            // name, command line, or exe path.
            if contains_ci(&row.icon_key(), &needle)
                || contains_ci(&row.display_name(), &needle)
            {
                return true;
            }
            row.members().iter().any(|rec| {
                contains_ci(&rec.name, &needle)
                    || contains_ci(&rec.cmdline, &needle)
                    || contains_ci(&rec.exe, &needle)
            })
        });
        let filter_model = gtk4::FilterListModel::new(
            Some(root_store.clone()),
            Some(filter.clone()),
        );

        let tree_mode_for_model = view_mode.clone();
        let tree_model = gtk4::TreeListModel::new(
            filter_model,
            false,
            false,
            move |item| {
                let row = item.downcast_ref::<RowObject>()?;
                match *tree_mode_for_model.borrow() {
                    ViewMode::Grouped => {
                        if row.count() > 1 {
                            Some(row.child_store().upcast::<gio::ListModel>())
                        } else {
                            None
                        }
                    }
                    ViewMode::Tree => {
                        if row.child_len() > 0 {
                            Some(row.child_store().upcast::<gio::ListModel>())
                        } else {
                            None
                        }
                    }
                }
            },
        );
        let sort_model = gtk4::SortListModel::new(
            Some(tree_model),
            None::<gtk4::Sorter>,
        );
        let selection = gtk4::SingleSelection::new(Some(sort_model.clone()));
        selection.set_autoselect(false);
        selection.set_can_unselect(true);

        // ---- columns (built from COLUMN_DEFS so the chooser in
        // Preferences and the table never disagree)
        let view = gtk4::ColumnView::new(Some(selection.clone()));
        view.set_show_row_separators(true);

        // Name column: group icon + text, wrapped in a
        // GtkTreeExpander so group rows can be opened to their
        // member processes.
        let name_factory = gtk4::SignalListItemFactory::new();
        name_factory.connect_setup(|_, obj| {
            if let Some(li) = cell_of(obj) {
                let image = gtk4::Image::new();
                image.set_pixel_size(16);
                let label = gtk4::Label::new(None);
                label.set_xalign(0.0);
                let cell = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
                cell.append(&image);
                cell.append(&label);
                unsafe {
                    cell.set_data("image", image);
                    cell.set_data("label", label);
                }
                let expander = gtk4::TreeExpander::new();
                expander.set_child(Some(&cell));
                li.set_child(Some(&expander));
            }
        });
        let bind_icons = icons.clone();
        name_factory.connect_bind(move |_, obj| {
            if let Some(li) = cell_of(obj) {
                let Some(expander) = li.child().and_downcast::<gtk4::TreeExpander>() else {
                    return;
                };
                let tlr = li
                    .item()
                    .and_then(|o| o.downcast::<gtk4::TreeListRow>().ok());
                expander.set_list_row(tlr.as_ref());
                if let (Some(row), Some(cell)) = (
                    item_row(&li),
                    expander.child().and_downcast::<gtk4::Box>(),
                ) {
                    let icons = bind_icons.clone();
                    bind_cell(&cell, &row, move |o, cell| {
                        let image = unsafe {
                            cell.data::<gtk4::Image>("image")
                                .map(|d| d.as_ref().clone())
                        };
                        let label = unsafe {
                            cell.data::<gtk4::Label>("label")
                                .map(|d| d.as_ref().clone())
                        };
                        if let Some(label) = label {
                            label.set_text(&o.display_name());
                        }
                        if let Some(image) = image {
                            // Group rows (grouped view) and every
                            // row of the tree view carry an icon
                            // key; grouped-view children do not.
                            if !o.icon_key().is_empty() {
                                let paintable =
                                    icons.borrow_mut().icon_for(&o.icon_key());
                                image.set_paintable(paintable.as_ref());
                                image.set_visible(true);
                            } else {
                                image.set_paintable(None::<&gtk4::gdk::Paintable>);
                                image.set_visible(false);
                            }
                        }
                        cell.set_tooltip_text(Some(&o.tooltip()));
                    });
                }
            }
        });
        name_factory.connect_unbind(|_, obj| {
            if let Some(li) = cell_of(obj) {
                if let Some(expander) = li.child().and_downcast::<gtk4::TreeExpander>() {
                    if let Some(cell) = expander.child().and_downcast::<gtk4::Box>() {
                        unbind_cell(&cell);
                    }
                    expander.set_list_row(None);
                }
            }
        });
        let name_col = gtk4::ColumnViewColumn::new(Some("Name"), Some(name_factory));
        name_col.set_sorter(Some(&make_sorter(|a, b| {
            cmp_str(&a.display_name(), &b.display_name())
        })));
        name_col.set_resizable(true);
        name_col.set_expand(true);
        name_col.set_fixed_width(220);

        let mut columns: HashMap<String, gtk4::ColumnViewColumn> = HashMap::new();
        let mut cpu_col: Option<gtk4::ColumnViewColumn> = None;
        for (id, title, _, _) in COLUMN_DEFS {
            let col = match *id {
                "name" => name_col.clone(),
                "pid" => text_column(
                    title,
                    Some(60),
                    false,
                    Rc::new(|o: &RowObject, w: &gtk4::Label| {
                        if o.pid() == 0 {
                            w.set_text("");
                        } else {
                            w.set_text(&o.pid().to_string());
                        }
                    }),
                    make_sorter(|a, b| a.pid().cmp(&b.pid())),
                ),
                "user" => text_column(
                    title,
                    Some(90),
                    false,
                    Rc::new(|o: &RowObject, w: &gtk4::Label| w.set_text(&o.user())),
                    make_sorter(|a, b| cmp_str(&a.user(), &b.user())),
                ),
                "cpu" => {
                    let c = text_column(
                        title,
                        Some(70),
                        false,
                        Rc::new(|o: &RowObject, w: &gtk4::Label| w.set_text(&o.cpu_text())),
                        make_sorter(|a, b| cmp_f64(a.cpu(), b.cpu())),
                    );
                    cpu_col = Some(c.clone());
                    c
                }
                "memory" => text_column(
                    title,
                    Some(90),
                    false,
                    Rc::new(|o: &RowObject, w: &gtk4::Label| w.set_text(&o.mem_text())),
                    make_sorter(|a, b| cmp_f64(a.mem_mb(), b.mem_mb())),
                ),
                "virt" => text_column(
                    title,
                    Some(95),
                    false,
                    Rc::new(|o: &RowObject, w: &gtk4::Label| w.set_text(&o.virt_text())),
                    make_sorter(|a, b| cmp_f64(a.virt_mb(), b.virt_mb())),
                ),
                "shared" => text_column(
                    title,
                    Some(95),
                    false,
                    Rc::new(|o: &RowObject, w: &gtk4::Label| w.set_text(&o.shared_text())),
                    make_sorter(|a, b| cmp_f64(a.shared_mb(), b.shared_mb())),
                ),
                "cpu_time" => text_column(
                    title,
                    Some(85),
                    false,
                    Rc::new(|o: &RowObject, w: &gtk4::Label| {
                        w.set_text(&o.cpu_time_text())
                    }),
                    make_sorter(|a, b| cmp_f64(a.cpu_time(), b.cpu_time())),
                ),
                "started" => text_column(
                    title,
                    Some(115),
                    false,
                    Rc::new(|o: &RowObject, w: &gtk4::Label| {
                        w.set_text(&o.started_text())
                    }),
                    make_sorter(|a, b| a.started().cmp(&b.started())),
                ),
                "nice" => text_column(
                    title,
                    Some(70),
                    false,
                    Rc::new(|o: &RowObject, w: &gtk4::Label| w.set_text(&o.nice_text())),
                    make_sorter(|a, b| a.nice().cmp(&b.nice())),
                ),
                "disk_read" => text_column(
                    title,
                    Some(90),
                    false,
                    Rc::new(|o: &RowObject, w: &gtk4::Label| w.set_text(&o.rd_text())),
                    make_sorter(|a, b| cmp_f64(a.rd_bps(), b.rd_bps())),
                ),
                "disk_write" => text_column(
                    title,
                    Some(90),
                    false,
                    Rc::new(|o: &RowObject, w: &gtk4::Label| w.set_text(&o.wr_text())),
                    make_sorter(|a, b| cmp_f64(a.wr_bps(), b.wr_bps())),
                ),
                "disk_read_total" => text_column(
                    title,
                    Some(105),
                    false,
                    Rc::new(|o: &RowObject, w: &gtk4::Label| {
                        w.set_text(&o.rd_total_text())
                    }),
                    make_sorter(|a, b| cmp_f64(a.rd_total(), b.rd_total())),
                ),
                "disk_write_total" => text_column(
                    title,
                    Some(105),
                    false,
                    Rc::new(|o: &RowObject, w: &gtk4::Label| {
                        w.set_text(&o.wr_total_text())
                    }),
                    make_sorter(|a, b| cmp_f64(a.wr_total(), b.wr_total())),
                ),
                "state" => text_column(
                    title,
                    Some(90),
                    false,
                    Rc::new(|o: &RowObject, w: &gtk4::Label| w.set_text(&o.state())),
                    make_sorter(|a, b| cmp_str(&a.state(), &b.state())),
                ),
                _ => continue,
            };
            col.set_visible(settings.borrow().column_visible(id));
            view.append_column(&col);
            columns.insert(id.to_string(), col);
        }

        // Sorting: the view's own ColumnViewSorter must be the
        // SortListModel's sorter (GTK >= 4.10); sort_by_column and
        // header clicks then drive it. Default sort: aggregated
        // CPU descending.
        sort_model.set_sorter(view.sorter().as_ref());
        if let Some(cpu_col) = &cpu_col {
            view.sort_by_column(Some(cpu_col), gtk4::SortType::Descending);
        }
        let view_sorter = view.sorter();

        // ---- layout: view controls + search, list, action buttons
        let page_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);

        let controls = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        controls.set_margin_start(6);
        controls.set_margin_end(6);
        controls.set_margin_top(6);
        controls.set_margin_bottom(6);
        let mode_dropdown = gtk4::DropDown::from_strings(&[
            "Grouped by application",
            "Process tree",
        ]);
        mode_dropdown.set_tooltip_text(Some("How processes are arranged"));
        let filter_dropdown = gtk4::DropDown::from_strings(&[
            "All processes",
            "My processes",
            "Active processes",
        ]);
        filter_dropdown.set_tooltip_text(Some("Which processes are shown"));
        {
            let s = settings.borrow();
            mode_dropdown.set_selected(match s.view_mode {
                ViewMode::Grouped => 0,
                ViewMode::Tree => 1,
            });
            filter_dropdown.set_selected(match s.view_filter {
                ViewFilter::All => 0,
                ViewFilter::Mine => 1,
                ViewFilter::Active => 2,
            });
        }
        let search_entry = gtk4::SearchEntry::new();
        search_entry.set_placeholder_text(Some("Filter processes by name..."));
        search_entry.set_hexpand(true);
        controls.append(&mode_dropdown);
        controls.append(&filter_dropdown);
        controls.append(&search_entry);
        page_box.append(&controls);

        let scrolled = gtk4::ScrolledWindow::new();
        scrolled.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);
        scrolled.set_vexpand(true);
        scrolled.set_child(Some(&view));
        page_box.append(&scrolled);

        let btn_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        btn_box.set_margin_start(6);
        btn_box.set_margin_end(6);
        btn_box.set_margin_top(6);
        btn_box.set_margin_bottom(6);
        let spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        btn_box.append(&spacer);
        let props_btn = gtk4::Button::with_label("Properties");
        let stop_btn = gtk4::Button::with_label("Stop");
        let cont_btn = gtk4::Button::with_label("Continue");
        let prio_btn = gtk4::MenuButton::builder().label("Set priority").build();
        let end_btn = gtk4::Button::with_label("End Task");
        let kill_btn = gtk4::Button::with_label("Force Kill");
        btn_box.append(&props_btn);
        btn_box.append(&stop_btn);
        btn_box.append(&cont_btn);
        btn_box.append(&prio_btn);
        btn_box.append(&end_btn);
        btn_box.append(&kill_btn);
        page_box.append(&btn_box);

        let page = Rc::new(ProcessPage {
            widget: page_box,
            window: window.clone(),
            selection,
            root_store,
            groups: RefCell::new(HashMap::new()),
            tree_nodes: RefCell::new(HashMap::new()),
            tree_parent: RefCell::new(HashMap::new()),
            tree_has_children: RefCell::new(HashMap::new()),
            last_records: RefCell::new(HashMap::new()),
            expanded_memory: RefCell::new(HashSet::new()),
            filter_text,
            filter,
            view_sorter,
            columns,
            settings: settings.clone(),
            view_mode,
            my_uid,
            status_fn,
            refresh_fn,
        });

        // ---- view controls wiring
        {
            let page = page.clone();
            mode_dropdown.connect_selected_notify(move |dd| {
                let mode = if dd.selected() == 1 {
                    ViewMode::Tree
                } else {
                    ViewMode::Grouped
                };
                page.set_view_mode(mode);
            });
        }
        {
            let page = page.clone();
            filter_dropdown.connect_selected_notify(move |dd| {
                let vf = match dd.selected() {
                    1 => ViewFilter::Mine,
                    2 => ViewFilter::Active,
                    _ => ViewFilter::All,
                };
                {
                    let mut s = page.settings.borrow_mut();
                    if s.view_filter != vf {
                        s.view_filter = vf;
                        s.save();
                    }
                }
                (page.refresh_fn)();
            });
        }

        // ---- search wiring
        {
            let page = page.clone();
            search_entry.connect_search_changed(move |entry| {
                *page.filter_text.borrow_mut() = entry.text().to_string();
                page.filter.changed(gtk4::FilterChange::Different);
                page.apply_expansion();
            });
        }
        search_entry.connect_stop_search(|entry| {
            entry.set_text("");
        });

        // ---- priority popover (five levels, no Realtime, plus
        // a custom nice value)
        {
            let popover = gtk4::Popover::new();
            let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
            vbox.set_margin_start(6);
            vbox.set_margin_end(6);
            vbox.set_margin_top(6);
            vbox.set_margin_bottom(6);
            for (label, nice) in [
                ("High", -10),
                ("Above normal", -5),
                ("Normal", 0),
                ("Below normal", 5),
                ("Low", 10),
            ] {
                let btn = gtk4::Button::with_label(label);
                btn.set_has_frame(false);
                btn.set_halign(gtk4::Align::Fill);
                let page = page.clone();
                let pop = popover.clone();
                btn.connect_clicked(move |_| {
                    page.do_set_priority(nice, label);
                    pop.popdown();
                });
                vbox.append(&btn);
            }

            let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
            sep.set_margin_top(4);
            sep.set_margin_bottom(4);
            vbox.append(&sep);
            let custom_lbl = gtk4::Label::new(Some("Custom nice value"));
            custom_lbl.set_halign(gtk4::Align::Start);
            vbox.append(&custom_lbl);
            let adj = gtk4::Adjustment::new(0.0, -20.0, 19.0, 1.0, 5.0, 0.0);
            let custom_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            let scale = gtk4::Scale::new(gtk4::Orientation::Horizontal, Some(&adj));
            scale.set_draw_value(false);
            scale.set_hexpand(true);
            scale.set_size_request(140, -1);
            let spin = gtk4::SpinButton::new(Some(&adj), 1.0, 0);
            spin.set_numeric(true);
            let apply_btn = gtk4::Button::with_label("Apply");
            custom_row.append(&scale);
            custom_row.append(&spin);
            custom_row.append(&apply_btn);
            vbox.append(&custom_row);
            {
                let page = page.clone();
                let pop = popover.clone();
                apply_btn.connect_clicked(move |_| {
                    let nice = adj.value().round() as i32;
                    page.do_set_priority(nice, "Custom");
                    pop.popdown();
                });
            }

            popover.set_child(Some(&vbox));
            prio_btn.set_popover(Some(&popover));
        }

        {
            let page = page.clone();
            end_btn.connect_clicked(move |_| page.do_kill(false));
        }
        {
            let page = page.clone();
            kill_btn.connect_clicked(move |_| page.do_kill(true));
        }
        {
            let page = page.clone();
            stop_btn.connect_clicked(move |_| page.do_stop_continue(true));
        }
        {
            let page = page.clone();
            cont_btn.connect_clicked(move |_| page.do_stop_continue(false));
        }
        {
            let page = page.clone();
            props_btn.connect_clicked(move |_| page.do_properties());
        }
        {
            let page = page.clone();
            view.connect_activate(move |_, pos| {
                page.open_properties_at(pos);
            });
        }

        page
    }

    // ------------------------------------------------------------ view mode

    /// Switch between the grouped and the dependencies (tree)
    /// arrangement. The model is rebuilt from scratch under the
    /// new arrangement on the next refresh.
    pub fn set_view_mode(self: &Rc<Self>, mode: ViewMode) {
        if *self.view_mode.borrow() == mode {
            return;
        }
        *self.view_mode.borrow_mut() = mode;
        {
            let mut s = self.settings.borrow_mut();
            s.view_mode = mode;
            s.save();
        }
        self.root_store.remove_all();
        self.groups.borrow_mut().clear();
        self.tree_nodes.borrow_mut().clear();
        self.tree_parent.borrow_mut().clear();
        self.tree_has_children.borrow_mut().clear();
        (self.refresh_fn)();
    }

    /// Re-apply the persisted column visibility (Preferences
    /// toggles call this after changing the settings).
    pub fn apply_column_visibility(&self) {
        let s = self.settings.borrow();
        for (id, _, _, _) in COLUMN_DEFS {
            if let Some(col) = self.columns.get(*id) {
                col.set_visible(s.column_visible(id));
            }
        }
    }

    fn view_filter_pass(&self, rec: &ProcessRecord) -> bool {
        match self.settings.borrow().view_filter {
            ViewFilter::All => true,
            ViewFilter::Mine => rec.uid == self.my_uid,
            // Active: running right now, or used CPU since the
            // last sample.
            ViewFilter::Active => rec.state == 'R' || rec.cpu_percent > 0.0,
        }
    }

    // ------------------------------------------------------------ refresh

    /// Reconcile the model against a fresh process sample.
    /// `core_count` feeds the Solaris-mode CPU divisor.
    pub fn refresh(&self, processes: &[ProcessRecord], core_count: usize) {
        {
            let mut last = self.last_records.borrow_mut();
            last.clear();
            for rec in processes {
                last.insert(rec.pid, rec.clone());
            }
        }
        let cpu_div = {
            let s = self.settings.borrow();
            if s.solaris && core_count > 0 {
                core_count as f64
            } else {
                1.0
            }
        };
        let visible: Vec<ProcessRecord> = processes
            .iter()
            .filter(|r| self.view_filter_pass(r))
            .cloned()
            .collect();

        self.capture_expansion();
        let saved_selection = self.capture_selection();

        match *self.view_mode.borrow() {
            ViewMode::Grouped => self.refresh_grouped(&visible, cpu_div),
            ViewMode::Tree => self.refresh_tree(&visible, cpu_div),
        }

        // Row values were updated in place, which the sort model
        // cannot observe: ask for a full re-sort so the order
        // tracks the live values (default: CPU descending).
        if let Some(sorter) = &self.view_sorter {
            sorter.changed(gtk4::SorterChange::Different);
        }

        self.apply_expansion();
        if let Some(sel) = saved_selection {
            self.restore_selection(&sel);
        }
    }

    fn refresh_grouped(&self, processes: &[ProcessRecord], cpu_div: f64) {
        let groups = build_groups(processes);

        let mut handled: HashSet<String> = HashSet::new();
        for g in &groups {
            let existing = self.groups.borrow().get(&g.key).cloned();
            match existing {
                Some(obj) => {
                    let was_multi = obj.was_multi();
                    let multi = g.members.len() > 1;
                    update_group_row(&obj, g, cpu_div);
                    if multi {
                        reconcile_children(&obj, g, cpu_div);
                    }
                    obj.set_was_multi(multi);
                    if was_multi != multi {
                        // The group's 1 <-> many shape changed:
                        // splice the row out and back in so the
                        // TreeListModel re-asks for its children.
                        if let Some(pos) = find_position(&self.root_store, &obj) {
                            self.root_store.remove(pos);
                            self.root_store.insert(pos, &obj);
                        }
                    }
                }
                None => {
                    let obj = RowObject::new();
                    update_group_row(&obj, g, cpu_div);
                    let multi = g.members.len() > 1;
                    if multi {
                        reconcile_children(&obj, g, cpu_div);
                    }
                    obj.set_was_multi(multi);
                    self.root_store.append(&obj);
                    self.groups.borrow_mut().insert(g.key.clone(), obj);
                }
            }
            handled.insert(g.key.clone());
        }

        let dead: Vec<String> = self
            .groups
            .borrow()
            .keys()
            .filter(|k| !handled.contains(*k))
            .cloned()
            .collect();
        for key in dead {
            if let Some(obj) = self.groups.borrow_mut().remove(&key) {
                if let Some(pos) = find_position(&self.root_store, &obj) {
                    self.root_store.remove(pos);
                }
            }
        }
    }

    /// The dependencies view: one node per process, parented by
    /// PPID. A process whose parent is not in the (filtered) set
    /// becomes a root.
    fn refresh_tree(&self, processes: &[ProcessRecord], cpu_div: f64) {
        let pid_set: HashSet<u32> = processes.iter().map(|r| r.pid).collect();
        let by_pid: HashMap<u32, &ProcessRecord> =
            processes.iter().map(|r| (r.pid, r)).collect();
        let parent_of = |rec: &ProcessRecord| -> Option<u32> {
            if rec.ppid != 0 && rec.ppid != rec.pid && pid_set.contains(&rec.ppid) {
                Some(rec.ppid)
            } else {
                None
            }
        };
        let mut children_of: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut roots: Vec<u32> = Vec::new();
        for rec in processes {
            match parent_of(rec) {
                Some(p) => children_of.entry(p).or_default().push(rec.pid),
                None => roots.push(rec.pid),
            }
        }

        let mut nodes = self.tree_nodes.borrow_mut();
        let mut parents = self.tree_parent.borrow_mut();
        let mut has_kids = self.tree_has_children.borrow_mut();

        // Create/update every node.
        for rec in processes {
            let node = nodes
                .entry(rec.pid)
                .or_insert_with(RowObject::new)
                .clone();
            set_proc_row(&node, rec, &format!("pid:{}", rec.pid), cpu_div);
            set_if!(node, is_group, set_is_group, false);
            set_if!(node, icon_key, set_icon_key, rec.group_name());
            node.set_members(vec![rec.clone()]);
        }

        // Move nodes whose parent changed (including first
        // placement).
        for rec in processes {
            let want = parent_of(rec);
            let placed = parents.contains_key(&rec.pid);
            if placed && parents.get(&rec.pid).copied() == Some(want) {
                continue;
            }
            let node = nodes.get(&rec.pid).unwrap().clone();
            if placed {
                let old_store = match parents.get(&rec.pid).copied().flatten() {
                    None => Some(self.root_store.clone()),
                    Some(p) => nodes.get(&p).map(|n| n.child_store()),
                };
                if let Some(store) = old_store {
                    if let Some(pos) = find_position(&store, &node) {
                        store.remove(pos);
                    }
                }
            }
            match want {
                None => self.root_store.append(&node),
                Some(p) => {
                    if let Some(parent) = nodes.get(&p) {
                        parent.child_store().append(&node);
                    }
                }
            }
            parents.insert(rec.pid, want);
        }

        // Expandability flips: splice the node out and back in so
        // the TreeListModel re-asks for its children.
        for rec in processes {
            let has = children_of
                .get(&rec.pid)
                .map(|v| !v.is_empty())
                .unwrap_or(false);
            if has_kids.get(&rec.pid).copied() != Some(has) {
                has_kids.insert(rec.pid, has);
                let node = nodes.get(&rec.pid).unwrap().clone();
                let store = match parents.get(&rec.pid).copied().flatten() {
                    None => Some(self.root_store.clone()),
                    Some(p) => nodes.get(&p).map(|n| n.child_store()),
                };
                if let Some(store) = store {
                    if let Some(pos) = find_position(&store, &node) {
                        store.remove(pos);
                        store.insert(pos, &node);
                    }
                }
            }
        }

        // Root rows carry their whole subtree as filter members,
        // so the text filter can match a root through any of its
        // descendants.
        for root_pid in &roots {
            let mut members: Vec<ProcessRecord> = Vec::new();
            let mut stack = vec![*root_pid];
            while let Some(p) = stack.pop() {
                if let Some(rec) = by_pid.get(&p) {
                    members.push((*rec).clone());
                }
                if let Some(kids) = children_of.get(&p) {
                    stack.extend(kids.iter().copied());
                }
            }
            if let Some(node) = nodes.get(root_pid) {
                node.set_members(members);
            }
        }

        // Remove dead nodes (their children were re-placed above:
        // a dead parent is absent from the pid set, so its
        // children computed a new parent this same refresh).
        let dead: Vec<u32> = nodes
            .keys()
            .filter(|pid| !pid_set.contains(pid))
            .copied()
            .collect();
        for pid in dead {
            if let Some(node) = nodes.get(&pid).cloned() {
                let store = match parents.get(&pid).copied().flatten() {
                    None => Some(self.root_store.clone()),
                    Some(p) => nodes.get(&p).map(|n| n.child_store()),
                };
                if let Some(store) = store {
                    if let Some(pos) = find_position(&store, &node) {
                        store.remove(pos);
                    }
                }
            }
            nodes.remove(&pid);
            parents.remove(&pid);
            has_kids.remove(&pid);
        }
    }

    fn capture_expansion(&self) {
        let mut mem = self.expanded_memory.borrow_mut();
        let n = self.selection.n_items();
        for i in 0..n {
            if let Some(row) = self
                .selection
                .item(i)
                .and_then(|o| o.downcast::<gtk4::TreeListRow>().ok())
            {
                // Only expandable rows carry expansion state;
                // leaf rows (group children, childless tree
                // nodes) are skipped so their keys never evict a
                // parent's entry.
                if row.is_expandable() {
                    if let Some(obj) = sort_obj(&row.clone().upcast::<glib::Object>()) {
                        if row.is_expanded() {
                            mem.insert(obj.key());
                        } else {
                            mem.remove(&obj.key());
                        }
                    }
                }
            }
        }
    }

    fn apply_expansion(&self) {
        let mem = self.expanded_memory.borrow();
        if mem.is_empty() {
            return;
        }
        // Expanding a row can reveal deeper rows that also need
        // expanding; repeat until a full pass changes nothing
        // (bounded by a generous pass count).
        for _ in 0..16 {
            let mut progressed = false;
            let n = self.selection.n_items();
            for i in 0..n {
                if let Some(row) = self
                    .selection
                    .item(i)
                    .and_then(|o| o.downcast::<gtk4::TreeListRow>().ok())
                {
                    if !row.is_expanded() {
                        if let Some(obj) = sort_obj(&row.clone().upcast::<glib::Object>()) {
                            if mem.contains(&obj.key()) {
                                row.set_expanded(true);
                                progressed = true;
                            }
                        }
                    }
                }
            }
            if !progressed {
                break;
            }
        }
    }

    fn capture_selection(&self) -> Option<(String, Option<i32>)> {
        let item = self.selection.selected_item()?;
        let row = item.downcast::<gtk4::TreeListRow>().ok()?;
        let obj = row.item()?.downcast::<RowObject>().ok()?;
        if obj.is_group() {
            Some((obj.key(), None))
        } else {
            Some((obj.key(), Some(obj.pid())))
        }
    }

    fn restore_selection(&self, sel: &(String, Option<i32>)) {
        let n = self.selection.n_items();
        for i in 0..n {
            if let Some(obj) = self
                .selection
                .item(i)
                .and_then(|o| o.downcast::<gtk4::TreeListRow>().ok())
                .and_then(|row| row.item())
                .and_then(|o| o.downcast::<RowObject>().ok())
            {
                let hit = match sel.1 {
                    None => obj.is_group() && obj.key() == sel.0,
                    Some(pid) => !obj.is_group() && obj.pid() == pid,
                };
                if hit {
                    self.selection.set_selected(i);
                    return;
                }
            }
        }
    }

    fn selected_row(&self) -> Option<RowObject> {
        let item = self.selection.selected_item()?;
        let row = item.downcast::<gtk4::TreeListRow>().ok()?;
        row.item()?.downcast::<RowObject>().ok()
    }

    // ------------------------------------------------------------ actions

    fn do_kill(self: &Rc<Self>, force: bool) {
        let row = match self.selected_row() {
            Some(r) => r,
            None => {
                (self.status_fn)("No process selected.");
                return;
            }
        };
        let targets = row.targets();
        if targets.is_empty() {
            (self.status_fn)("Nothing to end.");
            return;
        }
        if force {
            let dialog = gtk4::AlertDialog::builder()
                .modal(true)
                .message(format!(
                    "Force kill {} process(es)? They will not get a chance to clean up.",
                    targets.len()
                ))
                .buttons(["Cancel", "Force Kill"])
                .cancel_button(0)
                .default_button(0)
                .build();
            let page = self.clone();
            dialog.choose(
                Some(&self.window),
                gio::Cancellable::NONE,
                move |res| match res {
                    Ok(1) => page.kill_targets(&targets, true),
                    _ => (page.status_fn)("Force kill cancelled."),
                },
            );
        } else {
            self.kill_targets(&targets, false);
        }
    }

    fn kill_targets(&self, targets: &[(u32, u32)], force: bool) {
        let own_uid = unsafe { libc::getuid() };
        let sig = if force { libc::SIGKILL } else { libc::SIGTERM };
        let mut sent = 0usize;
        let mut skipped = 0usize;
        let mut failed = 0usize;
        let mut last_err = 0i32;
        for &(pid, uid) in targets {
            if own_uid != 0 && uid != own_uid {
                skipped += 1; // not ours to signal
            } else if unsafe { libc::kill(pid as i32, sig) } == 0 {
                sent += 1;
            } else {
                failed += 1;
                last_err = std::io::Error::last_os_error()
                    .raw_os_error()
                    .unwrap_or(0);
            }
        }

        let mut msg = if force {
            format!("Force killed {} process(es)", sent)
        } else {
            format!("Sent SIGTERM to {} process(es)", sent)
        };
        if skipped > 0 {
            msg += &format!("; skipped {} owned by other users", skipped);
        }
        if failed > 0 {
            let err = match last_err {
                libc::EPERM => "permission denied".to_string(),
                libc::ESRCH => "already gone".to_string(),
                e => format!("errno {}", e),
            };
            msg += &format!("; {} failed ({})", failed, err);
        }
        (self.status_fn)(&msg);
        (self.refresh_fn)();
    }

    /// Stop (SIGSTOP) or Continue (SIGCONT) the selection, with
    /// the same own-processes-only rule and status reporting as
    /// the kill actions.
    fn do_stop_continue(self: &Rc<Self>, stop: bool) {
        let row = match self.selected_row() {
            Some(r) => r,
            None => {
                (self.status_fn)("No process selected.");
                return;
            }
        };
        let targets = row.targets();
        if targets.is_empty() {
            (self.status_fn)("Nothing to stop or continue.");
            return;
        }
        let sig = if stop { libc::SIGSTOP } else { libc::SIGCONT };
        let verb = if stop { "Stopped" } else { "Continued" };
        let own_uid = unsafe { libc::getuid() };
        let mut sent = 0usize;
        let mut skipped = 0usize;
        let mut failed = 0usize;
        let mut last_err = 0i32;
        for &(pid, uid) in &targets {
            if own_uid != 0 && uid != own_uid {
                skipped += 1;
            } else if unsafe { libc::kill(pid as i32, sig) } == 0 {
                sent += 1;
            } else {
                failed += 1;
                last_err = std::io::Error::last_os_error()
                    .raw_os_error()
                    .unwrap_or(0);
            }
        }
        let mut msg = format!("{} {} process(es)", verb, sent);
        if skipped > 0 {
            msg += &format!("; skipped {} owned by other users", skipped);
        }
        if failed > 0 {
            let err = match last_err {
                libc::EPERM => "permission denied".to_string(),
                libc::ESRCH => "already gone".to_string(),
                e => format!("errno {}", e),
            };
            msg += &format!("; {} failed ({})", failed, err);
        }
        (self.status_fn)(&msg);
        (self.refresh_fn)();
    }

    fn do_set_priority(&self, nice: i32, level: &str) {
        let row = match self.selected_row() {
            Some(r) => r,
            None => {
                (self.status_fn)("No process selected.");
                return;
            }
        };
        let targets = row.targets();
        if targets.is_empty() {
            (self.status_fn)("Nothing to set priority on.");
            return;
        }

        let own_uid = unsafe { libc::getuid() };
        let mut done = 0usize;
        let mut denied = 0usize;
        let mut skipped = 0usize;
        let mut failed = 0usize;
        let mut last_err = 0i32;
        for &(pid, uid) in &targets {
            if own_uid != 0 && uid != own_uid {
                skipped += 1; // not ours to renice
            } else if unsafe {
                libc::setpriority(libc::PRIO_PROCESS, pid, nice)
            } == 0
            {
                done += 1;
            } else {
                last_err = std::io::Error::last_os_error()
                    .raw_os_error()
                    .unwrap_or(0);
                if last_err == libc::EPERM || last_err == libc::EACCES {
                    denied += 1;
                } else {
                    failed += 1;
                }
            }
        }

        let mut msg = format!(
            "Priority {} (nice {}) set for {} of {} processes",
            level,
            nice,
            done,
            targets.len()
        );
        if denied > 0 {
            msg += &format!(" ({} not permitted)", denied);
        }
        if skipped > 0 {
            msg += &format!(" ({} owned by other users)", skipped);
        }
        if failed > 0 {
            let err = if last_err == libc::ESRCH {
                "already gone".to_string()
            } else {
                format!("errno {}", last_err)
            };
            msg += &format!(" ({} failed ({}))", failed, err);
        }
        (self.status_fn)(&msg);
    }

    // ------------------------------------------------------------ properties

    /// The latest record for the selected row, when the row is a
    /// single process (a tree row, a group child, or a
    /// single-process group).
    fn selected_record(&self) -> Option<ProcessRecord> {
        let row = self.selected_row()?;
        if row.is_group() && row.count() > 1 {
            return None;
        }
        let pid = row.pid();
        if pid <= 0 {
            return None;
        }
        self.last_records.borrow().get(&(pid as u32)).cloned()
    }

    fn do_properties(&self) {
        match self.selected_record() {
            Some(rec) => proc_dialogs::show_properties(&self.window, &rec),
            None => {
                if self.selected_row().is_some() {
                    (self.status_fn)(
                        "Properties show a single process — expand the group and select one of its processes.",
                    );
                } else {
                    (self.status_fn)("No process selected.");
                }
            }
        }
    }

    fn open_properties_at(&self, pos: u32) {
        let Some(item) = self.selection.item(pos) else {
            return;
        };
        let Ok(row) = item.downcast::<gtk4::TreeListRow>() else {
            return;
        };
        let Some(obj) = row
            .item()
            .and_then(|o| o.downcast::<RowObject>().ok())
        else {
            return;
        };
        if obj.is_group() && obj.count() > 1 {
            return; // double-click on a group is for expanding
        }
        let pid = obj.pid();
        if pid <= 0 {
            return;
        }
        if let Some(rec) = self.last_records.borrow().get(&(pid as u32)).cloned() {
            proc_dialogs::show_properties(&self.window, &rec);
        }
    }
}
