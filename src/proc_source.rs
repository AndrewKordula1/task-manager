// Sampling of Linux /proc for process and system data.
//
// This module is the only one that knows about /proc file formats.
// Everything is defensive: processes routinely vanish between
// listing /proc and reading their files, so a vanished process is
// skipped, never propagated as an error to the caller.
//
// CPU percent convention (per process): percent of ONE core,
// computed from (utime + stime) deltas between samples over elapsed
// wall time. A process with several busy threads can therefore
// exceed 100 %. System CPU percent is the usual 0..100 busy
// fraction of all cores.

use std::collections::HashMap;
use std::time::Instant;

#[derive(Clone, Debug)]
pub struct ProcessRecord {
    pub pid: u32,
    /// comm (short name)
    pub name: String,
    /// /proc/<pid>/exe target, "" if unreadable (other users, kernel)
    pub exe: String,
    /// full command line, for tooltips
    pub cmdline: String,
    pub user: String,
    pub uid: u32,
    /// Parent process id (stat field 4).
    pub ppid: u32,
    /// /proc stat field 3 (R, S, D, Z, ...)
    pub state: char,
    /// percent of one core
    pub cpu_percent: f64,
    pub rss_kb: i64,
    /// Virtual memory size (stat field 23).
    pub vsize_kb: i64,
    /// Shared pages from statm (0 when unreadable).
    pub shared_kb: i64,
    /// Cumulative utime + stime, seconds.
    pub cpu_time_sec: f64,
    /// Process start as a Unix epoch (0 when unknown).
    pub start_epoch: i64,
    /// Nice value (stat field 19).
    pub nice: i32,
    /// Thread count (stat field 20).
    pub threads: i64,
    /// Current read rate from /proc/<pid>/io.
    pub read_bps: f64,
    /// Current write rate from /proc/<pid>/io.
    pub write_bps: f64,
    /// Cumulative read_bytes counter from /proc/<pid>/io.
    pub read_total: i64,
    /// Cumulative write_bytes counter from /proc/<pid>/io.
    pub write_total: i64,
    /// false when /proc/<pid>/io could not be read (permission-gated)
    pub has_disk: bool,
}

impl ProcessRecord {
    /// Combined read + write rate (the old single Disk figure).
    pub fn disk_bps(&self) -> f64 {
        self.read_bps + self.write_bps
    }
    /// The grouping key used to collapse processes into
    /// applications: the executable path when known, else the comm.
    pub fn group_key(&self) -> String {
        if !self.exe.is_empty() {
            format!("exe:{}", self.exe)
        } else {
            format!("comm:{}", self.name)
        }
    }

