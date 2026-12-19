//! View filters in the By state sidebar's filter popover. All Tabs and Activity each remember
//! their own choices, while the terminal finder (`Ctrl K` / `Find a terminal`) stays unfiltered.
use super::Workspace;
use crate::app::panel::{Entry, Intent};
use rex_rune::settings::{ActivityView, HostFilter};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    GroupActivity(ActivityView),
    ShowIdleActivity,
    ShowIdleTabs,
}

impl Filter {
    pub fn apply(self, s: &mut Workspace) {
        let prefs = &mut s.settings.interface;
        match self {
            Self::GroupActivity(grouping) => prefs.activity_grouping = grouping,
            Self::ShowIdleActivity => prefs.hide_idle_activity = !prefs.hide_idle_activity,
            Self::ShowIdleTabs => prefs.hide_idle_tabs = !prefs.hide_idle_tabs,
        }
        s.reveal_tab_again = true;
        s.save();
    }
}

impl Workspace {
    pub(in crate::app) fn has_sidebar_filters(&self) -> bool {
        self.hosts.len() > 1 || self.by_state()
    }

    pub(in crate::app) fn sidebar_filter_title(&self) -> &'static str {
        if self.activity_sidebar() {
            "Filter activity"
        } else if self.by_state() {
            "Filter tabs"
        } else {
            "Filter hosts"
        }
    }

    pub(super) fn sidebar_filter_active(&self) -> bool {
        if !matches!(self.settings.sidebar_host_filter, HostFilter::All) {
            return true;
        }
        if !self.by_state() {
            return false;
        }
        let prefs = &self.settings.interface;
        if self.activity_sidebar() {
            prefs.hide_idle_activity || !prefs.activity_grouping.is_priority()
        } else {
            prefs.hide_idle_tabs
        }
    }

    pub(in crate::app) fn sidebar_filter_entries(&self) -> Vec<Entry> {
        use Filter::*;
        if !self.by_state() {
            return self.host_filter_entries();
        }
        let mut entries = if self.hosts.len() > 1 {
            self.host_filter_entries()
        } else {
            Vec::new()
        };
        let prefs = &self.settings.interface;
        let activity = self.activity_sidebar();
        let group = if entries.is_empty() {
            ""
        } else if activity {
            "Activity"
        } else {
            "All Tabs"
        };
        let mut add = |id: &str, label: &str, filter, checked, section| {
            let mut entry =
                Entry::new(label, "", group, Intent::SidebarFilter(filter)).in_section(section);
            entry.id = Some(format!("sidebar-filter:{id}").into());
            entry.current = checked;
            entries.push(entry);
        };
        if activity {
            for (id, label, grouping) in [
                ("priority", "Group by Priority", ActivityView::Priority),
                ("session", "Group by Session", ActivityView::Session),
            ] {
                add(
                    id,
                    label,
                    GroupActivity(grouping),
                    prefs.activity_grouping == grouping,
                    0,
                );
            }
            add(
                "idle",
                "Show Idle Tabs",
                ShowIdleActivity,
                !prefs.hide_idle_activity,
                1,
            );
        } else {
            add(
                "idle",
                "Show Idle Tabs",
                ShowIdleTabs,
                !prefs.hide_idle_tabs,
                0,
            );
        }
        entries
    }
}
