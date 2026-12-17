// Task Manager — a Windows 10 Task Manager-style system monitor
// for Linux, written in Rust with GTK 4 and libadwaita. It reads
// everything from /proc and sysfs — no root required and no
// external tools are shelled out to.
//
// Pages: Processes (grouped by application), Performance (CPU,
// memory, disk, network, and AMD GPU when present), and File
// Systems. Everything refreshes on the interval chosen in
// Preferences (one second by default).

mod app_icons;
mod format;
mod fs_page;
mod gpu_source;
mod graph;
mod history;
mod objects;
mod perf_page;
mod proc_dialogs;
mod process_page;
mod proc_source;
mod settings;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::{AdwApplicationWindowExt, AdwDialogExt};

use gpu_source::GpuInfo;
use perf_page::{Histories, PerfPage};
use proc_source::{DiskInfo, MemoryInfo, NetInfo, Sampler};
use process_page::ProcessPage;
use fs_page::FsPage;
use settings::{Settings, COLUMN_DEFS, INTERVAL_CHOICES};

/// One second of sampled system state, shared by the pages.
#[derive(Clone)]
pub struct Snapshot {
    pub process_count: usize,
    pub total_cpu: f64,
    pub per_core: Vec<f64>,
    pub mem: MemoryInfo,
    pub disk: DiskInfo,
    pub net: NetInfo,
    pub gpu: Option<GpuInfo>,
    pub cpu_model: String,
    pub cpu_mhz: f64,
    pub uptime: f64,
}

struct Core {
    sampler: Sampler,
    cpu_model: String,
    cpu_mhz: f64,
    gpu_present: bool,
    histories: Histories,
}