    /// Short display name for a group: basename of the executable,
    /// or the comm when the executable is unknown.
    pub fn group_name(&self) -> String {
        if self.exe.is_empty() {
            return self.name.clone();
        }
        match self.exe.rfind('/') {
            Some(i) => self.exe[i + 1..].to_string(),
            None => self.exe.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MemoryInfo {
    pub total_kb: i64,
    pub available_kb: i64,
    pub swap_total_kb: i64,
    pub swap_free_kb: i64,
}

impl MemoryInfo {
    /// (Total - Available) / Total as a percent.
    pub fn used_percent(&self) -> f64 {
        if self.total_kb <= 0 {
            0.0
        } else {
            100.0 * (self.total_kb - self.available_kb) as f64 / self.total_kb as f64
        }
    }

    pub fn swap_used_kb(&self) -> i64 {
        self.swap_total_kb - self.swap_free_kb
    }

    /// Swap used as a percent of swap total (0 when there is no swap).
    pub fn swap_percent(&self) -> f64 {
        if self.swap_total_kb <= 0 {
            0.0
        } else {
            100.0 * self.swap_used_kb() as f64 / self.swap_total_kb as f64
        }
    }
}

/// Aggregate disk throughput from /proc/diskstats, summed over
/// whole-disk devices only. Rates are computed against the previous
/// sample; the session totals count bytes since the first sample
/// (i.e. since this program started sampling).
#[derive(Clone, Copy, Debug, Default)]
pub struct DiskInfo {
    pub read_bps: f64,
    pub write_bps: f64,
    pub session_read_bytes: i64,
    pub session_written_bytes: i64,
}

/// Aggregate network throughput from /proc/net/dev, excluding the
/// loopback interface. `primary` is the non-loopback interface with
/// the most cumulative traffic ("" when there is none). The totals
/// are the interface counters themselves, i.e. bytes since boot.
#[derive(Clone, Debug, Default)]
pub struct NetInfo {
    pub recv_bps: f64,
    pub send_bps: f64,
    pub interfaces: usize,
    pub primary: String,
    pub total_recv_bytes: i64,
    pub total_send_bytes: i64,
}

#[derive(Clone, Copy, Default)]
struct RawCpu {
    total: i64,
    idle_all: i64, // idle + iowait
}

#[derive(Clone, Copy, Default)]
struct DiskRaw {
    read_bytes: i64,
    written_bytes: i64,
}

#[derive(Clone, Copy, Default)]
struct NetRaw {
    recv_bytes: i64,
    send_bytes: i64,
}

/// Stateful sampler: CPU and rate figures are deltas against the
/// previous call, exactly like the Ada Proc_Source package state.
pub struct Sampler {
    passwd: HashMap<u32, String>,
    /// System boot time as a Unix epoch (from /proc/stat btime),
    /// for turning stat starttime ticks into wall-clock times.
    boot_epoch: i64,

    prev_ticks: HashMap<u32, i64>,
    prev_io: HashMap<u32, (i64, i64)>,
    prev_mono: Option<Instant>,
    have_prev: bool,

    prev_total_cpu: RawCpu,
    prev_cores: Vec<RawCpu>,
    have_prev_cpu: bool,

    prev_disk: DiskRaw,
    base_disk: DiskRaw,
    prev_disk_mono: Option<Instant>,
    have_disk: bool,

    prev_net: NetRaw,
    prev_net_mono: Option<Instant>,
    have_net: bool,
}

fn ticks_per_second() -> i64 {
    let v = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if v > 0 {
        v as i64
    } else {
        100 // the near-universal Linux value
    }
}

fn page_size() -> i64 {
    let v = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if v > 0 {
        v as i64
    } else {
        4096
    }
}

/// System boot time (Unix epoch) from the btime line of
/// /proc/stat; 0 when unavailable.
fn boot_epoch() -> i64 {
    if let Ok(text) = std::fs::read_to_string("/proc/stat") {
        for line in text.lines() {
            if let Some(v) = line.strip_prefix("btime") {
                return leading_number(v).unwrap_or(0);
            }
        }
    }
    0
}

fn read_first_line(path: &str) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    Some(text.lines().next()?.to_string())
}

/// Target of a symlink, or "" if it cannot be read (process gone,
/// permission denied for another user's process, not a link).
fn read_symlink(path: &str) -> String {
    match std::fs::read_link(path) {
        Ok(target) => {
            let s = target.to_string_lossy().into_owned();
            match s.strip_suffix(" (deleted)") {
                Some(stripped) => stripped.to_string(),
                None => s,
            }
        }
        Err(_) => String::new(),
    }
}

/// /proc/<pid>/cmdline: NUL-separated arguments; returned with the
/// NULs turned into spaces. "" when empty/unreadable (kernel threads).
fn read_cmdline(path: &str) -> String {
    match std::fs::read(path) {
        Ok(bytes) => {
            let s: String = bytes
                .iter()
                .map(|&b| if b == 0 { ' ' } else { b as char })
                .collect();
            s.trim().to_string()
        }
        Err(_) => String::new(),
    }
}

/// The Nth (1-based) whitespace-separated token of `s`, or "".
fn token(s: &str, n: usize) -> &str {
    s.split_whitespace().nth(n - 1).unwrap_or("")
}

/// Parse the leading integer of `s` (after optional spaces/tabs --
/// /proc/<pid>/status separates values from their keys with a tab).
fn leading_number(s: &str) -> Option<i64> {
    let s = s.trim_start_matches(|c| c == ' ' || c == '\t');
    let bytes = s.as_bytes();
    if bytes.is_empty() || !(bytes[0].is_ascii_digit() || bytes[0] == b'-') {
        return None;
    }
    let mut end = 0;
    if bytes[end] == b'-' {
        end += 1;
    }
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    s[..end].parse().ok()
}

fn load_passwd() -> HashMap<u32, String> {
    let mut map = HashMap::new();
    if let Ok(text) = std::fs::read_to_string("/etc/passwd") {
        for line in text.lines() {
            let mut parts = line.split(':');
            if let (Some(name), Some(_), Some(uid)) =
                (parts.next(), parts.next(), parts.next())
            {
                if let Ok(uid) = uid.parse::<u32>() {
                    map.insert(uid, name.to_string());
                }
            }
        }
    }
    map
}

struct RawProcess {
    rec: ProcessRecord,
    ticks: i64,
    io_read: i64,
    io_write: i64,
    io_ok: bool,
}

/// Read one process and its total CPU ticks (utime + stime).
/// Returns None if the process disappears mid-read. The io counters
/// are reported separately: /proc/<pid>/io is permission-gated, so
/// failing to read it only means the disk rate is unavailable,
/// never that the process is gone.
fn read_process(
    pid: u32,
    passwd: &HashMap<u32, String>,
    boot: i64,
    hz: i64,
) -> Option<RawProcess> {
    let dir = format!("/proc/{}", pid);
    let mut rec = ProcessRecord {
        pid,
        name: String::new(),
        exe: String::new(),
        cmdline: String::new(),
        user: String::new(),
        uid: 0,
        ppid: 0,
        state: '?',
        cpu_percent: 0.0,
        rss_kb: 0,
        vsize_kb: 0,
        shared_kb: 0,
        cpu_time_sec: 0.0,
        start_epoch: 0,
        nice: 0,
        threads: 0,
        read_bps: 0.0,
        write_bps: 0.0,
        read_total: 0,
        write_total: 0,
        has_disk: false,
    };

    // /proc/<pid>/stat: pid (comm) state ppid ... utime stime ...
    // comm may contain spaces and parens, so bracket it with the
    // first '(' and the LAST ')' in the line.
    let line = read_first_line(&format!("{}/stat", dir))?;
    let open = line.find('(')?;
    let close = line.rfind(')')?;
    if close <= open {
        return None;
    }
    rec.name = line[open + 1..close].to_string();
    let rest = &line[close + 2..];
    // Rest token 1 is field 3 (state); field N is token N-2:
    // ppid 4 -> 2, utime 14 -> 12, stime 15 -> 13, nice 19 -> 17,
    // num_threads 20 -> 18, starttime 22 -> 20, vsize 23 -> 21.
    let state_tok = token(rest, 1);
    rec.state = state_tok.chars().next()?;
    rec.ppid = leading_number(token(rest, 2)).unwrap_or(0) as u32;
    let ticks = leading_number(token(rest, 12))? + leading_number(token(rest, 13))?;
    rec.nice = leading_number(token(rest, 17)).unwrap_or(0) as i32;
    rec.threads = leading_number(token(rest, 18)).unwrap_or(0);
    let start_ticks = leading_number(token(rest, 20)).unwrap_or(0);
    rec.vsize_kb = leading_number(token(rest, 21)).unwrap_or(0) / 1024;
    if hz > 0 {
        rec.cpu_time_sec = ticks as f64 / hz as f64;
        if boot > 0 {
            rec.start_epoch = boot + start_ticks / hz;
        }
    }

    // /proc/<pid>/status: Uid (real uid is the first value) and VmRSS.
    let status = std::fs::read_to_string(format!("{}/status", dir)).ok()?;
    let mut got_uid = false;
    for line in status.lines() {
        if let Some(v) = line.strip_prefix("Uid:") {
            rec.uid = leading_number(v)? as u32;
            got_uid = true;
        } else if let Some(v) = line.strip_prefix("VmRSS:") {
            rec.rss_kb = leading_number(v).unwrap_or(0);
        }
    }
    if !got_uid {
        return None;
    }
    rec.user = passwd
        .get(&rec.uid)
        .cloned()
        .unwrap_or_else(|| rec.uid.to_string());

    // /proc/<pid>/statm: size resident shared ... in pages. Only
    // the shared figure is taken from here (RSS and vsize come
    // from status/stat); a failed read just leaves it at 0.
    if let Ok(statm) = std::fs::read_to_string(format!("{}/statm", dir)) {
        let shared_pages = leading_number(token(&statm, 3)).unwrap_or(0);
        rec.shared_kb = shared_pages * page_size() / 1024;
    }

    // Executable path (grouping key) and full command line
    // (tooltip). Both are best-effort: another user's process
    // usually refuses the exe readlink, and kernel threads have
    // neither.
    rec.exe = read_symlink(&format!("{}/exe", dir));
    rec.cmdline = read_cmdline(&format!("{}/cmdline", dir));

    // /proc/<pid>/io: read_bytes and write_bytes counters, kept
    // separate so rates and cumulative totals can both be shown.
    let mut io_read: i64 = 0;
    let mut io_write: i64 = 0;
    let mut io_ok = false;
    if let Ok(io) = std::fs::read_to_string(format!("{}/io", dir)) {
        for line in io.lines() {
            if let Some(v) = line.strip_prefix("read_bytes:") {
                io_read = leading_number(v).unwrap_or(0);
            } else if let Some(v) = line.strip_prefix("write_bytes:") {
                io_write = leading_number(v).unwrap_or(0);
            }
        }
        io_ok = true;
    }
    rec.read_total = io_read;
    rec.write_total = io_write;

    Some(RawProcess {
        rec,
        ticks,
        io_read,
        io_write,
        io_ok,
    })
}

/// Whole-disk devices only: sdX / vdX (letters after the prefix; a
/// partition carries a trailing digit) and nvme<c>n<ns> exactly (a
/// partition adds a "p<n>" suffix). Partitions would double count
/// their parent disk, and loop/ram/dm devices are not physical
/// disks.
fn is_whole_disk(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.len() >= 3 && (&bytes[..2] == b"sd" || &bytes[..2] == b"vd") {
        return bytes[2..].iter().all(|b| b.is_ascii_lowercase());
    }
    if bytes.len() >= 7 && &bytes[..4] == b"nvme" {
        let rest = &name[4..];
        let digits_end = rest.find(|c: char| !c.is_ascii_digit());
        let (ctrl, ns) = match digits_end {
            Some(i) if i > 0 => (&rest[..i], &rest[i..]),
            _ => return false,
        };
        let _ = ctrl;
        if let Some(ns) = ns.strip_prefix('n') {
            return !ns.is_empty() && ns.bytes().all(|b| b.is_ascii_digit());
        }
        return false;
    }
    false
}

/// Cumulative bytes read/written over all whole disks. diskstats
/// counts 512-byte sectors: field 6 of a line is sectors read,
/// field 10 sectors written.
fn read_disk_raw() -> DiskRaw {
    let mut raw = DiskRaw::default();
    if let Ok(text) = std::fs::read_to_string("/proc/diskstats") {
        for line in text.lines() {
            let name = token(line, 3);
            if !name.is_empty() && is_whole_disk(name) {
                raw.read_bytes += leading_number(token(line, 6)).unwrap_or(0) * 512;
                raw.written_bytes += leading_number(token(line, 10)).unwrap_or(0) * 512;
            }
        }
    }
    raw
}

fn parse_cpu_line(line: &str) -> RawCpu {
    let mut sum: i64 = 0;
    let mut idle: i64 = 0;
    let mut iowait: i64 = 0;
    for (i, tok) in line.split_whitespace().skip(1).enumerate() {
        if let Ok(v) = tok.parse::<i64>() {
            sum += v;
            match i + 1 {
                4 => idle = v,
                5 => iowait = v,
                _ => {}
            }
        }
    }
    RawCpu {
        total: sum,
        idle_all: idle + iowait,
    }
}

fn busy_percent(prev: &RawCpu, curr: &RawCpu) -> f64 {
    let d_total = curr.total - prev.total;
    let d_idle = curr.idle_all - prev.idle_all;
    if d_total <= 0 {
        0.0
    } else {
        100.0 * (d_total - d_idle) as f64 / d_total as f64
    }
}

fn meminfo_value(key: &str) -> i64 {
    if let Ok(text) = std::fs::read_to_string("/proc/meminfo") {
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix(key) {
                return leading_number(rest).unwrap_or(0);
            }
        }
    }
    0
}

fn cpuinfo_value(key: &str) -> String {
    if let Ok(text) = std::fs::read_to_string("/proc/cpuinfo") {
        for line in text.lines() {
            if let Some((k, v)) = line.split_once(':') {
                // cpuinfo separates keys from the colon with a tab;
                // trim spaces AND tabs.
                if k.trim_matches(|c| c == ' ' || c == '\t') == key {
                    return v.trim_matches(|c| c == ' ' || c == '\t').to_string();
                }
            }
        }
    }
    String::new()
}

impl Sampler {
    pub fn new() -> Self {
        Sampler {
            passwd: load_passwd(),
            boot_epoch: boot_epoch(),
            prev_ticks: HashMap::new(),
            prev_io: HashMap::new(),
            prev_mono: None,
            have_prev: false,
            prev_total_cpu: RawCpu::default(),
            prev_cores: Vec::new(),
            have_prev_cpu: false,
            prev_disk: DiskRaw::default(),
            base_disk: DiskRaw::default(),
            prev_disk_mono: None,
            have_disk: false,
            prev_net: NetRaw::default(),
            prev_net_mono: None,
            have_net: false,
        }
    }

