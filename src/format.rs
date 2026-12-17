// Formatting helpers shared by the pages: one-decimal floats,
// 1024-based byte counts and rates, and the Windows Task Manager
// uptime shape (days:hh:mm:ss).

/// Float with exactly one decimal digit, e.g. 12.3. Rounds half up
/// via an explicit floor, matching the Ada app's Fmt1 (a plain
/// float-to-int conversion in Ada rounds, which double-rounds).
pub fn fmt1(v: f64) -> String {
    let scaled = (v * 10.0 + 0.5).floor() as i64;
    format!("{}.{}", scaled / 10, (scaled % 10).abs())
}

/// Memory sizes from KiB: "512 KB", "1.2 MB", "3.4 GB".
pub fn fmt_mem(kb: i64) -> String {
    let mb = kb as f64 / 1024.0;
    if mb >= 1024.0 {
        format!("{} GB", fmt1(mb / 1024.0))
    } else if mb >= 1.0 {
        format!("{} MB", fmt1(mb))
    } else {
        format!("{} KB", kb)
    }
}

/// Byte counts and byte rates, 1024-based: "512 B", "1.2 KB/s".
pub fn fmt_bytes(bytes: f64, per_sec: bool) -> String {
    let suffix = if per_sec { "/s" } else { "" };
    if bytes >= 1_073_741_824.0 {
        format!("{} GB{}", fmt1(bytes / 1_073_741_824.0), suffix)
    } else if bytes >= 1_048_576.0 {
        format!("{} MB{}", fmt1(bytes / 1_048_576.0), suffix)
    } else if bytes >= 1024.0 {
        format!("{} KB{}", fmt1(bytes / 1024.0), suffix)
    } else {
        format!("{} B{}", (bytes + 0.5).floor() as i64, suffix)
    }
}

pub fn fmt_rate(bps: f64) -> String {
    fmt_bytes(bps, true)
}

/// Network rate honoring the bits/bytes preference. Bytes use
/// the shared 1024-based formatter; bits use the networking
/// convention of decimal units ("8.4 Mb/s").
pub fn fmt_net_rate(bps: f64, bits: bool) -> String {
    if !bits {
        return fmt_rate(bps);
    }
    let v = bps * 8.0;
    if v >= 1_000_000_000.0 {
        format!("{} Gb/s", fmt1(v / 1_000_000_000.0))
    } else if v >= 1_000_000.0 {
        format!("{} Mb/s", fmt1(v / 1_000_000.0))
    } else if v >= 1_000.0 {
        format!("{} kb/s", fmt1(v / 1_000.0))
    } else {
        format!("{} b/s", (v + 0.5).floor() as i64)
    }
}

/// A cumulative CPU time as H:MM:SS (hours unbounded), the shape
/// GNOME System Monitor's CPU Time column uses.
pub fn fmt_cpu_time(seconds: f64) -> String {
    let total = seconds.max(0.0) as i64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    format!("{}:{:02}:{:02}", h, m, s)
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov",
    "Dec",
];

/// A process start time from a Unix epoch: "Today 09:41" for
/// processes started on the current local day, otherwise
/// "Dec 3, 09:41". Epoch <= 0 (unknown) renders as "".
pub fn fmt_started(epoch: i64) -> String {
    if epoch <= 0 {
        return String::new();
    }
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        let t = epoch as libc::time_t;
        if libc::localtime_r(&t, &mut tm).is_null() {
            return String::new();
        }
        let now = libc::time(std::ptr::null_mut());
        let mut now_tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut now_tm);
        if tm.tm_year == now_tm.tm_year && tm.tm_yday == now_tm.tm_yday {
            format!("Today {:02}:{:02}", tm.tm_hour, tm.tm_min)
        } else {
            let month = MONTHS
                .get(tm.tm_mon as usize)
                .copied()
                .unwrap_or("?");
            format!(
                "{} {}, {:02}:{:02}",
                month, tm.tm_mday, tm.tm_hour, tm.tm_min
            )
        }
    }
}

fn pad2(n: i64) -> String {
    if (0..10).contains(&n) {
        format!("0{}", n)
    } else {
        n.to_string()
    }
}

/// Win10 Task Manager uptime format: days:hh:mm:ss
pub fn fmt_uptime(seconds: f64) -> String {
    let total = seconds as i64;
    let days = total / 86_400;
    let rem1 = total % 86_400;
    let hrs = rem1 / 3600;
    let rem2 = rem1 % 3600;
    let min = rem2 / 60;
    let sec = rem2 % 60;
    format!("{}:{}:{}:{}", days, pad2(hrs), pad2(min), pad2(sec))
}

/// Local wall-clock time as HH:MM:SS, for the status line.
pub fn clock_image() -> String {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        format!(
            "{:02}:{:02}:{:02}",
            tm.tm_hour, tm.tm_min, tm.tm_sec
        )
    }
}
