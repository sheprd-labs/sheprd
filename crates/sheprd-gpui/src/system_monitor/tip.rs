//! The tooltip of a bedside host's load: a small card in the mobile app's
//! manner, read from the host's newest glance (`summary`) and the CPU's
//! recent shares the sampler keeps, with a hint that a click opens the
//! System monitor. Hosts without bedside keep their plain one.
//! [`summary_text`] writes the same readings as text, for layouts whose
//! tooltips are text only (Moonframe's).

use super::{
    catalog::Kind,
    format::{self, Unit},
    panels::color,
    summary::{Card, Filesystem, Summary},
};
use crate::{
    config::Theme,
    i18n::fl,
    system_load::{CPU_WARN, DISK_WARN, Glance, Live, MEMORY_WARN, severity},
    usage::Host,
};
use bedside_client::proto::info::Os;
use gpui::{prelude::*, *};
use std::sync::Arc;

/// The card's width: a phone card's, roughly.
const WIDTH: f32 = 320.;
const LABEL_WIDTH: f32 = 44.;
const METER_WIDTH: f32 = 96.;
const VALUE_WIDTH: f32 = 40.;
/// The CPU graph's bars: one per recent sample.
const GRAPH_HEIGHT: f32 = 18.;
const CORE_HEIGHT: f32 = 10.;
/// Cores the strip draws; a bigger machine's strip ends there.
const CORES: usize = 96;

/// The rich tooltip's view: a small card in the mobile app's manner. The
/// host and its uptime, what it is, then a row per part with a label, a
/// thin meter, its share and a word more, the CPU's recent samples as a
/// small bar graph, and the agents, jobs and alerts as pills. Everything is
/// read from the glance the sampler already holds: showing it asks the
/// daemon nothing. While it shows, it follows the newer glances the
/// window publishes ([`Live`]).
pub(crate) struct Tip {
    pub(crate) host: Host,
    pub(crate) name: SharedString,
    pub(crate) glance: Arc<Glance>,
    pub(crate) theme: Theme,
    /// The host's error, while its newest sample failed.
    pub(crate) error: Option<SharedString>,
    pub(crate) _live: Option<Subscription>,
}

impl Tip {
    /// A tooltip builder for `host`'s `glance`, named `name`; the tooltip
    /// follows the newer ones while it shows.
    pub(crate) fn tooltip(
        host: Host,
        name: String,
        glance: Arc<Glance>,
        theme: &Theme,
        error: Option<String>,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let (name, theme, error) = (
            SharedString::from(name),
            theme.clone(),
            error.map(SharedString::from),
        );
        move |_, cx| {
            cx.new(|cx| {
                let live = cx.observe_global::<Live>(Self::follow);
                Self {
                    host: host.clone(),
                    name: name.clone(),
                    glance: glance.clone(),
                    theme: theme.clone(),
                    error: error.clone(),
                    _live: Some(live),
                }
            })
            .into()
        }
    }

    /// Takes the host's newest glance and error, and draws again when they
    /// changed.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let Some(reading) = Live::reading(cx, &self.host) else {
            return;
        };
        let error = reading.error().map(SharedString::from);
        let Some(glance) = reading.glance().cloned() else {
            return;
        };
        if *glance != *self.glance || error != self.error {
            self.glance = glance;
            self.error = error;
            cx.notify();
        }
    }
}

/// A thin rounded meter filled to `percent`: `normal`, or by `warn`.
fn meter(theme: &Theme, percent: f32, warn: f32, normal: u32) -> Div {
    div()
        .flex_none()
        .w(px(METER_WIDTH))
        .h(px(5.))
        .rounded_full()
        .bg(rgb(theme.active))
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(relative((percent / 100.).clamp(0., 1.)))
                .rounded_full()
                .bg(rgb(severity(percent, warn, theme, normal))),
        )
}

/// One row: a label, then what follows it.
fn row(theme: &Theme, key: &'static str, label: String) -> Div {
    div()
        .debug_selector(move || format!("system-load-tip-{key}")) // i18n: data
        .flex()
        .items_center()
        .gap_2()
        .min_h(px(16.))
        .child(
            div()
                .flex_none()
                .w(px(LABEL_WIDTH))
                .text_size(px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.muted))
                .child(label),
        )
}