    /// Fill `list` with the current process table. cpu_percent is
    /// computed against the previous call; on the first call every
    /// process reads 0.
    pub fn sample_processes(&mut self) -> Vec<ProcessRecord> {
        let now = Instant::now();
        let elapsed = if self.have_prev {
            now.duration_since(self.prev_mono.unwrap()).as_secs_f64()
        } else {
            0.0
        };

        // Enumerate /proc numerically-named directories.
        let mut pids: Vec<u32> = Vec::new();
        if let Ok(entries) = std::fs::read_dir("/proc") {
            for entry in entries.flatten() {
                if let Some(name) = entry.file_name().to_str() {
                    if !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit()) {
                        if let Ok(pid) = name.parse::<u32>() {
                            pids.push(pid);
                        }
                    }
                }
            }
        }

        let hz_i = ticks_per_second();
        let hz = hz_i as f64;
        let mut list = Vec::new();
        let mut new_ticks: HashMap<u32, i64> = HashMap::new();
        let mut new_io: HashMap<u32, (i64, i64)> = HashMap::new();

        for pid in pids {
            if let Some(raw) = read_process(pid, &self.passwd, self.boot_epoch, hz_i) {
                let mut rec = raw.rec;
                new_ticks.insert(pid, raw.ticks);
                if raw.io_ok {
                    new_io.insert(pid, (raw.io_read, raw.io_write));
                    rec.has_disk = true;
                }
                if self.have_prev && elapsed > 0.0 {
                    if let Some(&prev) = self.prev_ticks.get(&pid) {
                        let delta = raw.ticks - prev;
                        if delta >= 0 {
                            rec.cpu_percent = 100.0 * (delta as f64 / hz) / elapsed;
                        }
                    }
                    if raw.io_ok {
                        if let Some(&(prev_r, prev_w)) = self.prev_io.get(&pid) {
                            let dr = raw.io_read - prev_r;
                            if dr >= 0 {
                                rec.read_bps = dr as f64 / elapsed;
                            }
                            let dw = raw.io_write - prev_w;
                            if dw >= 0 {
                                rec.write_bps = dw as f64 / elapsed;
                            }
                        }
                    }
                }
                list.push(rec);
            }
        }

