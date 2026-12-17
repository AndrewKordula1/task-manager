// GObject row types for the list models.
//
// RowObject is used for BOTH levels of the Processes tree: group
// rows (one per application) and process rows (children of a
// group). Both levels expose the same display properties, so the
// column factories and sorters only ever deal with one type.
//
// FsObject is one row of the File Systems table.

use std::cell::RefCell;
use std::collections::HashMap;

use gtk4::gio;
use gtk4::glib;
use gtk4::glib::Properties;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;

use crate::proc_source::ProcessRecord;

// ------------------------------------------------------------------ RowObject

mod imp {
    use super::*;

    #[derive(Properties, Default)]
    #[properties(wrapper_type = super::RowObject)]
    pub struct RowObject {
        /// Group key ("exe:<path>" or "comm:<name>"); child rows
        /// carry their group's key too.
        #[property(get, set)]
        pub key: RefCell<String>,
        #[property(get, set)]
        pub is_group: RefCell<bool>,
        /// 0 on multi-process group rows.
        #[property(get, set)]
        pub pid: RefCell<i32>,
        /// Base name (executable basename or comm).
        #[property(get, set)]
        pub name: RefCell<String>,
        /// "name" or "name (count)" for group rows.
        #[property(get, set)]
        pub display_name: RefCell<String>,
        #[property(get, set)]
        pub user: RefCell<String>,
        /// -1 when a group's members disagree on the owner.
        #[property(get, set)]
        pub user_id: RefCell<i32>,
        #[property(get, set)]
        pub cpu: RefCell<f64>,
        #[property(get, set)]
        pub cpu_text: RefCell<String>,
        /// Memory sort key, MiB.
        #[property(get, set)]
        pub mem_mb: RefCell<f64>,
        #[property(get, set)]
        pub mem_text: RefCell<String>,
        /// Virtual memory sort key, MiB.
        #[property(get, set)]
        pub virt_mb: RefCell<f64>,
        #[property(get, set)]
        pub virt_text: RefCell<String>,
        /// Shared memory sort key, MiB.
        #[property(get, set)]
        pub shared_mb: RefCell<f64>,
        #[property(get, set)]
        pub shared_text: RefCell<String>,
        /// Cumulative CPU time sort key, seconds.
        #[property(get, set)]
        pub cpu_time: RefCell<f64>,
        #[property(get, set)]
        pub cpu_time_text: RefCell<String>,
        /// Start-time sort key, Unix epoch.
        #[property(get, set)]
        pub started: RefCell<i64>,
        #[property(get, set)]
        pub started_text: RefCell<String>,
        /// Nice value; shown as text ("" on multi-process groups
        /// whose members disagree).
        #[property(get, set)]
        pub nice: RefCell<i32>,
        #[property(get, set)]
        pub nice_text: RefCell<String>,
        /// Disk read rate sort key, bytes/s; -1 when the counters
        /// are unreadable.
        #[property(get, set)]
        pub rd_bps: RefCell<f64>,
        #[property(get, set)]
        pub rd_text: RefCell<String>,
        /// Disk write rate sort key, bytes/s; -1 like rd_bps.
        #[property(get, set)]
        pub wr_bps: RefCell<f64>,
        #[property(get, set)]
        pub wr_text: RefCell<String>,
        /// Cumulative bytes read sort key; -1 like rd_bps.
        #[property(get, set)]
        pub rd_total: RefCell<f64>,
        #[property(get, set)]
        pub rd_total_text: RefCell<String>,
        /// Cumulative bytes written sort key; -1 like rd_bps.
        #[property(get, set)]
        pub wr_total: RefCell<f64>,
        #[property(get, set)]
        pub wr_total_text: RefCell<String>,
        /// State name ("Sleeping", ...); "" on multi-process groups.
        #[property(get, set)]
        pub state: RefCell<String>,
        #[property(get, set)]
        pub tooltip: RefCell<String>,
        /// Member count for group rows; 1 for process rows.
        #[property(get, set)]
        pub count: RefCell<i32>,
        /// Executable basename the group icon is resolved from;
        /// "" on process rows (they show no icon).
        #[property(get, set)]
        pub icon_key: RefCell<String>,