fn build_ui(app: &adw::Application) {
    // Persistent settings (update interval, network units,
    // Solaris mode, view arrangement, column visibility).
    let settings = Rc::new(RefCell::new(Settings::load()));

    // GPU presence is decided once at startup (the Performance
    // resource row only exists then), as in the Ada app.
    let gpu_present = gpu_source::present();
    let histories = Histories::new();
    let sampler = Sampler::new();
    let cpu_model = sampler.cpu_model();
    let cpu_mhz = sampler.cpu_speed_mhz();
    let core = Rc::new(RefCell::new(Core {
        sampler,
        cpu_model,
        cpu_mhz,
        gpu_present,
        histories: histories.clone(),
    }));

    // ---- window and header bar
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Task Manager")
        .default_width(1000)
        .default_height(680)
        .build();

    let about_action = gio::SimpleAction::new("about", None);
    {
        let win = window.clone();
        about_action.connect_activate(move |_, _| {
            let dialog = adw::AboutDialog::builder()
                .application_name("Task Manager")
                .application_icon("taskmgr-gtk")
                .developer_name("Andrew Kordula")
                .copyright("Copyright (C) 2026 Andrew Kordula")
                .license_type(gtk4::License::Gpl30)
                .version(env!("CARGO_PKG_VERSION"))
                .comments(
                    "A system monitor for Linux. Processes are grouped by \
                     application, with their combined CPU, memory, and disk \
                     use, or shown as a parent–child tree; you can search, \
                     end, stop, or change the priority of your own \
                     processes. Live graphs cover the CPU, memory and swap, \
                     disks, network, and AMD graphics, alongside a table of \
                     mounted file systems. Everything is read from /proc \
                     and sysfs — no root required.",
                )
                .build();
            dialog.present(Some(&win));
        });
    }
    app.add_action(&about_action);

    let menu = gio::Menu::new();
    menu.append(Some("About Task Manager"), Some("app.about"));
    let menu_button = gtk4::MenuButton::builder()
        .icon_name("view-more-horizontal-symbolic")
        .menu_model(&menu)
        .build();
    let header_bar = adw::HeaderBar::new();
    header_bar.pack_end(&menu_button);

    // ---- status line with the action-message hold: an action
    // outcome stays visible for ~5 seconds instead of being
    // overwritten by the next per-second refresh.
    let status_label = gtk4::Label::new(Some(""));
    status_label.set_halign(gtk4::Align::Start);
    status_label.set_margin_start(8);
    status_label.set_margin_top(3);
    status_label.set_margin_bottom(3);
    let sticky_until: Rc<RefCell<Option<Instant>>> = Rc::new(RefCell::new(None));
    let status_fn: Rc<dyn Fn(&str)> = {
        let label = status_label.clone();
        let sticky = sticky_until.clone();
        Rc::new(move |msg: &str| {
            label.set_text(msg);
            *sticky.borrow_mut() = Some(Instant::now() + Duration::from_secs(5));
        })
    };

    // The process page asks for an immediate refresh after a kill;
    // the real refresh closure only exists once every page is
    // built, so it goes through this indirection.
    let refresh_handle: Rc<RefCell<Option<Rc<dyn Fn()>>>> =
        Rc::new(RefCell::new(None));
    let refresh_fn: Rc<dyn Fn()> = {
        let handle = refresh_handle.clone();
        Rc::new(move || {
            if let Some(f) = handle.borrow().as_ref() {
                f();
            }
        })
    };

    // ---- pages
    let notebook = gtk4::Notebook::new();
    notebook.set_tab_pos(gtk4::PositionType::Top);

    let process_page = ProcessPage::new(&window, status_fn, refresh_fn, settings.clone());
    notebook.append_page(
        &process_page.widget,
        Some(&gtk4::Label::new(Some("Processes"))),
    );

    let perf_page = PerfPage::new(histories, gpu_present, settings.clone());
    notebook.append_page(
        &perf_page.widget,
        Some(&gtk4::Label::new(Some("Performance"))),
    );

    let fs_page = FsPage::new();
    notebook.append_page(
        &fs_page.widget,
        Some(&gtk4::Label::new(Some("File Systems"))),
    );

    let content = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    content.append(&notebook);
    content.append(&status_label);
    notebook.set_vexpand(true);

    let toolbar_view = adw::ToolbarView::new();
    toolbar_view.add_top_bar(&header_bar);
    toolbar_view.set_content(Some(&content));
    window.set_content(Some(&toolbar_view));

    // ---- the per-second refresh
    let refresh: Rc<dyn Fn()> = {
        let core = core.clone();
        let process_page = process_page.clone();
        let perf_page = perf_page.clone();
        let fs_page = fs_page.clone();
        let status_label = status_label.clone();
        let sticky_until = sticky_until.clone();
        Rc::new(move || {
            let snap = {
                let mut core = core.borrow_mut();
                let processes = core.sampler.sample_processes();
                let (total_cpu, per_core) = core.sampler.sample_cpu();
                let mem = core.sampler.sample_memory();
                let disk = core.sampler.sample_disk();
                let net = core.sampler.sample_net();
                let gpu = if core.gpu_present {
                    Some(gpu_source::sample())
                } else {
                    None
                };
                let uptime = core.sampler.uptime_seconds();

                core.histories.cpu.borrow_mut().push(total_cpu);
                core.histories.cpu_cores.borrow_mut().push(&per_core);
                core.histories.mem.borrow_mut().push(mem.used_percent());
                // Disk and network histories hold the COMBINED rate
                // (read+write, receive+send) as a single series;
                // the split figures live in the stats grid and the
                // list summaries.
                core.histories
                    .disk
                    .borrow_mut()
                    .push(disk.read_bps + disk.write_bps);
                core.histories
                    .net
                    .borrow_mut()
                    .push(net.recv_bps + net.send_bps);
                if let Some(g) = gpu.as_ref() {
                    if let Some(u) = g.utilization {
                        core.histories.gpu.borrow_mut().push(u);
                    }
                }

                let snap = Snapshot {
                    process_count: processes.len(),
                    total_cpu,
                    per_core,
                    mem,
                    disk,
                    net,
                    gpu,
                    cpu_model: core.cpu_model.clone(),
                    cpu_mhz: core.cpu_mhz,
                    uptime,
                };
                (snap, processes)
            };
            let (snap, processes) = snap;

            process_page.refresh(&processes, snap.per_core.len());
            perf_page.update(&snap);
            fs_page.refresh();

            let sticky = sticky_until
                .borrow()
                .map(|until| Instant::now() < until)
                .unwrap_or(false);
            if !sticky {
                status_label.set_text(&format!(
                    "Processes: {}    Updated {}",
                    snap.process_count,
                    format::clock_image()
                ));
            }
        })
    };
    *refresh_handle.borrow_mut() = Some(refresh.clone());

    // ---- the refresh timer, re-armable so Preferences can
    // change the interval live
    let timer_id: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    let arm_timer: Rc<dyn Fn()> = {
        let timer_id = timer_id.clone();
        let refresh = refresh.clone();
        let settings = settings.clone();
        Rc::new(move || {
            if let Some(id) = timer_id.borrow_mut().take() {
                id.remove();
            }
            let interval = settings.borrow().update_interval_ms;
            let refresh = refresh.clone();
            let id = glib::timeout_add_local(
                Duration::from_millis(interval as u64),
                move || {
                    refresh();
                    glib::ControlFlow::Continue
                },
            );
            *timer_id.borrow_mut() = Some(id);
        })
    };

    // ---- Preferences (in the "..." menu): applies its changes
    // live -- the timer is re-armed and the column visibility
    // re-applied on every change.
    let on_prefs_changed: Rc<dyn Fn()> = {
        let arm_timer = arm_timer.clone();
        let process_page = process_page.clone();
        Rc::new(move || {
            arm_timer();
            process_page.apply_column_visibility();
        })
    };
    let prefs_action = gio::SimpleAction::new("preferences", None);
    {
        let win = window.clone();
        let settings = settings.clone();
        let on_prefs_changed = on_prefs_changed.clone();
        prefs_action.connect_activate(move |_, _| {
            show_preferences(&win, &settings, &on_prefs_changed);
        });
    }
    app.add_action(&prefs_action);
    menu.append(Some("Preferences"), Some("app.preferences"));

    refresh();
    arm_timer();

    window.present();
}