        self.prev_ticks = new_ticks;
        self.prev_io = new_io;
        self.prev_mono = Some(now);
        self.have_prev = true;
        list
    }

    /// Total CPU busy percent and per-core busy percents (0..100
    /// each), computed against the previous call.
    pub fn sample_cpu(&mut self) -> (f64, Vec<f64>) {
        let mut curr_total = RawCpu::default();
        let mut curr_cores: Vec<RawCpu> = Vec::new();
        if let Ok(text) = std::fs::read_to_string("/proc/stat") {
            for line in text.lines() {
                if let Some(rest) = line.strip_prefix("cpu") {
                    if rest.starts_with(' ') {
                        curr_total = parse_cpu_line(line);
                    } else if rest.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                        curr_cores.push(parse_cpu_line(line));
                    }
                } else {
                    break; // cpu lines are the first block of /proc/stat
                }
            }
        }

        let mut total = 0.0;
        let mut per_core = Vec::new();
        if self.have_prev_cpu {
            total = busy_percent(&self.prev_total_cpu, &curr_total);
            for (i, core) in curr_cores.iter().enumerate() {
                if let Some(prev) = self.prev_cores.get(i) {
                    per_core.push(busy_percent(prev, core));
                } else {
                    per_core.push(0.0);
                }
            }
        } else {
            per_core = vec![0.0; curr_cores.len()];
        }

