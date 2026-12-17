// Persistent application settings, stored as JSON in
// ~/.config/taskmgr-gtk/settings.json (the XDG config dir).
//
// The JSON is written and read by hand: the file is a flat
// object with a handful of scalars and one string-to-bool map,
// and a tolerant scanner keeps a corrupt or hand-edited file
// from ever breaking startup -- anything unrecognized falls
// back to the defaults.

use std::collections::HashMap;
use std::path::PathBuf;

/// How the Processes page arranges its rows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewMode {
    /// Grouped by application (the Windows 10 arrangement).
    Grouped,
    /// A true parent-child tree by PPID.
    Tree,
}

/// Which processes the Processes page shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewFilter {
    All,
    Mine,
    Active,
}

/// One toggleable (or fixed) column of the Processes table:
/// (settings id, header title, default visibility, toggleable).
/// The Name column is never toggleable -- hiding it would leave
/// the tree expander and icons with nowhere to live.
pub const COLUMN_DEFS: &[(&str, &str, bool, bool)] = &[
    ("name", "Name", true, false),
    ("pid", "PID", true, true),
    ("user", "User", true, true),
    ("cpu", "CPU", true, true),
    ("memory", "Memory", true, true),
    ("virt", "Virtual Memory", false, true),
    ("shared", "Shared Memory", false, true),
    ("cpu_time", "CPU Time", false, true),
    ("started", "Started", false, true),
    ("nice", "Priority", false, true),
    ("disk_read", "Disk Read", true, true),
    ("disk_write", "Disk Write", true, true),
    ("disk_read_total", "Disk Read Total", false, true),
    ("disk_write_total", "Disk Write Total", false, true),
    ("state", "State", true, true),
];

/// Update-interval choices offered by Preferences, in ms.
pub const INTERVAL_CHOICES: &[u32] = &[500, 1000, 2000, 3000, 5000];

#[derive(Clone, Debug)]
pub struct Settings {
    pub update_interval_ms: u32,
    /// Network rates in bits per second instead of bytes.
    pub net_bits: bool,
    /// Process CPU % divided by the core count (Solaris mode).
    pub solaris: bool,
    pub view_mode: ViewMode,
    pub view_filter: ViewFilter,
    /// Column id -> visible. Ids absent from the map use their
    /// COLUMN_DEFS default.
    pub columns: HashMap<String, bool>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            update_interval_ms: 1000,
            net_bits: false,
            solaris: false,
            view_mode: ViewMode::Grouped,
            view_filter: ViewFilter::All,
            columns: HashMap::new(),
        }
    }
}

impl Settings {
    pub fn column_visible(&self, id: &str) -> bool {
        if let Some(&v) = self.columns.get(id) {
            return v;
        }
        COLUMN_DEFS
            .iter()
            .find(|(cid, _, _, _)| *cid == id)
            .map(|(_, _, def, _)| *def)
            .unwrap_or(true)
    }

    pub fn set_column_visible(&mut self, id: &str, visible: bool) {
        self.columns.insert(id.to_string(), visible);
    }

    fn path() -> Option<PathBuf> {
        let mut dir = gtk4::glib::user_config_dir();
        dir.push("taskmgr-gtk");
        Some(dir.join("settings.json"))
    }

    pub fn load() -> Settings {
        let mut settings = Settings::default();
        let Some(path) = Self::path() else {
            return settings;
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            return settings;
        };
        settings.parse(&text);
        settings
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&path, self.to_json());
    }

    fn to_json(&self) -> String {
        let mut cols: Vec<(&String, &bool)> = self.columns.iter().collect();
        cols.sort();
        let col_parts: Vec<String> = cols
            .iter()
            .map(|(k, v)| format!("\"{}\": {}", json_escape(k), v))
            .collect();
        format!(
            "{{\n  \"update_interval_ms\": {},\n  \"net_bits\": {},\n  \"solaris\": {},\n  \"view_mode\": \"{}\",\n  \"view_filter\": \"{}\",\n  \"columns\": {{{}}}\n}}\n",
            self.update_interval_ms,
            self.net_bits,
            self.solaris,
            match self.view_mode {
                ViewMode::Grouped => "grouped",
                ViewMode::Tree => "tree",
            },
            match self.view_filter {
                ViewFilter::All => "all",
                ViewFilter::Mine => "mine",
                ViewFilter::Active => "active",
            },
            col_parts.join(", ")
        )
    }

    /// Tolerant scan of our own JSON shape. Unknown or malformed
    /// pieces are ignored, leaving the defaults in place.
    fn parse(&mut self, text: &str) {
        if let Some(v) = find_u32(text, "update_interval_ms") {
            if INTERVAL_CHOICES.contains(&v) {
                self.update_interval_ms = v;
            }
        }
        if let Some(v) = find_bool(text, "net_bits") {
            self.net_bits = v;
        }
        if let Some(v) = find_bool(text, "solaris") {
            self.solaris = v;
        }
        if let Some(v) = find_string(text, "view_mode") {
            self.view_mode = match v.as_str() {
                "tree" => ViewMode::Tree,
                _ => ViewMode::Grouped,
            };
        }
        if let Some(v) = find_string(text, "view_filter") {
            self.view_filter = match v.as_str() {
                "mine" => ViewFilter::Mine,
                "active" => ViewFilter::Active,
                _ => ViewFilter::All,
            };
        }
        // The columns object: scan its brace span for "id": bool
        // pairs, restricted to ids we know about.
        if let Some(span) = object_span(text, "columns") {
            for (id, _, _, _) in COLUMN_DEFS {
                if let Some(v) = find_bool(&span, id) {
                    self.columns.insert(id.to_string(), v);
                }
            }
        }
    }
}

fn json_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// The `"key"` token followed (after `:` and whitespace) by a
/// value; returns the raw value text.
fn value_after<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("\"{}\"", key);
    let pos = text.find(&pat)? + pat.len();
    let rest = text[pos..].trim_start();
    let rest = rest.strip_prefix(':')?;
    Some(rest.trim_start())
}

fn find_bool(text: &str, key: &str) -> Option<bool> {
    let v = value_after(text, key)?;
    if v.starts_with("true") {
        Some(true)
    } else if v.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

fn find_u32(text: &str, key: &str) -> Option<u32> {
    let v = value_after(text, key)?;
    let digits: String = v.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn find_string(text: &str, key: &str) -> Option<String> {
    let v = value_after(text, key)?;
    let v = v.strip_prefix('"')?;
    let end = v.find('"')?;
    Some(v[..end].to_string())
}

/// The `{...}` span of the object stored under `key`, balancing
/// braces (the columns map is flat, but balance anyway).
fn object_span(text: &str, key: &str) -> Option<String> {
    let v = value_after(text, key)?;
    let v = v.strip_prefix('{')?;
    let mut depth = 1usize;
    let mut end = v.len();
    for (i, c) in v.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = i;
                    break;
                }
            }
            _ => {}
        }
    }
    Some(v[..end].to_string())
}