/// A row with a meter: its share, then `detail`.
fn metered(
    theme: &Theme,
    key: &'static str,
    label: String,
    percent: f32,
    (warn, normal): (f32, u32),
    detail: Option<String>,
) -> Div {
    row(theme, key, label)
        .child(meter(theme, percent, warn, normal))
        .child(
            div()
                .flex_none()
                .w(px(VALUE_WIDTH))
                .flex()
                .justify_end()
                .child(format::value(percent, Unit::Percent)),
        )
        .children(detail.map(|detail| {
            div()
                .min_w_0()
                .text_color(rgb(theme.subtext()))
                .child(detail)
        }))
}

/// A row of text only.
fn plain(theme: &Theme, key: &'static str, label: String, text: String) -> Div {
    row(theme, key, label).child(div().min_w_0().text_color(rgb(theme.subtext())).child(text))
}

/// A count as a small pill in `color`.
fn pill(theme: &Theme, color: u32, text: String) -> Div {
    div()
        .px(px(6.))
        .rounded_full()
        .text_size(px(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme.background))
        .bg(rgb(color))
        .child(text)
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.theme;
        let summary = Summary::of(&self.glance);
        let lines = lines(&summary);
        let uptime = summary.uptime.map(crate::system_load::uptime);
        let mut card = div()
            .debug_selector(|| "system-load-tip".into())
            .flex()
            .flex_col()
            .gap(px(3.))
            .px(px(10.))
            .py(px(8.))
            .w(px(WIDTH))
            .rounded(px(crate::config::corners::PANEL))
            .border_1()
            .border_color(rgb(theme.active))
            .shadow_md()
            .text_size(px(11.))
            .text_color(rgb(theme.foreground))
            .bg(rgb(theme.surface))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.name.clone()),
                    )
                    .children(uptime.map(|uptime| {
                        div().flex_none().text_color(rgb(theme.muted)).child(uptime)
                    })),
            )
            .child(
                div()
                    .pb(px(3.))
                    .text_size(px(10.))
                    .text_color(rgb(theme.muted))
                    .child(about(&summary, self.glance.info.get("version"))),
            );
        if let Some(cpu) = summary.cpu {
            card = card
                .child(
                    row(theme, "cpu", fl!("system-monitor-tip-cpu"))
                        .child(history(theme, &self.glance.recent))
                        .child(
                            div()
                                .flex_none()
                                .w(px(VALUE_WIDTH))
                                .flex()
                                .justify_end()
                                .text_color(rgb(severity(cpu, CPU_WARN, theme, theme.foreground)))
                                .child(format::value(cpu, Unit::Percent)),
                        )
                        .children(lines.load.clone().map(|load| {
                            div().min_w_0().text_color(rgb(theme.subtext())).child(load)
                        })),
                )
                .when(!summary.cores.is_empty(), |card| {
                    card.child(
                        row(theme, "cores", fl!("system-monitor-tip-cores"))
                            .child(cores(&summary.cores, theme)),
                    )
                });
        }
        if let Some(memory) = &summary.memory {
            let used = memory.used / memory.total.max(1.) * 100.;
            card = card.child(metered(
                theme,
                "memory",
                fl!("system-monitor-tip-memory"),
                used,
                (MEMORY_WARN, color(theme, Kind::Memory, 0, 0)),
                Some(fl!(
                    "system-monitor-tip-swap-value",
                    used = format::value(memory.used, Unit::Mib),
                    total = format::value(memory.total, Unit::Mib)
                )),
            ));
            if let (Some(swap), Some(total)) = (memory.swap_used, memory.swap_total) {
                card = card.child(metered(
                    theme,
                    "swap",
                    fl!("system-monitor-tip-swap"),
                    swap / total.max(1.) * 100.,
                    (MEMORY_WARN, color(theme, Kind::Memory, 1, 0)),
                    lines.swap.clone(),
                ));
            }
        }
        for (index, card_reading) in summary.cards.iter().enumerate() {
            card = card.child(gpu(theme, index, card_reading));
        }
        if let Some(home) = &summary.home {
            card = card.child(metered(
                theme,
                "disk",
                fl!("system-monitor-tip-disk"),
                home.used_percent(),
                (DISK_WARN, color(theme, Kind::Disks, 0, 0)),
                Some(volume(home)),
            ));
        }
        let texts = [
            (
                "network",
                fl!("system-monitor-tip-network"),
                lines.network.clone(),
            ),
            (
                "sensors",
                fl!("system-monitor-tip-sensors"),
                lines.sensors.clone(),
            ),
            (
                "power",
                fl!("system-monitor-tip-power"),
                lines.power.clone(),
            ),
        ];
        for (key, label, text) in texts {
            if let Some(text) = text {
                card = card.child(plain(theme, key, label, text));
            }
        }
        if let Some(battery) = &summary.battery {
            card = card.child(metered(
                theme,
                "battery",
                fl!("system-monitor-tip-battery"),
                battery.charge,
                (101., color(theme, Kind::Battery, 0, 0)),
                battery
                    .minutes
                    .map(|minutes| format::value(minutes, Unit::Minutes)),
            ));
        }
        let pills = pills(theme, summary.counts);
        if !pills.is_empty() {
            card = card.child(
                div()
                    .debug_selector(|| "system-load-tip-counts".into()) // i18n: data
                    .pt(px(3.))
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(pills),
            );
        }
        if let Some(error) = &self.error {
            card = card.child(div().text_color(rgb(theme.muted)).child(error.clone()));
        }
        card.child(
            div()
                .pt(px(3.))
                .text_size(px(10.))
                .text_color(rgb(theme.muted))
                .child(fl!("system-monitor-tip-open")),
        )
    }
}

