//! The System monitor: a tab, beside the workspace's terminals and pages,
//! showing everything a device's bedside daemon tracks. A click on a
//! device's load (the status bar's CPU, GPU or disk, or a host row's
//! gauges and lines in the sidebar, in either window) opens it; hovering
//! there shows the same host at a glance (`tip`).
//!
//! Graphs over a chosen span (live, an hour, a day, a week) come from the
//! daemon's history and, while live, from the samples the host's load
//! sampler already reads; tables of processes and listening ports come
//! from requests a reader (`feed`) sends on that sampler's connection
//! while the tab is on screen. A device without bedside shows what Sheprd
//! samples itself, and says what bedside adds.
//!
//! Like the Devices overview, it is a tab rather than a popover: its
//! graphs and tables want room, it can sit in a group of its own beside
//! the terminals it concerns, and closing it is what stops its reader.
// i18n: migrated

mod span;
mod view;

#[cfg(feature = "bedside")]
mod body;
#[cfg(feature = "bedside")]
mod catalog;
#[cfg(feature = "bedside")]
mod charts;
#[cfg(feature = "bedside")]
mod columns;
#[cfg(feature = "bedside")]
mod data;
#[cfg(feature = "bedside")]
mod elide;
#[cfg(feature = "bedside")]
mod feed;
#[cfg(feature = "bedside")]
mod format;
#[cfg(feature = "bedside")]
mod graph;
#[cfg(feature = "bedside")]
mod layout;
#[cfg(feature = "bedside")]
mod panels;
#[cfg(feature = "bedside")]
mod plot;
#[cfg(feature = "bedside")]
mod sensor_panel;
#[cfg(feature = "bedside")]
mod sensors;
#[cfg(feature = "bedside")]
mod summary;
#[cfg(feature = "bedside")]
mod tables;
#[cfg(feature = "bedside")]
mod tip;
#[cfg(feature = "bedside")]
mod words;

#[cfg(test)]
mod tests;

pub(crate) use span::Span;
#[cfg(feature = "bedside")]
pub(crate) use tip::{Tip, summary_text};

use crate::{
    SheprdWindow,
    browser::{Location, Store, TabId},
    i18n::fl,
    usage::Host,
    window::Flash,
};
use gpui::{prelude::*, *};
use std::collections::HashMap;
#[cfg(feature = "bedside")]
use std::time::Duration;

/// A page not drawn for this long is off screen: its reader rests.
#[cfg(feature = "bedside")]
const UNSEEN: Duration = Duration::from_secs(3);

/// One open monitor tab's own state.
pub(crate) struct Page {
    /// The device it shows, by endpoint id.
    pub(crate) endpoint: String,
    pub(crate) focus: FocusHandle,
    pub(crate) scroll: ScrollHandle,
    /// The list panel's rows.
    #[cfg(feature = "bedside")]
    pub(crate) rows: ScrollHandle,
    /// The CPU panel's per-core meters when too many cores overflow horizontally.
    #[cfg(feature = "bedside")]
    pub(crate) cores: ScrollHandle,
    /// Which graph the pointer is over.
    #[cfg(feature = "bedside")]
    pub(crate) hover: graph::Hover,
    /// The Sensors panel's room when last drawn.
    #[cfg(feature = "bedside")]
    pub(crate) sensors_room: sensor_panel::Room,
    pub(crate) span: Span,
    /// The tab's size when last drawn, which places its panels.
    pub(crate) size: std::rc::Rc<std::cell::Cell<Option<Size<Pixels>>>>,
    /// Which list the list panel shows.
    #[cfg(feature = "bedside")]
    pub(crate) list: tables::List,
    /// What the processes are sorted by.
    #[cfg(feature = "bedside")]
    pub(crate) sort: bedside_client::SortKey,
    /// When the page was last drawn.
    pub(crate) drawn: Option<std::time::Instant>,
    #[cfg(feature = "bedside")]
    pub(crate) data: data::Data,
    #[cfg(feature = "bedside")]
    feed: Option<feed::Feed>,
}

impl Page {
    fn new(endpoint: String, cx: &mut App) -> Self {
        Self {
            endpoint,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            #[cfg(feature = "bedside")]
            rows: ScrollHandle::new(),
            #[cfg(feature = "bedside")]
            cores: ScrollHandle::new(),
            #[cfg(feature = "bedside")]
            hover: Default::default(),
            #[cfg(feature = "bedside")]
            sensors_room: Default::default(),
            span: Span::default(),
            size: Default::default(),
            #[cfg(feature = "bedside")]
            list: tables::List::default(),
            #[cfg(feature = "bedside")]
            sort: bedside_client::SortKey::Cpu,
            drawn: None,
            #[cfg(feature = "bedside")]
            data: data::Data::default(),
            #[cfg(feature = "bedside")]
            feed: None,
        }
    }

    /// Whether it was drawn lately, at `now`.
    #[cfg(feature = "bedside")]
    fn seen(&self, now: std::time::Instant) -> bool {
        self.drawn
            .is_some_and(|drawn| now.saturating_duration_since(drawn) < UNSEEN)
    }
}

/// Every open monitor tab of a window, by tab.
#[derive(Default)]
pub(crate) struct Monitors {
    pub(crate) pages: HashMap<TabId, Page>,
}