        self.prev_total_cpu = curr_total;
        self.prev_cores = curr_cores;
        self.have_prev_cpu = true;
        (total, per_core)
    }

    pub fn sample_memory(&self) -> MemoryInfo {
        MemoryInfo {
            total_kb: meminfo_value("MemTotal:"),
            available_kb: meminfo_value("MemAvailable:"),
            swap_total_kb: meminfo_value("SwapTotal:"),
            swap_free_kb: meminfo_value("SwapFree:"),
        }
    }

    pub fn sample_disk(&mut self) -> DiskInfo {
        let curr = read_disk_raw();
        let now = Instant::now();
        let mut info = DiskInfo::default();
        if self.have_disk {
            let elapsed = now
                .duration_since(self.prev_disk_mono.unwrap())
                .as_secs_f64();
            if elapsed > 0.0 {
                if curr.read_bytes >= self.prev_disk.read_bytes {
                    info.read_bps =
                        (curr.read_bytes - self.prev_disk.read_bytes) as f64 / elapsed;
                }
                if curr.written_bytes >= self.prev_disk.written_bytes {
                    info.write_bps =
                        (curr.written_bytes - self.prev_disk.written_bytes) as f64 / elapsed;
                }
            }
            if curr.read_bytes >= self.base_disk.read_bytes {
                info.session_read_bytes = curr.read_bytes - self.base_disk.read_bytes;
            }
            if curr.written_bytes >= self.base_disk.written_bytes {
                info.session_written_bytes =
                    curr.written_bytes - self.base_disk.written_bytes;
            }
        } else {
            self.base_disk = curr;
            self.have_disk = true;
        }
        self.prev_disk = curr;
        self.prev_disk_mono = Some(now);
        info
    }

    pub fn sample_net(&mut self) -> NetInfo {
        let mut curr = NetRaw::default();
        let mut info = NetInfo::default();
        let mut best_sum: i64 = -1;
        if let Ok(text) = std::fs::read_to_string("/proc/net/dev") {
            for line in text.lines() {
                if let Some((name_part, rest)) = line.split_once(':') {
                    let name = name_part.trim();
                    // Rest token 1: bytes received; token 9: bytes sent.
                    let recv = leading_number(token(rest, 1)).unwrap_or(0);
                    let send = leading_number(token(rest, 9)).unwrap_or(0);
                    if !name.is_empty() && name != "lo" {
                        curr.recv_bytes += recv;
                        curr.send_bytes += send;
                        info.interfaces += 1;
                        if recv + send > best_sum {
                            best_sum = recv + send;
                            info.primary = name.to_string();
                        }
                    }
                }
            }
        }

        let now = Instant::now();
        if self.have_net {
            let elapsed = now
                .duration_since(self.prev_net_mono.unwrap())
                .as_secs_f64();
            if elapsed > 0.0 {
                if curr.recv_bytes >= self.prev_net.recv_bytes {
                    info.recv_bps =
                        (curr.recv_bytes - self.prev_net.recv_bytes) as f64 / elapsed;
                }
                if curr.send_bytes >= self.prev_net.send_bytes {
                    info.send_bps =
                        (curr.send_bytes - self.prev_net.send_bytes) as f64 / elapsed;
                }
            }
        } else {
            self.have_net = true;
        }
        info.total_recv_bytes = curr.recv_bytes;
        info.total_send_bytes = curr.send_bytes;
        self.prev_net = curr;
        self.prev_net_mono = Some(now);
        info
    }

    pub fn cpu_model(&self) -> String {
        cpuinfo_value("model name")
    }

    pub fn cpu_speed_mhz(&self) -> f64 {
        cpuinfo_value("cpu MHz").parse().unwrap_or(0.0)
    }

    pub fn uptime_seconds(&self) -> f64 {
        read_first_line("/proc/uptime")
            .and_then(|line| token(&line, 1).parse().ok())
            .unwrap_or(0.0)
    }
}