/// The Preferences dialog: update interval, network units,
/// Solaris mode, and the Processes column chooser. Every change
/// is written to the settings file immediately and reported
/// through `on_changed` so the running app applies it live.
fn show_preferences(
    window: &adw::ApplicationWindow,
    settings: &Rc<RefCell<Settings>>,
    on_changed: &Rc<dyn Fn()>,
) {
    use libadwaita::prelude::*;

    let dialog = adw::PreferencesDialog::new();
    dialog.set_title("Preferences");
    let page = adw::PreferencesPage::new();

    // ---- General group
    let general = adw::PreferencesGroup::new();
    general.set_title("General");

    let interval_row = adw::ComboRow::new();
    interval_row.set_title("Update interval");
    interval_row.set_subtitle("How often the displayed data refreshes");
    let interval_labels: Vec<&str> = INTERVAL_CHOICES
        .iter()
        .map(|ms| match ms {
            500 => "0.5 seconds",
            1000 => "1 second",
            2000 => "2 seconds",
            3000 => "3 seconds",
            _ => "5 seconds",
        })
        .collect();
    interval_row.set_model(Some(&gtk4::StringList::new(&interval_labels)));
    interval_row.set_selected(
        INTERVAL_CHOICES
            .iter()
            .position(|&v| v == settings.borrow().update_interval_ms)
            .unwrap_or(1) as u32,
    );
    {
        let settings = settings.clone();
        let on_changed = on_changed.clone();
        interval_row.connect_notify_local(Some("selected"), move |row, _| {
            let idx = row.selected() as usize;
            if let Some(&ms) = INTERVAL_CHOICES.get(idx) {
                let mut s = settings.borrow_mut();
                if s.update_interval_ms != ms {
                    s.update_interval_ms = ms;
                    s.save();
                    drop(s);
                    on_changed();
                }
            }
        });
    }
    general.add(&interval_row);

    let bits_row = adw::SwitchRow::new();
    bits_row.set_title("Network speed in bits");
    bits_row.set_subtitle("Show network rates in bits per second instead of bytes");
    bits_row.set_active(settings.borrow().net_bits);
    {
        let settings = settings.clone();
        let on_changed = on_changed.clone();
        bits_row.connect_notify_local(Some("active"), move |row, _| {
            let mut s = settings.borrow_mut();
            if s.net_bits != row.is_active() {
                s.net_bits = row.is_active();
                s.save();
                drop(s);
                on_changed();
            }
        });
    }
    general.add(&bits_row);

    let solaris_row = adw::SwitchRow::new();
    solaris_row.set_title("Solaris mode");
    solaris_row.set_subtitle("Divide process CPU % by the number of cores");
    solaris_row.set_active(settings.borrow().solaris);
    {
        let settings = settings.clone();
        let on_changed = on_changed.clone();
        solaris_row.connect_notify_local(Some("active"), move |row, _| {
            let mut s = settings.borrow_mut();
            if s.solaris != row.is_active() {
                s.solaris = row.is_active();
                s.save();
                drop(s);
                on_changed();
            }
        });
    }
    general.add(&solaris_row);
    page.add(&general);

    // ---- Column chooser group
    let columns_group = adw::PreferencesGroup::new();
    columns_group.set_title("Process Columns");
    columns_group
        .set_description(Some("Choose which columns the Processes table shows."));
    for (id, title, _, toggleable) in COLUMN_DEFS {
        if !toggleable {
            continue;
        }
        let row = adw::SwitchRow::new();
        row.set_title(title);
        row.set_active(settings.borrow().column_visible(id));
        let settings = settings.clone();
        let on_changed = on_changed.clone();
        let id = id.to_string();
        row.connect_notify_local(Some("active"), move |row, _| {
            let mut s = settings.borrow_mut();
            if s.column_visible(&id) != row.is_active() {
                s.set_column_visible(&id, row.is_active());
                s.save();
                drop(s);
                on_changed();
            }
        });
        columns_group.add(&row);
    }
    page.add(&columns_group);

    dialog.add(&page);
    dialog.present(Some(window));
}

fn main() -> glib::ExitCode {
    let app = adw::Application::builder()
        .application_id("com.andrewkordula.taskmgr.gtk")
        .build();
    app.connect_activate(|app| {
        if let Some(win) = app.active_window() {
            win.present();
            return;
        }
        build_ui(app);
    });
    app.run()
}
