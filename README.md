<p align="center"><img src="icons/hicolor/256x256/apps/taskmgr-gtk.png" width="128" alt="Task Manager"></p>

# Task Manager

A system monitor for Linux, written in Rust with GTK 4 and
libadwaita. Processes are grouped by application, with their
combined CPU, memory, and disk use; live graphs cover the CPU,
memory, disks, network, and AMD graphics, alongside a table of
mounted file systems. It reads everything from `/proc` and
sysfs — no root required and no external tools are shelled out to.

![Task Manager](screenshot.png)

## Features

**Processes** (refreshed on the interval set in Preferences —
one second by default)

- Processes are grouped by application: all processes sharing
  one executable collapse into a single group
  row (e.g. `msedge (15)`) showing the aggregated CPU % and memory.
  Expand a group to see its individual processes.
- A selector above the list switches between that grouped view and
  a **process tree**: a true parent–child hierarchy by parent PID,
  where every process appears once under its parent (processes
  whose parent is not in the list become roots). All columns,
  sorting, filtering, and actions work the same in both views, and
  group actions in the tree apply to the selected process's whole
  subtree.
- A second selector chooses which processes are shown at all:
  **All processes**, **My processes** (only your own), or **Active
  processes** (only processes that are running or used CPU since
  the last sample). It composes with the text filter and with
  grouping — the filter is applied first, then the list is grouped
  or treed from what remains.
- The Name column always shows the short name (executable basename);
  the full command line is in the row's tooltip.
- Each top-level row shows the application's icon next to its name.
  Linux executables carry no embedded icon, so the icon is resolved
  from the freedesktop `.desktop` entries in the XDG applications
  directories (`~/.local/share/applications`,
  `/usr/local/share/applications`, `/usr/share/applications`): an
  entry's `Exec` program (or its `StartupWMClass`) is matched
  against the group's executable name, and the entry's `Icon` is
  loaded from your icon theme at 16 px. Applications with no
  matching entry — daemons, shells, command-line tools — get the
  generic `application-x-executable` icon instead. In the grouped
  view, child rows under a group have no icon; in the process
  tree every row shows its own process's icon. The scan happens
  once at startup and every resolution is cached, so refreshing
  never re-reads the disk.
- Columns: Name, PID, User, CPU %, Memory (RSS), Disk Read,
  Disk Write, and State are shown by default. Virtual Memory,
  Shared Memory, CPU Time, Started, Priority (the nice value),
  Disk Read Total, and Disk Write Total are available too — turn
  any of them on or off in Preferences (see below); the choice is
  remembered across restarts. Default sort is CPU % descending;
  click a column header to re-sort.
- Per-process CPU % is computed from `utime + stime` deltas between
  samples, as a percentage of one core.
- The Disk Read and Disk Write columns show each process's current
  read and write rates (`read_bytes` / `write_bytes` deltas from
  `/proc/<pid>/io`); group rows aggregate their members. The Total
  columns show the cumulative bytes read and written since the
  process started. When a process's I/O counters cannot be read
  (usually permissions), the columns show `-` for it instead of
  dropping the process.
- A filter entry above the list narrows it live as you type: a group
  stays visible when its name matches, or when any member's name,
  command line, or executable path matches. Clearing the entry (or
  pressing Escape) restores the full list. Filtering does not disturb
  aggregation, sorting, or expansion state — a group you expanded is
  still expanded when it comes back.
- **End Task** sends SIGTERM, **Force Kill** sends SIGKILL (with a
  confirmation). On a group row, the signal goes to every process in
  the group. Only your own processes are signalled; anything else is
  skipped and reported in the status line.
- **Stop** and **Continue** send SIGSTOP and SIGCONT the same way:
  Stop freezes the selected processes in place (their state shows
  as Stopped), Continue resumes them. Group-aware, own processes
  only, with the same status-line reporting.
