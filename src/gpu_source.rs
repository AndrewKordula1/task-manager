// Sampling of AMD GPU data from sysfs (/sys/class/drm/card*/device,
// as written by the amdgpu driver).
//
// This module is the data layer for the Performance page's GPU
// entry. It knows the sysfs file layout and nothing about GTK.
// Everything is defensive: sysfs entries can be missing (other
// drivers, VMs, restricted permissions), so every value is optional
// and no error escapes to the caller. When no supported card is
// present, the GPU entry simply does not appear in the UI.
//
// The DRM base path defaults to /sys/class/drm and can be
// overridden with the TASKMGR_DRM_PATH environment variable. That
// is a test hook: it lets the sampler be pointed at a fake sysfs
// tree so the GPU page can be exercised on machines without an
// AMD card.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default)]
pub struct GpuInfo {
    pub present: bool,
    /// product_name when the driver provides one, else "AMD GPU"
    pub name: String,
    /// percent, 0..100
    pub utilization: Option<f64>,
    pub vram_used_bytes: Option<i64>,
    pub vram_total_bytes: Option<i64>,
    /// degrees Celsius
    pub temperature_c: Option<f64>,
    /// watts
    pub power_w: Option<f64>,
    /// core clock, MHz
    pub clock_mhz: Option<f64>,
}

impl GpuInfo {
    /// VRAM used as a percent of total (0.0 when unknown).
    pub fn vram_percent(&self) -> f64 {
        match (self.vram_used_bytes, self.vram_total_bytes) {
            (Some(used), Some(total)) if total > 0 => 100.0 * used as f64 / total as f64,
            _ => 0.0,
        }
    }

    pub fn has_vram(&self) -> bool {
        self.vram_used_bytes.is_some() && self.vram_total_bytes.is_some()
    }
}

fn drm_base() -> PathBuf {
    match std::env::var("TASKMGR_DRM_PATH") {
        Ok(p) if !p.is_empty() => PathBuf::from(p),
        _ => PathBuf::from("/sys/class/drm"),
    }
}

fn first_line(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    Some(text.lines().next()?.to_string())
}

/// Parse the leading integer of `s` (after optional spaces/tabs).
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

/// Read an integer sysfs value; None when unavailable.
fn read_number(path: &Path) -> Option<i64> {
    leading_number(&first_line(path)?)
}

/// True when `name` is "card" followed by digits only. This skips
/// connector entries such as "card0-DP-1", which also live in the
/// DRM directory but have no device subdirectory of interest.
fn is_card_name(name: &str) -> bool {
    match name.strip_prefix("card") {
        Some(rest) => {
            !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())
        }
        None => false,
    }
}

/// Is the card whose device directory is `dev` an amdgpu card we
/// can monitor? gpu_busy_percent only exists on amdgpu; the PCI
/// vendor id 0x1002 (AMD) is the fallback test.
fn is_supported(dev: &Path) -> bool {
    if dev.join("gpu_busy_percent").exists() {
        return true;
    }
    first_line(&dev.join("vendor"))
        .map(|v| v.trim() == "0x1002")
        .unwrap_or(false)
}

/// Full path of the first supported card's device directory, or
/// None when there is none.
fn find_device_dir() -> Option<PathBuf> {
    let base = drm_base();
    let entries = std::fs::read_dir(&base).ok()?;
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_card_name(n))
        .collect();
    names.sort();
    for name in names {
        let dev = base.join(&name).join("device");
        if is_supported(&dev) {
            return Some(dev);
        }
    }
    None
}

/// Full path of the first hwmon directory under a device directory
/// (device/hwmon/hwmon*), or None when there is none.
fn first_hwmon_dir(dev: &Path) -> Option<PathBuf> {
    let base = dev.join("hwmon");
    let entries = std::fs::read_dir(&base).ok()?;
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with("hwmon"))
        .collect();
    names.sort();
    names.first().map(|n| base.join(n))
}

/// Active core clock from pp_dpm_sclk, in MHz (0.0 when none).
/// The file lists one clock level per line and marks the active
/// one with a trailing '*', e.g. "2: 1477Mhz *".
fn ppdpm_clock_mhz(dev: &Path) -> f64 {
    if let Ok(text) = std::fs::read_to_string(dev.join("pp_dpm_sclk")) {
        for line in text.lines() {
            if line.contains('*') {
                if let Some((_, rest)) = line.split_once(':') {
                    return leading_number(rest).unwrap_or(0) as f64;
                }
            }
        }
    }
    0.0
}

/// True when a supported (amdgpu) card is present.
pub fn present() -> bool {
    find_device_dir().is_some()
}

/// Sample the first supported card. When none is present the
/// result has present = false and no values set.
pub fn sample() -> GpuInfo {
    let mut info = GpuInfo::default();
    let dev = match find_device_dir() {
        Some(d) => d,
        None => return info,
    };
    info.present = true;

    // Card label: the driver's product_name when it exists.
    // Never invent a model name.
    info.name = first_line(&dev.join("product_name"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "AMD GPU".to_string());

    if let Some(raw) = read_number(&dev.join("gpu_busy_percent")) {
        info.utilization = Some((raw as f64).clamp(0.0, 100.0));
    }

    if let (Some(used), Some(total)) = (
        read_number(&dev.join("mem_info_vram_used")),
        read_number(&dev.join("mem_info_vram_total")),
    ) {
        info.vram_used_bytes = Some(used);
        info.vram_total_bytes = Some(total);
    }

    // Sensors live under the card's hwmon directory. Units:
    // temp1_input is millidegrees Celsius, power1_average is
    // microwatts, freq1_input (when present) is hertz.
    if let Some(hw) = first_hwmon_dir(&dev) {
        if let Some(raw) = read_number(&hw.join("temp1_input")) {
            info.temperature_c = Some(raw as f64 / 1000.0);
        }
        if let Some(raw) = read_number(&hw.join("power1_average")) {
            info.power_w = Some(raw as f64 / 1.0e6);
        }
        if let Some(raw) = read_number(&hw.join("freq1_input")) {
            info.clock_mhz = Some(raw as f64 / 1.0e6);
        }
    }

    // Clock fallback: pp_dpm_sclk's active level.
    if info.clock_mhz.is_none() {
        let mhz = ppdpm_clock_mhz(&dev);
        if mhz > 0.0 {
            info.clock_mhz = Some(mhz);
        }
    }

    info
}
