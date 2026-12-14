//! Each host's newest reading, for the load tooltips that are open. A
//! tooltip's view is made once, when it shows; it observes [`Live`], which
//! each window updates when its sampler reports newer readings, and draws
//! itself again from the reading there. Nothing more is asked of the hosts.

use super::{Reading, SystemLoad, render};
use crate::{config::Theme, usage::Host};
use gpui::*;
use std::collections::HashMap;

/// The newest reading of each host a window samples.
#[derive(Default)]
pub(crate) struct Live {
    readings: HashMap<Host, Reading>,
}

impl Global for Live {}

impl Live {
    /// `host`'s newest reading, once a window has published one.
    pub(crate) fn reading<'a>(cx: &'a App, host: &Host) -> Option<&'a Reading> {
        cx.try_global::<Self>()?.readings.get(host)
    }
}

/// Publishes `load`'s readings for the open tooltips, which then draw
/// themselves again. Called when the sampler reported newer readings.
pub(crate) fn publish(load: &SystemLoad, cx: &mut App) {
    let readings: Vec<(Host, Reading)> = load
        .monitors
        .iter()
        .filter(|(_, monitor)| monitor.reading.latest().is_some())
        .map(|(host, monitor)| (host.clone(), monitor.reading.clone()))
        .collect();
    if readings.is_empty() {
        return;
    }
    cx.update_default_global::<Live, _>(|live, _| live.readings.extend(readings));
}

/// The plain load tooltip of a host without a bedside glance: its text,
/// made again from each newer reading.
pub(crate) struct Hint {
    host: Host,
    text: SharedString,
    foreground: u32,
    surface: u32,
    _live: Subscription,
}

impl Hint {
    pub(crate) fn new(host: Host, theme: &Theme, cx: &mut Context<Self>) -> Self {
        let live = cx.observe_global::<Live>(|this, cx| {
            let text = text(cx, &this.host);
            if text != this.text {
                this.text = text;
                cx.notify();
            }
        });
        Self {
            text: text(cx, &host),
            host,
            foreground: theme.foreground,
            surface: theme.surface,
            _live: live,
        }
    }
}

/// `host`'s tooltip text from its newest published reading.
fn text(cx: &App, host: &Host) -> SharedString {
    let empty = Reading::default();
    SharedString::from(render::details(
        Live::reading(cx, host).unwrap_or(&empty),
        host,
    ))
}

#[cfg(all(feature = "bedside", test))]
impl Hint {
    /// What the tooltip says now.
    pub(crate) fn text(&self) -> &str {
        &self.text
    }
}

impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        crate::usage::hint(self.text.clone(), self.foreground, self.surface)
    }
}
