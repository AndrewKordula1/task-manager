// Application icons for the Processes page, resolved from
// freedesktop .desktop entries.
//
// Linux executables carry no embedded icon (unlike Windows .exe
// files), so the icon for an application group is found the same
// way GNOME System Monitor finds it: the .desktop files in the XDG
// applications directories are scanned once at startup, each
// entry's Exec program (and StartupWMClass when present) is mapped
// to its Icon name, and the image is loaded from the user's icon
// theme at 16 px. Groups with no matching entry fall back to the
// generic "application-x-executable" theme icon; when even that
// cannot be loaded the result is None and the caller leaves the
// icon cell blank.
//
// Everything is cached: the directory scan happens exactly once,
// and each icon / group resolution (including failures) is loaded
// at most once, so the per-second UI refresh never touches the
// disk for icons. All failures are swallowed -- a missing or
// malformed desktop entry, or a theme without the icon, simply
// degrades to the fallback or to no icon.

use std::collections::HashMap;
use std::path::Path;

use gtk4::gdk;
use gtk4::prelude::*;

const ICON_SIZE: i32 = 16;
const GENERIC_ICON: &str = "application-x-executable";

pub struct IconResolver {
    /// exe basename / WMClass -> Icon value
    name_map: HashMap<String, String>,
    /// Icon value -> paintable (or None for a cached failure)
    by_icon: HashMap<String, Option<gdk::Paintable>>,
    /// exe basename -> paintable (or None)
    by_group: HashMap<String, Option<gdk::Paintable>>,
}

fn basename(path: &str) -> String {
    match path.rfind('/') {
        Some(i) => path[i + 1..].to_string(),
        None => path.to_string(),
    }
}

/// Split a desktop-entry Exec line into tokens, honoring double
/// quotes and backslash escapes as the entry spec requires.
fn tokenize_exec(exec: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    let mut has_cur = false;
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quote && c == '\\' {
            if let Some(next) = chars.next() {
                cur.push(next);
                has_cur = true;
            }
        } else if c == '"' {
            in_quote = !in_quote;
            has_cur = true;
        } else if !in_quote && (c == ' ' || c == '\t') {
            if has_cur {
                tokens.push(std::mem::take(&mut cur));
                has_cur = false;
            }
        } else {
            cur.push(c);
            has_cur = true;
        }
    }
    if has_cur {
        tokens.push(cur);
    }
    tokens
}

/// The program an Exec line runs: the first token, skipping an
/// "env VAR=value ..." prefix. Field codes (%u and friends) are
/// cut off; "" when there is no program token at all.
fn exec_program(exec: &str) -> String {
    let tokens = tokenize_exec(exec);
    if tokens.is_empty() {
        return String::new();
    }
    let mut i = 0;
    if tokens[0] == "env" {
        i = 1;
        while i < tokens.len() && tokens[i].contains('=') {
            i += 1;
        }
    }
    if i >= tokens.len() {
        return String::new();
    }
    let prog = &tokens[i];
    match prog.find('%') {
        Some(p) => prog[..p].to_string(),
        None => prog.clone(),
    }
}

impl IconResolver {
    /// Runs the one-time directory scan. Must be called on the
    /// main thread after GTK init (it uses the default icon theme).
    pub fn new() -> Self {
        let mut resolver = IconResolver {
            name_map: HashMap::new(),
            by_icon: HashMap::new(),
            by_group: HashMap::new(),
        };
        resolver.initialize();
        resolver
    }

    /// Record key -> icon in the map. The first registration wins
    /// (directories are scanned in XDG precedence order, so user
    /// entries override system ones). A lowercased alias is added
    /// as well: StartupWMClass values and binary names do not
    /// always agree on case ("Firefox" vs "firefox").
    fn register(&mut self, key: &str, icon: &str) {
        if key.is_empty() || icon.is_empty() {
            return;
        }
        self.name_map
            .entry(key.to_string())
            .or_insert_with(|| icon.to_string());
        let lower = key.to_lowercase();
        if lower != key {
            self.name_map.entry(lower).or_insert_with(|| icon.to_string());
        }
    }