/// A GPU's row: its busy share on the meter, in card `index`'s colour as
/// the System monitor draws it, its name, temperature and video memory
/// after.
fn gpu(theme: &Theme, index: usize, card: &Card) -> Div {
    let mut detail = vec![card.name.clone()];
    if let Some(temperature) = card.temperature {
        detail.push(format::value(temperature, Unit::Celsius));
    }
    if let (Some(used), Some(total)) = (card.memory_used, card.memory_total) {
        detail.push(fl!(
            "system-monitor-tip-video-memory",
            used = format::value(used, Unit::Mib),
            total = format::value(total, Unit::Mib)
        ));
    }
    metered(
        theme,
        "gpu",
        fl!("system-monitor-tip-gpu"),
        card.busy.unwrap_or(0.),
        (CPU_WARN, color(theme, Kind::Gpu, index, 0)),
        None,
    )
    .child(
        div()
            .flex()
            .gap_1()
            .min_w_0()
            .overflow_hidden()
            .text_color(rgb(theme.subtext()))
            .children(detail.into_iter().map(|part| div().flex_none().child(part))),
    )
}

/// Agents working and waiting, jobs and alerts, each a pill when the
/// daemon counts it and it is not zero.
fn pills(theme: &Theme, counts: crate::system_load::bedside::Counts) -> Vec<Div> {
    let ink = |slot: usize| theme.ink(theme.palette[slot]);
    [
        counts
            .agents_working
            .filter(|count| *count > 0)
            .map(|count| {
                pill(
                    theme,
                    ink(4),
                    fl!("system-monitor-tip-working", count = count),
                )
            }),
        counts
            .agents_waiting
            .filter(|count| *count > 0)
            .map(|count| {
                pill(
                    theme,
                    ink(3),
                    fl!("system-monitor-tip-waiting", count = count),
                )
            }),
        counts
            .jobs
            .filter(|count| *count > 0)
            .map(|count| pill(theme, ink(6), fl!("system-monitor-tip-jobs", jobs = count))),
        counts.alerts.filter(|count| *count > 0).map(|count| {
            pill(
                theme,
                ink(1),
                fl!("system-monitor-tip-alerts", alerts = count),
            )
        }),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The CPU's recent samples as a small line with its soft fill, oldest
/// on the left, coloured by how busy it is now.
fn history(theme: &Theme, recent: &Arc<[f32]>) -> Div {
    let now = recent.last().copied().unwrap_or(0.);
    let color = severity(now, CPU_WARN, theme, color(theme, Kind::Cpu, 0, 0));
    div()
        .flex_none()
        .w(px(METER_WIDTH))
        .h(px(GRAPH_HEIGHT))
        .child(
            super::graph::graph(
                vec![(super::plot::Values::Full(recent.clone()), color)],
                100.,
                theme,
                super::graph::Style {
                    grid: false,
                    hover: None,
                },
            )
            .size_full(),
        )
}

/// Every core's share as a bar standing up, colored by how busy it is.
fn cores(cores: &[f32], theme: &Theme) -> Div {
    div()
        .flex()
        .items_end()
        .gap(px(1.))
        .h(px(CORE_HEIGHT))
        .children(cores.iter().take(CORES).map(|share| {
            div()
                .flex_none()
                .w(px(3.))
                .h(px((CORE_HEIGHT * share.clamp(0., 100.) / 100.).max(1.)))
                .bg(rgb(severity(*share, CPU_WARN, theme, theme.muted)))
        }))
}

/// The host's system, processor, uptime and bedside's version.
pub(crate) fn about(summary: &Summary, version: Option<&str>) -> String {
    let os = match summary.os {
        Some(Os::Linux) => fl!("system-monitor-os-linux"),
        Some(Os::MacOs) => fl!("system-monitor-os-macos"),
        Some(Os::Windows) => fl!("system-monitor-os-windows"),
        _ => fl!("system-monitor-os-other"),
    };
    let cpu = summary.cpu_model.clone().unwrap_or_default();
    let uptime = summary
        .uptime
        .map(crate::system_load::uptime)
        .unwrap_or_default();
    fl!(
        "system-monitor-about",
        os = os,
        cpu = cpu,
        cores = summary.cores.len(),
        uptime = uptime,
        version = version.unwrap_or_default().to_owned()
    )
}

/// Each line's text, None where the host does not report it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Lines {
    pub cpu: Option<String>,
    pub load: Option<String>,
    pub memory: Option<String>,
    pub swap: Option<String>,
    pub cards: Vec<String>,
    /// The home filesystem, and its used share.
    pub home: Option<(String, f32)>,
    pub filesystems: Option<String>,
    pub network: Option<String>,
    pub sensors: Option<String>,
    pub power: Option<String>,
    pub battery: Option<String>,
    pub agents: Option<String>,
}

pub(crate) fn lines(summary: &Summary) -> Lines {
    let joined = |parts: Vec<String>| (!parts.is_empty()).then(|| parts.join(" \u{b7} ")); // i18n: data
    Lines {
        cpu: summary.cpu.map(|cpu| {
            fl!(
                "system-monitor-tip-cpu-value",
                percent = format::value(cpu, Unit::Percent),
                cores = summary.cores.len()
            )
        }),
        load: summary.load.map(|[one, five, fifteen]| {
            fl!(
                "system-monitor-tip-load-value",
                one = format!("{one:.2}"),
                five = format!("{five:.2}"),
                fifteen = format!("{fifteen:.2}")
            )
        }),
        memory: summary.memory.as_ref().map(|memory| {
            fl!(
                "system-monitor-tip-memory-value",
                used = format::value(memory.used, Unit::Mib),
                total = format::value(memory.total, Unit::Mib),
                available = format::value(
                    memory.available.unwrap_or(memory.total - memory.used),
                    Unit::Mib
                )
            )
        }),
        swap: summary.memory.as_ref().and_then(|memory| {
            Some(fl!(
                "system-monitor-tip-swap-value",
                used = format::value(memory.swap_used.unwrap_or(0.), Unit::Mib),
                total = format::value(memory.swap_total?, Unit::Mib)
            ))
        }),
        cards: summary.cards.iter().map(card).collect(),
        home: summary
            .home
            .as_ref()
            .map(|home| (volume(home), home.used_percent())),
        filesystems: joined(summary.filesystems.iter().map(volume).collect()),
        network: summary.received.zip(summary.sent).map(|(received, sent)| {
            fl!(
                "system-monitor-tip-network-value",
                received = format::value(received, Unit::KibPerSec),
                sent = format::value(sent, Unit::KibPerSec)
            )
        }),
        sensors: joined(
            [
                summary.hottest.as_ref().map(|(sensor, celsius)| {
                    fl!(
                        "system-monitor-tip-hottest",
                        sensor = sensor.as_str(),
                        temperature = format::value(*celsius, Unit::Celsius)
                    )
                }),
                summary.fan.map(|rpm| {
                    fl!(
                        "system-monitor-tip-fan",
                        speed = format::value(rpm, Unit::Rpm)
                    )
                }),
            ]
            .into_iter()
            .flatten()
            .collect(),
        ),
        power: joined(
            [
                summary.power.cpu.map(|watts| {
                    fl!(
                        "system-monitor-tip-power-cpu",
                        power = format::value(watts, Unit::Watts)
                    )
                }),
                summary.power.total.map(|watts| {
                    fl!(
                        "system-monitor-tip-power-total",
                        power = format::value(watts, Unit::Watts)
                    )
                }),
            ]
            .into_iter()
            .flatten()
            .collect(),
        ),
        battery: summary.battery.as_ref().map(|battery| {
            let charge = format::value(battery.charge, Unit::Percent);
            let left = battery
                .minutes
                .map(|minutes| format::value(minutes, Unit::Minutes))
                .unwrap_or_default();
            match battery.plugged {
                Some(true) => fl!(
                    "system-monitor-tip-battery-charging",
                    charge = charge,
                    left = left
                ),
                _ => fl!(
                    "system-monitor-tip-battery-value",
                    charge = charge,
                    left = left
                ),
            }
        }),
        agents: agents(summary),
    }
}

fn card(card: &Card) -> String {
    let mut parts = vec![card.name.clone()];
    if let Some(busy) = card.busy {
        parts.push(format::value(busy, Unit::Percent));
    }
    if let (Some(used), Some(total)) = (card.memory_used, card.memory_total) {
        parts.push(fl!(
            "system-monitor-tip-video-memory",
            used = format::value(used, Unit::Mib),
            total = format::value(total, Unit::Mib)
        ));
    }
    if let Some(celsius) = card.temperature {
        parts.push(format::value(celsius, Unit::Celsius));
    }
    if let Some(watts) = card.power {
        parts.push(format::value(watts, Unit::Watts));
    }
    parts.join(" \u{b7} ") // i18n: data
}

fn volume(fs: &Filesystem) -> String {
    fl!(
        "system-monitor-tip-volume",
        mount = fs.mount.as_str(),
        free = format::value(fs.available, Unit::Mib),
        size = format::value(fs.size, Unit::Mib)
    )
}

/// Agents working and waiting, jobs running and alerts active, as far as
/// the daemon counts them.
fn agents(summary: &Summary) -> Option<String> {
    let counts = summary.counts;
    let parts: Vec<String> = [
        counts
            .agents_working
            .zip(counts.agents_waiting)
            .map(|(working, waiting)| {
                fl!(
                    "system-monitor-tip-agents-value",
                    working = working,
                    waiting = waiting
                )
            }),
        counts
            .jobs
            .map(|jobs| fl!("system-monitor-tip-jobs", jobs = jobs)),
        counts
            .alerts
            .map(|alerts| fl!("system-monitor-tip-alerts", alerts = alerts)),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(" \u{b7} ")) // i18n: data
}

/// The tooltip's lines as text, for a layout whose tooltips are text.
pub(crate) fn summary_text(name: &str, glance: &Glance) -> String {
    let summary = Summary::of(glance);
    let lines = lines(&summary);
    let labelled = |label: String, text: Option<String>| {
        text.map(|text| fl!("system-monitor-tip-labelled", label = label, text = text))
    };
    let mut out = vec![name.to_owned(), about(&summary, glance.info.get("version"))];
    out.extend(
        [
            labelled(fl!("system-monitor-tip-cpu"), lines.cpu),
            labelled(fl!("system-monitor-tip-load"), lines.load),
            labelled(fl!("system-monitor-tip-memory"), lines.memory),
            labelled(fl!("system-monitor-tip-swap"), lines.swap),
        ]
        .into_iter()
        .flatten(),
    );
    out.extend(
        lines
            .cards
            .into_iter()
            .filter_map(|card| labelled(fl!("system-monitor-tip-gpu"), Some(card))),
    );
    out.extend(
        [
            labelled(
                fl!("system-monitor-tip-disk"),
                lines.home.map(|(home, _)| home),
            ),
            labelled(fl!("system-monitor-tip-volumes"), lines.filesystems),
            labelled(fl!("system-monitor-tip-network"), lines.network),
            labelled(fl!("system-monitor-tip-sensors"), lines.sensors),
            labelled(fl!("system-monitor-tip-power"), lines.power),
            labelled(fl!("system-monitor-tip-battery"), lines.battery),
            labelled(fl!("system-monitor-tip-agents"), lines.agents),
            Some(fl!("system-monitor-tip-open")),
        ]
        .into_iter()
        .flatten(),
    );
    out.join("\n")
}