/// Human-readable name for a /proc stat state letter.
pub fn state_name(state: char) -> &'static str {
    match state {
        'R' => "Running",
        'S' => "Sleeping",
        'D' => "Disk sleep",
        'Z' => "Zombie",
        'T' => "Stopped",
        't' => "Tracing stop",
        'W' => "Paging",
        'X' | 'x' => "Dead",
        'K' => "Wakekill",
        'I' => "Idle",
        'P' => "Parked",
        _ => "Unknown",
    }
}

// ------------------------------------------------------- dialog data reads

/// The comm of one process, read fresh (used for a Properties
/// dialog's parent name). None when the process is gone.
pub fn comm_of(pid: u32) -> Option<String> {
    let line = read_first_line(&format!("/proc/{}/stat", pid))?;
    let open = line.find('(')?;
    let close = line.rfind(')')?;
    if close <= open {
        return None;
    }
    Some(line[open + 1..close].to_string())
}

/// The working directory of one process ("" when unreadable).
pub fn cwd_of(pid: u32) -> String {
    read_symlink(&format!("/proc/{}/cwd", pid))
}

/// One open file descriptor of a process.
#[derive(Clone, Debug)]
pub struct OpenFile {
    pub fd: i32,
    /// "File", "Socket", "Pipe", "Device", "Anonymous", "Other".
    pub kind: String,
    /// The link target: a path, or the kernel's bracketed
    /// description for sockets/pipes/anon inodes.
    pub target: String,
}