        // Internal state, not properties.
        /// (pid, uid) pairs an action on this row applies to: every
        /// member for a group, the process itself for a child row.
        pub targets: RefCell<Vec<(u32, u32)>>,
        /// Latest member records (group rows), for the filter.
        pub members: RefCell<Vec<ProcessRecord>>,
        /// Child model state (group rows).
        pub child_store: RefCell<Option<gio::ListStore>>,
        pub child_map: RefCell<HashMap<i32, super::RowObject>>,
        /// Whether the group had children at the last refresh;
        /// used to spot 1 <-> many transitions.
        pub was_multi: RefCell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RowObject {
        const NAME: &'static str = "TaskmgrRowObject";
        type Type = super::RowObject;
        type ParentType = glib::Object;
    }

    #[glib::derived_properties]
    impl ObjectImpl for RowObject {}
}

glib::wrapper! {
    pub struct RowObject(ObjectSubclass<imp::RowObject>);
}

impl RowObject {
    pub fn new() -> Self {
        glib::Object::new()
    }

    pub fn targets(&self) -> Vec<(u32, u32)> {
        self.imp().targets.borrow().clone()
    }

    pub fn set_targets(&self, targets: Vec<(u32, u32)>) {
        *self.imp().targets.borrow_mut() = targets;
    }

    pub fn members(&self) -> Vec<ProcessRecord> {
        self.imp().members.borrow().clone()
    }

    pub fn set_members(&self, members: Vec<ProcessRecord>) {
        *self.imp().members.borrow_mut() = members;
    }

    pub fn was_multi(&self) -> bool {
        *self.imp().was_multi.borrow()
    }

    pub fn set_was_multi(&self, v: bool) {
        *self.imp().was_multi.borrow_mut() = v;
    }

    /// The group's child ListStore, created on first use. The
    /// TreeListModel create function and the refresh both go
    /// through here so they always see the same store.
    pub fn child_store(&self) -> gio::ListStore {
        let mut slot = self.imp().child_store.borrow_mut();
        if let Some(store) = slot.as_ref() {
            return store.clone();
        }
        let store = gio::ListStore::new::<RowObject>();
        *slot = Some(store.clone());
        store
    }

    /// Number of children in the child store WITHOUT creating
    /// it (0 when the store does not exist yet). The tree-mode
    /// create function and the refresh use this to decide
    /// expandability without side effects.
    pub fn child_len(&self) -> usize {
        self.imp()
            .child_store
            .borrow()
            .as_ref()
            .map(|s| s.n_items() as usize)
            .unwrap_or(0)
    }

    pub fn child_map(&self) -> &RefCell<HashMap<i32, RowObject>> {
        &self.imp().child_map
    }
}

impl Default for RowObject {
    fn default() -> Self {
        Self::new()
    }
}

// ------------------------------------------------------------------ FsObject

mod fs_imp {
    use super::*;

    #[derive(Properties, Default)]
    #[properties(wrapper_type = super::FsObject)]
    pub struct FsObject {
        #[property(get, set)]
        pub device: RefCell<String>,
        #[property(get, set)]
        pub mount_point: RefCell<String>,
        #[property(get, set)]
        pub fs_type: RefCell<String>,
        #[property(get, set)]
        pub total_bytes: RefCell<i64>,
        #[property(get, set)]
        pub free_bytes: RefCell<i64>,
        #[property(get, set)]
        pub avail_bytes: RefCell<i64>,
        #[property(get, set)]
        pub used_bytes: RefCell<i64>,
        /// Usage fraction, 0..1.
        #[property(get, set)]
        pub percent: RefCell<f64>,
        #[property(get, set)]
        pub total_text: RefCell<String>,
        #[property(get, set)]
        pub free_text: RefCell<String>,
        #[property(get, set)]
        pub avail_text: RefCell<String>,
        #[property(get, set)]
        pub used_text: RefCell<String>,
        #[property(get, set)]
        pub percent_text: RefCell<String>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FsObject {
        const NAME: &'static str = "TaskmgrFsObject";
        type Type = super::FsObject;
        type ParentType = glib::Object;
    }

    #[glib::derived_properties]
    impl ObjectImpl for FsObject {}
}

glib::wrapper! {
    pub struct FsObject(ObjectSubclass<fs_imp::FsObject>);
}

impl FsObject {
    pub fn new() -> Self {
        glib::Object::new()
    }
}

impl Default for FsObject {
    fn default() -> Self {
        Self::new()
    }
}