impl SheprdWindow {
    /// Opens the system monitor of the device `endpoint` (an endpoint id)
    /// in a tab of the focused workspace, or brings back the one open there.
    pub(crate) fn open_system_monitor(
        &mut self,
        endpoint: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(device) = self.endpoints.iter().find(|device| device.id == endpoint) else {
            return;
        };
        let location = Location::SystemMonitor {
            endpoint: device.id.clone(),
            host: device.label.clone(),
        };
        let Some((scope, workspace)) = self.browser_key() else {
            self.show_flash(Flash::warning(fl!("system-monitor-no-workspace")), cx);
            return;
        };
        let existing = cx.try_global::<Store>().and_then(|store| {
            store
                .in_workspace(&scope, &workspace)
                .find(|tab| monitors(tab, endpoint))
                .map(|tab| tab.id)
        });
        let opened = existing.or_else(|| {
            Store::update(cx, |store| {
                store.open(scope, &workspace, Some(location), None)
            })
        });
        let Some(id) = opened else {
            self.show_flash(Flash::warning(fl!("system-monitor-too-many-tabs")), cx);
            return;
        };
        self.dismiss_menu(window, cx);
        self.ensure_monitor_page(id, endpoint, cx);
        self.show_browser_tab(id, window, cx);
        if let Some(page) = self.system_monitor.pages.get(&id) {
            window.focus(&page.focus, cx);
        }
        cx.notify();
    }

    /// Opens the selected device's system monitor.
    pub(crate) fn open_selected_system_monitor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self
            .endpoints
            .get(self.selected_endpoint)
            .map(|endpoint| endpoint.id.clone())
        {
            self.open_system_monitor(&id, window, cx);
        }
    }

    fn ensure_monitor_page(&mut self, id: TabId, endpoint: &str, cx: &mut Context<Self>) {
        self.system_monitor
            .pages
            .entry(id)
            .or_insert_with(|| Page::new(endpoint.to_owned(), cx));
    }

    /// Whether a monitor tab is open, so every host's load is sampled.
    pub(crate) fn system_monitor_open(&self) -> bool {
        !self.system_monitor.pages.is_empty()
    }

    /// The host a device's load is read from, by endpoint id.
    pub(crate) fn monitored_host(&self, endpoint: &str) -> Option<Host> {
        self.endpoints
            .iter()
            .find(|device| device.id == endpoint)
            .and_then(|device| Host::load_of(&device.connection.target))
    }

    /// Runs every window tick: gives restored monitor tabs of the focused
    /// workspace a page, drops the pages of closed tabs, and feeds each
    /// page its host's newest sample and its reader's answers, starting
    /// the reader while the page is on screen.
    pub(crate) fn poll_system_monitor(&mut self, cx: &mut Context<Self>) {
        let Some(store) = cx.try_global::<Store>() else {
            self.system_monitor.pages.clear();
            return;
        };
        self.system_monitor
            .pages
            .retain(|id, _| store.get(*id).is_some());
        if let Some((scope, workspace)) = self.browser_key() {
            let missing: Vec<(TabId, String)> = store
                .in_workspace(&scope, &workspace)
                .filter(|tab| !self.system_monitor.pages.contains_key(&tab.id))
                .filter_map(|tab| match &tab.location {
                    Some(Location::SystemMonitor { endpoint, .. }) => {
                        Some((tab.id, endpoint.clone()))
                    }
                    _ => None,
                })
                .collect();
            for (id, endpoint) in missing {
                self.ensure_monitor_page(id, &endpoint, cx);
            }
        }
        #[cfg(feature = "bedside")]
        if self.feed_monitors(std::time::Instant::now()) {
            cx.notify();
        }
    }

    /// Feeds every page; true when one changed.
    #[cfg(feature = "bedside")]
    fn feed_monitors(&mut self, now: std::time::Instant) -> bool {
        let hosts: Vec<(TabId, Option<Host>)> = self
            .system_monitor
            .pages
            .iter()
            .map(|(id, page)| (*id, self.monitored_host(&page.endpoint)))
            .collect();
        let mut changed = false;
        for (id, host) in hosts {
            let glance = host
                .as_ref()
                .and_then(|host| self.system_load.get(host))
                .and_then(|reading| reading.glance().cloned());
            let Some(page) = self.system_monitor.pages.get_mut(&id) else {
                continue;
            };
            // A page off screen takes samples without redrawing.
            if let Some(glance) = &glance {
                changed |= page.data.observe(glance) && page.seen(now);
            }
            let active = page.seen(now) && glance.is_some();
            if page.feed.is_none()
                && active
                && let Some(host) = host
            {
                page.feed = feed::Feed::start(host, page.data.wants(true, page.span, page.sort));
            }
            if let Some(feed) = &page.feed {
                feed.want(&page.data.wants(active, page.span, page.sort));
                let updates: Vec<feed::Update> = feed.updates().collect();
                for update in updates {
                    changed |= page.data.apply(update);
                }
            }
            page.data.shape(page.span);
        }
        changed
    }
}

/// Whether `tab` is the monitor of `endpoint`.
fn monitors(tab: &crate::browser::Tab, endpoint: &str) -> bool {
    matches!(&tab.location, Some(Location::SystemMonitor { endpoint: shown, .. }) if shown == endpoint)
}
