// The Performance page, in the Windows 10 layout: a left-hand
// resource list (CPU, Memory, Disk, Network, and GPU when a
// supported card is present) with live summary values and
// sparklines, one large history graph on the right (60 seconds),
// and a label/value stats grid underneath.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gtk4::prelude::*;

use crate::format::{fmt1, fmt_bytes, fmt_mem, fmt_net_rate, fmt_rate, fmt_uptime};
use crate::gpu_source::GpuInfo;
use crate::graph::{palette_hex, Graph, ScaleMode};
use crate::history::{History, MultiHistory};
use crate::settings::Settings;
use crate::Snapshot;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResourceKind {
    Cpu,
    Mem,
    Disk,
    Net,
    Gpu,
}

#[derive(Clone)]
pub struct Histories {
    pub cpu: Rc<RefCell<History>>,
    /// One series per core, for the big CPU graph.
    pub cpu_cores: Rc<RefCell<MultiHistory>>,
    pub mem: Rc<RefCell<History>>,
    pub disk: Rc<RefCell<History>>,
    pub net: Rc<RefCell<History>>,
    pub gpu: Rc<RefCell<History>>,
}

impl Histories {
    pub fn new() -> Histories {
        Histories {
            cpu: Rc::new(RefCell::new(History::new())),
            cpu_cores: Rc::new(RefCell::new(MultiHistory::new())),
            mem: Rc::new(RefCell::new(History::new())),
            disk: Rc::new(RefCell::new(History::new())),
            net: Rc::new(RefCell::new(History::new())),
            gpu: Rc::new(RefCell::new(History::new())),
        }
    }

    pub fn get(&self, kind: ResourceKind) -> Rc<RefCell<History>> {
        match kind {
            ResourceKind::Cpu => self.cpu.clone(),
            ResourceKind::Mem => self.mem.clone(),
            ResourceKind::Disk => self.disk.clone(),
            ResourceKind::Net => self.net.clone(),
            ResourceKind::Gpu => self.gpu.clone(),
        }
    }
}