    /// Parse one .desktop file and register its keys. Only the
    /// [Desktop Entry] section is read; entries that are not
    /// applications, are hidden, or have no icon contribute
    /// nothing. Any problem with the file skips it silently.
    fn parse_desktop_file(&mut self, path: &Path) {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(_) => return,
        };
        let mut in_entry = false;
        let mut seen_entry = false;
        let mut kind = String::new();
        let mut icon = String::new();
        let mut exec_line = String::new();
        let mut wm_class = String::new();
        let mut no_display = false;
        let mut hidden = false;

        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') {
                // A new section starts. Everything we need lives in
                // [Desktop Entry]; once it has ended, stop reading.
                if seen_entry {
                    break;
                }
                in_entry = line == "[Desktop Entry]";
                seen_entry = seen_entry || in_entry;
            } else if in_entry {
                if let Some(eq) = line.find('=') {
                    if eq == 0 {
                        continue;
                    }
                    // Exact keys only: localized variants carry a
                    // "[locale]" suffix and never match here.
                    let key = line[..eq].trim();
                    let val = line[eq + 1..].trim();
                    match key {
                        "Type" => kind = val.to_string(),
                        "Icon" => icon = val.to_string(),
                        "Exec" => exec_line = val.to_string(),
                        "StartupWMClass" => wm_class = val.to_string(),
                        "NoDisplay" => no_display = val == "true",
                        "Hidden" => hidden = val == "true",
                        _ => {}
                    }
                }
            }
        }

        if kind == "Application" && !no_display && !hidden && !icon.is_empty() {
            if !exec_line.is_empty() {
                let prog = exec_program(&exec_line);
                let base = basename(&prog);
                self.register(&base, &icon);
            }
            if !wm_class.is_empty() {
                self.register(&wm_class, &icon);
            }
        }
    }

    /// Parse every *.desktop file in `dir` (no recursion: the
    /// format has no subdirectories). A missing directory is not
    /// an error.
    fn scan_dir(&mut self, dir: &Path) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if let Some(name) = name.to_str() {
                    if name.len() > 8 && name.ends_with(".desktop") {
                        self.parse_desktop_file(&entry.path());
                    }
                }
            }
        }
    }

    /// The one-time scan: $XDG_DATA_HOME/applications first, then
    /// each $XDG_DATA_DIRS entry's applications subdirectory, in
    /// precedence order.
    fn initialize(&mut self) {
        let data_home = std::env::var("XDG_DATA_HOME")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                std::env::var("HOME")
                    .ok()
                    .filter(|s| !s.is_empty())
                    .map(|h| format!("{}/.local/share", h))
            });
        if let Some(dh) = data_home {
            self.scan_dir(&Path::new(&dh).join("applications"));
        }
        let data_dirs = std::env::var("XDG_DATA_DIRS")
            .unwrap_or_else(|_| "/usr/local/share:/usr/share".to_string());
        for dir in data_dirs.split(':') {
            if !dir.is_empty() {
                self.scan_dir(&Path::new(dir).join("applications"));
            }
        }
    }

    /// The Icon= value of the best matching .desktop entry for an
    /// executable basename, or "" when no entry matches.
    pub fn icon_name_for(&self, exe_name: &str) -> String {
        let base = basename(exe_name);
        if let Some(v) = self.name_map.get(&base) {
            return v.clone();
        }
        let lower = base.to_lowercase();
        if let Some(v) = self.name_map.get(&lower) {
            return v.clone();
        }
        String::new()
    }

    /// Load one Icon value (a theme name, or an absolute path for
    /// entries that ship their own image file) at 16 px, caching
    /// the outcome -- including failure -- under the value itself.
    fn load_by_name(&mut self, name: &str) -> Option<gdk::Paintable> {
        if let Some(cached) = self.by_icon.get(name) {
            return cached.clone();
        }
        let result = if name.starts_with('/') {
            gdk::Texture::from_file(&gtk4::gio::File::for_path(name))
                .ok()
                .map(|t| t.upcast::<gdk::Paintable>())
        } else if !name.is_empty() {
            let theme = gtk4::IconTheme::default();
            if theme.has_icon(name) {
                Some(
                    theme
                        .lookup_icon(
                            name,
                            &[],
                            ICON_SIZE,
                            1,
                            gtk4::TextDirection::None,
                            gtk4::IconLookupFlags::empty(),
                        )
                        .upcast::<gdk::Paintable>(),
                )
            } else {
                None
            }
        } else {
            None
        };
        self.by_icon.insert(name.to_string(), result.clone());
        result
    }

    /// The icon for the application whose executable basename is
    /// `exe_name` (a full path is accepted and reduced to its
    /// basename). None when no icon could be loaded at all.
    pub fn icon_for(&mut self, exe_name: &str) -> Option<gdk::Paintable> {
        let base = basename(exe_name);
        if let Some(cached) = self.by_group.get(&base) {
            return cached.clone();
        }
        let name = self.icon_name_for(&base);
        let mut result = if name.is_empty() {
            None
        } else {
            self.load_by_name(&name)
        };
        if result.is_none() {
            result = self.load_by_name(GENERIC_ICON);
        }
        self.by_group.insert(base, result.clone());
        result
    }
}