/// The process's open file descriptors from /proc/<pid>/fd,
/// sorted by fd number. Err when the fd directory cannot be
/// read at all (typically another user's process).
pub fn open_files(pid: u32) -> Result<Vec<OpenFile>, std::io::Error> {
    let dir = format!("/proc/{}/fd", pid);
    let mut out: Vec<OpenFile> = Vec::new();
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Ok(fd) = name.parse::<i32>() else { continue };
        let target = read_symlink(&format!("{}/{}", dir, name));
        let kind = if target.starts_with("socket:") {
            "Socket"
        } else if target.starts_with("pipe:") {
            "Pipe"
        } else if target.starts_with("anon_inode:") {
            "Anonymous"
        } else if target.starts_with("/dev/") {
            "Device"
        } else if target.starts_with('/') {
            "File"
        } else {
            "Other"
        };
        out.push(OpenFile {
            fd,
            kind: kind.to_string(),
            target,
        });
    }
    out.sort_by_key(|f| f.fd);
    Ok(out)
}

/// One mapping from /proc/<pid>/maps.
#[derive(Clone, Debug)]
pub struct MapEntry {
    /// "55d3a000-55d3b000" style address range.
    pub range: String,
    /// "r-xp" style permission letters.
    pub perms: String,
    /// File offset, as printed (hex).
    pub offset: String,
    /// Mapping size in KiB.
    pub size_kb: i64,
    /// Backing pathname; "" for anonymous mappings.
    pub pathname: String,
}

/// Parse /proc/<pid>/maps. An unreadable maps file (process
/// gone, permissions) yields an empty list.
pub fn memory_maps(pid: u32) -> Vec<MapEntry> {
    let mut out = Vec::new();
    let Ok(text) = std::fs::read_to_string(format!("/proc/{}/maps", pid)) else {
        return out;
    };
    for line in text.lines() {
        // address perms offset dev inode pathname...
        let mut parts = line.splitn(6, |c: char| c.is_whitespace());
        let (Some(range), Some(perms), Some(offset)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let _dev = parts.next();
        let _inode = parts.next();
        let pathname = parts.next().unwrap_or("").trim().to_string();
        let size_kb = range
            .split_once('-')
            .and_then(|(a, b)| {
                let start = i64::from_str_radix(a, 16).ok()?;
                let end = i64::from_str_radix(b, 16).ok()?;
                Some((end - start) / 1024)
            })
            .unwrap_or(0);
        out.push(MapEntry {
            range: range.to_string(),
            perms: perms.to_string(),
            offset: offset.to_string(),
            size_kb,
            pathname,
        });
    }
    out
}