fn scale_mode(kind: ResourceKind) -> ScaleMode {
    match kind {
        ResourceKind::Disk | ResourceKind::Net => ScaleMode::AutoPeak,
        _ => ScaleMode::Percent,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StatKind {
    Model,
    Cores,
    Util,
    Speed,
    Processes,
    Uptime,
    MemInUse,
    MemAvail,
    MemTotal,
    Swap,
    SwapUtil,
    Core(usize),
    GpuName,
    Vram,
    GpuTemp,
    GpuPower,
    GpuClock,
    DiskRead,
    DiskWrite,
    DiskReadTotal,
    DiskWrittenTotal,
    NetRecv,
    NetSend,
    NetPrimary,
    NetIfaces,
    NetRecvTotal,
    NetSendTotal,
}

pub struct PerfPage {
    pub widget: gtk4::Box,
    histories: Histories,
    settings: Rc<RefCell<Settings>>,
    showing: RefCell<ResourceKind>,
    gpu_present: bool,
    sum_labels: HashMap<ResourceKind, gtk4::Label>,
    minis: HashMap<ResourceKind, Graph>,
    big_graph: Graph,
    stats_grid: gtk4::Grid,
    stat_rows: RefCell<Vec<(StatKind, gtk4::Label)>>,
    gpu_sig: RefCell<String>,
    last_snap: RefCell<Option<Snapshot>>,
}

impl PerfPage {
    pub fn new(
        histories: Histories,
        gpu_present: bool,
        settings: Rc<RefCell<Settings>>,
    ) -> Rc<PerfPage> {
        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);

        let list = gtk4::ListBox::new();
        list.set_selection_mode(gtk4::SelectionMode::Single);
        list.set_width_request(230);

        let mut sum_labels: HashMap<ResourceKind, gtk4::Label> = HashMap::new();
        let mut minis: HashMap<ResourceKind, Graph> = HashMap::new();
        let mut rows: HashMap<ResourceKind, gtk4::ListBoxRow> = HashMap::new();

        let kinds = [
            (ResourceKind::Cpu, "CPU"),
            (ResourceKind::Mem, "Memory"),
            (ResourceKind::Disk, "Disk"),
            (ResourceKind::Net, "Network"),
            (ResourceKind::Gpu, "GPU"),
        ];
        for (kind, title) in kinds {
            if kind == ResourceKind::Gpu && !gpu_present {
                continue;
            }
            let (row, sum, mini) =
                Self::make_resource_row(title, histories.get(kind), scale_mode(kind));
            list.append(&row);
            rows.insert(kind, row);
            sum_labels.insert(kind, sum);
            minis.insert(kind, mini);
        }

        // The big graph starts on CPU, which is the per-core
        // multi-series graph; select_resource re-points it for
        // the other resources.
        let big_graph = Graph::new_multi(histories.cpu_cores.clone());
        big_graph.widget().set_content_width(420);
        big_graph.widget().set_content_height(240);
        big_graph.widget().set_hexpand(true);
        big_graph.widget().set_vexpand(true);

        let stats_grid = gtk4::Grid::new();
        stats_grid.set_column_spacing(24);
        stats_grid.set_row_spacing(4);
        let stats_scroll = gtk4::ScrolledWindow::new();
        stats_scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
        stats_scroll.set_propagate_natural_height(true);
        stats_scroll.set_child(Some(&stats_grid));

        let right = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        right.set_margin_start(10);
        right.set_margin_end(10);
        right.set_margin_top(10);
        right.set_margin_bottom(10);
        right.set_hexpand(true);
        right.append(big_graph.widget());
        right.append(&stats_scroll);

        root.append(&list);
        root.append(&right);

        let page = Rc::new(PerfPage {
            widget: root,
            histories,
            settings,
            showing: RefCell::new(ResourceKind::Cpu),
            gpu_present,
            sum_labels,
            minis,
            big_graph,
            stats_grid,
            stat_rows: RefCell::new(Vec::new()),
            gpu_sig: RefCell::new(String::new()),
            last_snap: RefCell::new(None),
        });

        {
            let page = page.clone();
            let rows_for_signal = rows.clone();
            list.connect_row_selected(move |_, row| {
                if let Some(row) = row {
                    for (kind, r) in &rows_for_signal {
                        if r == row {
                            page.select_resource(*kind);
                            break;
                        }
                    }
                }
            });
            if let Some(cpu_row) = rows.get(&ResourceKind::Cpu) {
                list.select_row(Some(cpu_row));
            }
        }

        page
    }

    fn make_resource_row(
        title: &str,
        hist: Rc<RefCell<History>>,
        mode: ScaleMode,
    ) -> (gtk4::ListBoxRow, gtk4::Label, Graph) {
        let row = gtk4::ListBoxRow::new();
        let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        vbox.set_margin_start(8);
        vbox.set_margin_end(8);
        vbox.set_margin_top(6);
        vbox.set_margin_bottom(6);
        let title_lbl = gtk4::Label::new(None);
        title_lbl.set_markup(&format!("<b>{}</b>", title));
        title_lbl.set_halign(gtk4::Align::Start);
        vbox.append(&title_lbl);
        let sum_lbl = gtk4::Label::new(Some(""));
        sum_lbl.set_halign(gtk4::Align::Start);
        vbox.append(&sum_lbl);
        let mini = Graph::new(hist, mode);
        mini.widget().set_content_width(180);
        mini.widget().set_content_height(36);
        vbox.append(mini.widget());
        row.set_child(Some(&vbox));
        (row, sum_lbl, mini)
    }

    fn select_resource(&self, kind: ResourceKind) {
        *self.showing.borrow_mut() = kind;
        if kind == ResourceKind::Cpu {
            self.big_graph
                .set_source_multi(self.histories.cpu_cores.clone());
        } else {
            self.big_graph
                .set_source(self.histories.get(kind), scale_mode(kind));
        }
        self.rebuild_stats();
        if let Some(snap) = self.last_snap.borrow().as_ref() {
            self.update_stats(snap);
        }
        self.big_graph.queue_draw();
    }

    fn clear_stats(&self) {
        while let Some(child) = self.stats_grid.first_child() {
            self.stats_grid.remove(&child);
        }
        self.stat_rows.borrow_mut().clear();
    }

    fn add_stat(&self, name: &str, kind: StatKind) -> gtk4::Label {
        let row = self.stat_rows.borrow().len() as i32;
        let name_lbl = gtk4::Label::new(Some(name));
        name_lbl.set_halign(gtk4::Align::Start);
        let value_lbl = gtk4::Label::new(Some(""));
        value_lbl.set_halign(gtk4::Align::Start);
        self.stats_grid.attach(&name_lbl, 0, row, 1, 1);
        self.stats_grid.attach(&value_lbl, 1, row, 1, 1);
        self.stat_rows.borrow_mut().push((kind, value_lbl));
        name_lbl
    }

    fn rebuild_stats(&self) {
        self.clear_stats();
        let snap = self.last_snap.borrow();
        match *self.showing.borrow() {
            ResourceKind::Cpu => {
                self.add_stat("Model", StatKind::Model);
                self.add_stat("Utilization", StatKind::Util);
                self.add_stat("Speed", StatKind::Speed);
                self.add_stat("Processes", StatKind::Processes);
                self.add_stat("Uptime", StatKind::Uptime);
                self.add_stat("Logical processors", StatKind::Cores);
                let cores = snap.as_ref().map(|s| s.per_core.len()).unwrap_or(0);
                for i in 0..cores {
                    // The name is tinted with the core's graph
                    // color, tying the grid to the legend.
                    let lbl = self.add_stat(&format!("Core {}", i), StatKind::Core(i));
                    lbl.set_markup(&format!(
                        "<span color=\"{}\">Core {}</span>",
                        palette_hex(i),
                        i
                    ));
                }
            }
            ResourceKind::Mem => {
                self.add_stat("Utilization", StatKind::Util);
                self.add_stat("In use", StatKind::MemInUse);
                self.add_stat("Available", StatKind::MemAvail);
                self.add_stat("Total", StatKind::MemTotal);
                self.add_stat("Swap used", StatKind::Swap);
                self.add_stat("Swap utilization", StatKind::SwapUtil);
                self.add_stat("Processes", StatKind::Processes);
                self.add_stat("Uptime", StatKind::Uptime);
            }
            ResourceKind::Disk => {
                self.add_stat("Read", StatKind::DiskRead);
                self.add_stat("Write", StatKind::DiskWrite);
                self.add_stat("Read this session", StatKind::DiskReadTotal);
                self.add_stat("Written this session", StatKind::DiskWrittenTotal);
            }
            ResourceKind::Net => {
                self.add_stat("Receive", StatKind::NetRecv);
                self.add_stat("Send", StatKind::NetSend);
                self.add_stat("Total received", StatKind::NetRecvTotal);
                self.add_stat("Total sent", StatKind::NetSendTotal);
                self.add_stat("Adapter", StatKind::NetPrimary);
                self.add_stat("Interfaces", StatKind::NetIfaces);
            }
            ResourceKind::Gpu => {
                // Optional rows appear only when the driver
                // actually provides the value.
                self.add_stat("Name", StatKind::GpuName);
                self.add_stat("Utilization", StatKind::Util);
                if let Some(gpu) = snap.as_ref().and_then(|s| s.gpu.as_ref()) {
                    if gpu.has_vram() {
                        self.add_stat("VRAM in use", StatKind::Vram);
                    }
                    if gpu.temperature_c.is_some() {
                        self.add_stat("Temperature", StatKind::GpuTemp);
                    }
                    if gpu.power_w.is_some() {
                        self.add_stat("Power", StatKind::GpuPower);
                    }
                    if gpu.clock_mhz.is_some() {
                        self.add_stat("Clock", StatKind::GpuClock);
                    }
                }
            }
        }
    }

    /// Which optional GPU values are available, as a short string;
    /// compared across refreshes to decide when the GPU stats
    /// grid needs rebuilding.
    fn gpu_signature(gpu: &GpuInfo) -> String {
        let mut sig = String::new();
        if gpu.has_vram() {
            sig.push('V');
        }
        if gpu.temperature_c.is_some() {
            sig.push('T');
        }
        if gpu.power_w.is_some() {
            sig.push('P');
        }
        if gpu.clock_mhz.is_some() {
            sig.push('C');
        }
        sig
    }

    fn stat_text(&self, kind: StatKind, snap: &Snapshot) -> String {
        let showing = *self.showing.borrow();
        match kind {
            StatKind::Model => snap.cpu_model.clone(),
            StatKind::Cores => snap.per_core.len().to_string(),
            StatKind::Util => match showing {
                ResourceKind::Cpu => format!("{} %", fmt1(snap.total_cpu)),
                ResourceKind::Mem => format!("{} %", fmt1(snap.mem.used_percent())),
                ResourceKind::Gpu => match snap.gpu.as_ref().and_then(|g| g.utilization) {
                    Some(u) => format!("{} %", fmt1(u)),
                    None => "-".to_string(),
                },
                _ => "-".to_string(),
            },
            StatKind::Speed => {
                if snap.cpu_mhz > 0.0 {
                    format!("{} GHz", fmt1(snap.cpu_mhz / 1000.0))
                } else {
                    "-".to_string()
                }
            }
            StatKind::Processes => snap.process_count.to_string(),
            StatKind::Uptime => fmt_uptime(snap.uptime),
            StatKind::MemInUse => fmt_mem(snap.mem.total_kb - snap.mem.available_kb),
            StatKind::MemAvail => fmt_mem(snap.mem.available_kb),
            StatKind::MemTotal => fmt_mem(snap.mem.total_kb),
            StatKind::Swap => format!(
                "{} of {}",
                fmt_mem(snap.mem.swap_used_kb()),
                fmt_mem(snap.mem.swap_total_kb)
            ),
            StatKind::SwapUtil => format!("{} %", fmt1(snap.mem.swap_percent())),
            StatKind::Core(i) => match snap.per_core.get(i) {
                Some(v) => format!("{} %", fmt1(*v)),
                None => "-".to_string(),
            },
            StatKind::GpuName => snap
                .gpu
                .as_ref()
                .map(|g| g.name.clone())
                .unwrap_or_default(),
            StatKind::Vram => match snap.gpu.as_ref() {
                Some(g) => format!(
                    "{} / {} GB  ({} %)",
                    fmt1(g.vram_used_bytes.unwrap_or(0) as f64 / 1_073_741_824.0),
                    fmt1(g.vram_total_bytes.unwrap_or(0) as f64 / 1_073_741_824.0),
                    fmt1(g.vram_percent())
                ),
                None => "-".to_string(),
            },
            StatKind::GpuTemp => match snap.gpu.as_ref().and_then(|g| g.temperature_c) {
                Some(t) => format!("{} °C", fmt1(t)),
                None => "-".to_string(),
            },
            StatKind::GpuPower => match snap.gpu.as_ref().and_then(|g| g.power_w) {
                Some(p) => format!("{} W", fmt1(p)),
                None => "-".to_string(),
            },
            StatKind::GpuClock => match snap.gpu.as_ref().and_then(|g| g.clock_mhz) {
                Some(mhz) if mhz >= 1000.0 => format!("{} GHz", fmt1(mhz / 1000.0)),
                Some(mhz) => format!("{} MHz", (mhz + 0.5) as i64),
                None => "-".to_string(),
            },
            StatKind::DiskRead => fmt_rate(snap.disk.read_bps),
            StatKind::DiskWrite => fmt_rate(snap.disk.write_bps),
            StatKind::DiskReadTotal => fmt_bytes(snap.disk.session_read_bytes as f64, false),
            StatKind::DiskWrittenTotal => {
                fmt_bytes(snap.disk.session_written_bytes as f64, false)
            }
            StatKind::NetRecv => {
                fmt_net_rate(snap.net.recv_bps, self.settings.borrow().net_bits)
            }
            StatKind::NetSend => {
                fmt_net_rate(snap.net.send_bps, self.settings.borrow().net_bits)
            }
            StatKind::NetRecvTotal => {
                fmt_bytes(snap.net.total_recv_bytes as f64, false)
            }
            StatKind::NetSendTotal => {
                fmt_bytes(snap.net.total_send_bytes as f64, false)
            }
            StatKind::NetPrimary => {
                if snap.net.primary.is_empty() {
                    "-".to_string()
                } else {
                    snap.net.primary.clone()
                }
            }
            StatKind::NetIfaces => snap.net.interfaces.to_string(),
        }
    }

    fn update_stats(&self, snap: &Snapshot) {
        for (kind, label) in self.stat_rows.borrow().iter() {
            label.set_text(&self.stat_text(*kind, snap));
        }
    }

    /// Per-second update with a fresh sample.
    pub fn update(&self, snap: &Snapshot) {
        // Summary lines in the resource list.
        if let Some(lbl) = self.sum_labels.get(&ResourceKind::Cpu) {
            lbl.set_text(&format!(
                "{} %   {} cores",
                fmt1(snap.total_cpu),
                snap.per_core.len()
            ));
        }
        if let Some(lbl) = self.sum_labels.get(&ResourceKind::Mem) {
            lbl.set_text(&format!(
                "{} / {}   ({} %)",
                fmt_mem(snap.mem.total_kb - snap.mem.available_kb),
                fmt_mem(snap.mem.total_kb),
                fmt1(snap.mem.used_percent())
            ));
        }
        if let Some(lbl) = self.sum_labels.get(&ResourceKind::Disk) {
            lbl.set_text(&format!(
                "R {}  W {}",
                fmt_rate(snap.disk.read_bps),
                fmt_rate(snap.disk.write_bps)
            ));
        }
        if let Some(lbl) = self.sum_labels.get(&ResourceKind::Net) {
            let bits = self.settings.borrow().net_bits;
            lbl.set_text(&format!(
                "Recv {}  Send {}",
                fmt_net_rate(snap.net.recv_bps, bits),
                fmt_net_rate(snap.net.send_bps, bits)
            ));
        }
        if self.gpu_present {
            if let Some(lbl) = self.sum_labels.get(&ResourceKind::Gpu) {
                match snap.gpu.as_ref().and_then(|g| g.utilization) {
                    Some(u) => lbl.set_text(&format!("{} %", fmt1(u))),
                    None => lbl.set_text("-"),
                }
            }
        }

        let showing = *self.showing.borrow();
        // Core count can change the stats layout (it cannot on
        // real hardware, but keep the grid honest anyway).
        if showing == ResourceKind::Cpu {
            let want = 6 + snap.per_core.len();
            if self.stat_rows.borrow().len() != want {
                self.rebuild_stats();
            }
        }
        // The GPU grid gains/loses rows with the set of values
        // the driver provides; rebuild it when that set changes.
        if showing == ResourceKind::Gpu {
            if let Some(gpu) = snap.gpu.as_ref() {
                let sig = Self::gpu_signature(gpu);
                if sig != *self.gpu_sig.borrow() {
                    *self.gpu_sig.borrow_mut() = sig;
                    self.rebuild_stats();
                }
            }
        }

        *self.last_snap.borrow_mut() = Some(snap.clone());
        self.update_stats(snap);

        self.big_graph.queue_draw();
        for mini in self.minis.values() {
            mini.queue_draw();
        }
    }
}