- **Properties** (or double-clicking a single process) opens a
  dialog with everything known about that process: name, PID, user,
  full command line, executable path, working directory, parent
  process, start time, CPU time, current CPU % and memory (RSS,
  virtual, shared), state, priority, and thread count, all read
  from `/proc` when the dialog opens. Fields that cannot be read
  show "n/a". Two buttons in the dialog open further views of the
  same process: **Open Files** lists its open file descriptors
  from `/proc/<pid>/fd` with each descriptor's type (file, socket,
  pipe, anonymous, device) and target, and **Memory Maps** lists
  its memory mappings from `/proc/<pid>/maps` — address range,
  permissions, offset, size, and the mapped file (blank for
  anonymous mappings). If a process's files or maps cannot be read
  (usually another user's process), the dialog says so instead of
  showing an empty list.
- **Set priority** applies a named priority level to the
  selection (or to every process in a selected group) via
  `setpriority`. The levels are presets for Linux nice values:
  High (nice −10), Above normal (−5), Normal (0),
  Below normal (5), Low (10). A custom control below the presets —
  slider plus spin button — applies any exact nice value from
  −20 to 19. (Real-time scheduling classes are out of scope.)
  Lowering a process's priority always works on your own processes; raising it (a negative
  nice value) normally requires privilege, so expect a "not
  permitted" note in the status line for those. The status line
  reports exactly how many processes were set, how many were not
  permitted, and how many were skipped as another user's — the
  outcome stays visible for a few seconds rather than being
  overwritten by the next refresh.
- Expansion state and selection are preserved across refreshes.

**Performance**

- Left-hand resource list (CPU, Memory, Disk, Network, and GPU when
  a supported card is present) with live summary values and
  sparklines, one large history graph on the right (60 seconds), and
  a label/value stats grid underneath it. Selecting a resource
  shows its graph and statistics.
- CPU: model name, utilization, speed, process count, uptime in
  `days:hh:mm:ss` format, and per-core utilization. The big CPU
  graph draws one line per core, each in its own color, with a
  legend in the corner; the same colors label the per-core rows
  in the stats grid.
- Memory: in-use / available / total, swap usage (used of total, and
  as a percentage), utilization.
- Disk: aggregate read and write rates (bytes/s) summed over whole
  disks only, from `/proc/diskstats` — partitions, loop, and ram
  devices are excluded. The stats grid shows the current read rate,
  write rate, and the total read / written since the app started.
- Network: aggregate receive and send rates from `/proc/net/dev`,
  excluding the loopback interface. The stats grid shows the
  current receive and send rates, the total received and sent
  since boot (the raw `/proc/net/dev` counters), the busiest
  interface, and the number of interfaces counted. Rates are
  shown in bytes per second, or in bits per second if that is
  set in Preferences.
- For Disk and Network the graph plots the combined rate
  (read+write, receive+send) as a single auto-scaled series; the
  separate read/write and receive/send figures are in the stats grid
  and in each entry's summary line.
- GPU (AMD cards on the amdgpu driver only): a GPU entry appears in
  the resource list when a supported card is detected. It shows the
  utilization history graph plus, as the driver provides them, the
  card name, VRAM in use, temperature, power draw, and core clock —
  all read from `/sys/class/drm/card*/device`. On machines without a
  supported card the entry simply does not appear.

**Preferences** (in the "…" menu in the header bar)

- **Update interval**: how often everything refreshes — 0.5, 1,
  2, 3, or 5 seconds. Changing it retimes the refresh
  immediately.
- **Network speed in bits**: show network rates in bits per
  second instead of bytes per second, on the Performance page
  and in the Network summary.
- **Solaris mode**: divide process CPU % by the number of cores,
  so a process using one whole core on a 4-core machine reads
  25 % instead of 100 %.
- **Process Columns**: a switch for every optional column in the
  Processes table.
- Everything — the preferences, the column choices, the process
  view mode, and the process filter — is saved to
  `~/.config/taskmgr-gtk/settings.json` and restored on the next
  start. A missing or unreadable settings file is not an error;
  the defaults are used.

**File Systems**

- A table of mounted filesystems, in the mold of GNOME System
  Monitor's File Systems view: Device, Mount point, Type, Total,
  Free, Available, Used, and a usage bar with the used percentage.
  Free is the space not in use at all (`f_bfree`); Available is
  what an unprivileged process could still write (`f_bavail`) —
  the difference is the reserve kept for root.
- The data comes from `/proc/self/mounts` plus a `statvfs` of each
  mount, refreshed on the same cadence as the other
  pages. Only filesystems with a nonzero total size are listed,
  which keeps real disks and tmpfs and drops the zero-size pseudo
  filesystems (proc, sysfs, devpts, and friends).

The window follows your system GTK theme; no colors are overridden.

## Building

You need a Rust toolchain and the GTK 4 / libadwaita development
files:

- Arch: `sudo pacman -S gtk4 libadwaita` (plus `rustup` or `rust`)
- Debian / Ubuntu: `sudo apt install libgtk-4-dev libadwaita-1-dev`

Then:

```sh
./build.sh
```

This runs `cargo build --release` and places the executable at
`./taskmgr-gtk` next to the script.

## Install

```sh
./install.sh
```

This builds the app and installs it for your user, no sudo needed:

- the binary to `~/.local/bin/taskmgr-gtk`
- the icon set to `~/.local/share/icons/hicolor/`
- the launcher entry to `~/.local/share/applications/`

It refreshes the icon cache and desktop database afterwards when
those tools are available, and it is safe to re-run. Set `PREFIX`
to install somewhere other than `~/.local`. Note that
`~/.local/bin` must be on your `PATH` for the launcher (and for
running `taskmgr-gtk` from a terminal) to work.

```sh
./uninstall.sh
```

removes exactly what the installer put down (binary, this app's
icon files, launcher entry) and prints a `Removed:` line for each.

The app icon (a dark slate monitor card with a mint CPU graph and
three colored process bars, on a transparent background) ships in
the `icons/` directory in freedesktop hicolor layout, at seven
sizes from 16 to 256 px. The app looks it up in the icon theme
under the name `taskmgr-gtk` and uses it for the About dialog; if
it is not installed, the app runs exactly the same, just without
the icon.

## Test hook

The GPU sampler normally reads `/sys/class/drm`. Setting the
environment variable `TASKMGR_DRM_PATH` points it at another
directory instead, so the GPU page can be exercised against a fake
sysfs tree on a machine with no AMD card:

```sh
TASKMGR_DRM_PATH=/path/to/fake-drm ./taskmgr-gtk
```

The directory must contain `card<N>/device/` subdirectories laid
out like the real sysfs entries (`gpu_busy_percent`,
`mem_info_vram_used`, `mem_info_vram_total`, `hwmon/hwmon*/...`).

## Layout of the source

- `src/proc_source.rs` — all `/proc` reading and parsing (process
  list with parent, priority, thread, memory, and I/O details,
  per-process open files and memory maps, CPU and memory sampling,
  disk totals from `/proc/diskstats`, network totals from
  `/proc/net/dev`). Nothing else in the program knows the `/proc`
  file formats.
- `src/gpu_source.rs` — all amdgpu sysfs reading (utilization,
  VRAM, temperature, power, clock) for the Performance page's GPU
  entry.
- `src/app_icons.rs` — `.desktop` entry scanning and icon-theme
  loading behind the Processes page's application icons.
- `src/settings.rs` — the persisted settings (refresh interval,
  network units, Solaris mode, view mode and filter, column
  visibility) and their JSON file under the XDG config directory.
- `src/history.rs` — the fixed-size 60-sample history buffers
  behind the graphs, single-series and per-core multi-series.
- `src/graph.rs` — the Cairo history graphs and sparklines,
  including the multi-line per-core CPU graph.
- `src/objects.rs` — the GObject row types behind the list models.
- `src/process_page.rs` — the process table in both views
  (grouped by application and the parent–child tree), the
  filters, and the Stop / Continue / Set Priority / End Task /
  Force Kill actions.
- `src/proc_dialogs.rs` — the per-process dialogs: Properties,
  Open Files, and Memory Maps.
- `src/perf_page.rs` — the Performance page (resource list,
  graphs, stats grid).
- `src/fs_page.rs` — the File Systems page (`/proc/self/mounts` +
  `statvfs`).
- `src/main.rs` — entry point, window and header bar, the
  Preferences dialog, and the refresh timer.

## License

GNU General Public License v3.0 or later (GPL-3.0-or-later).
Copyright (C) 2026 Andrew Kordula. See the `LICENSE` file for the
full license text.
