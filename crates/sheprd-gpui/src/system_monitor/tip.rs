//! The tooltip of a bedside host's load: everything at a glance, from its
//! newest sample and its daemon's info (`summary`), in short labelled
//! lines with a strip of every core's share, and a hint that a click
//! opens the System monitor. Hosts without bedside keep their plain one.
//! [`summary_text`] writes the same lines as text, for layouts that show
//! only text tooltips.

use super::{
    format::{self, Unit},
    summary::{Card, Filesystem, Summary},
};
use crate::{
    config::Theme,
    i18n::fl,
    system_load::{CPU_WARN, DISK_WARN, Glance, MEMORY_WARN, severity},
};
use bedside_client::proto::info::Os;
use gpui::{prelude::*, *};
use std::sync::Arc;

const CORE_WIDTH: f32 = 4.;
const CORE_HEIGHT: f32 = 14.;
/// Cores the strip draws; a bigger machine's strip ends there.
const CORES: usize = 128;
const LABEL_WIDTH: f32 = 64.;

/// The rich tooltip's view.
pub(crate) struct Tip {
    pub(crate) name: SharedString,
    pub(crate) glance: Arc<Glance>,
    pub(crate) theme: Theme,
    /// The host's error, while its newest sample failed.
    pub(crate) error: Option<SharedString>,
}

impl Tip {
    /// A tooltip builder for `glance`, named `name`.
    pub(crate) fn tooltip(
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
            cx.new(|_| Self {
                name: name.clone(),
                glance: glance.clone(),
                theme: theme.clone(),
                error: error.clone(),
            })
            .into()
        }
    }
}

/// One `LABEL  value` line.
fn line(theme: &Theme, label: String, value: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_none()
                .w(px(LABEL_WIDTH))
                .text_color(rgb(theme.muted))
                .child(label),
        )
        .child(div().min_w_0().child(value))
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.theme;
        let summary = Summary::of(&self.glance);
        let lines = lines(&summary);
        let colored = |value: f32, warn: f32, text: String| {
            div()
                .text_color(rgb(severity(value, warn, theme, theme.foreground)))
                .child(text)
        };
        let mut body = div()
            .debug_selector(|| "system-load-tip".into())
            .flex()
            .flex_col()
            .gap_1()
            .px(px(10.))
            .py(px(8.))
            .max_w(px(460.))
            .rounded(px(crate::config::corners::CONTROL))
            .shadow_md()
            .text_size(px(12.))
            .text_color(rgb(theme.foreground))
            .bg(rgb(theme.surface))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.name.clone()),
            )
            .child(
                div()
                    .text_color(rgb(theme.subtext()))
                    .child(about(&summary, self.glance.info.get("version"))),
            );
        if let Some(cpu) = summary.cpu {
            body = body.child(line(
                theme,
                fl!("system-monitor-tip-cpu"),
                colored(cpu, CPU_WARN, lines.cpu.clone().unwrap_or_default()),
            ));
        }
        if !summary.cores.is_empty() {
            body = body.child(line(
                theme,
                fl!("system-monitor-tip-cores"),
                cores(&summary.cores, theme),
            ));
        }
        let rest = [
            (fl!("system-monitor-tip-load"), lines.load.clone(), None),
            (
                fl!("system-monitor-tip-memory"),
                lines.memory.clone(),
                summary
                    .memory
                    .as_ref()
                    .map(|memory| (memory.used / memory.total.max(1.) * 100., MEMORY_WARN)),
            ),
            (fl!("system-monitor-tip-swap"), lines.swap.clone(), None),
        ];
        for (label, text, level) in rest {
            if let Some(text) = text {
                body = body.child(line(
                    theme,
                    label,
                    match level {
                        Some((value, warn)) => colored(value, warn, text),
                        None => div().child(text),
                    },
                ));
            }
        }
        for card in &lines.cards {
            body = body.child(line(
                theme,
                fl!("system-monitor-tip-gpu"),
                div().child(card.clone()),
            ));
        }
        if let Some((home, used)) = &lines.home {
            body = body.child(line(
                theme,
                fl!("system-monitor-tip-disk"),
                colored(*used, DISK_WARN, home.clone()),
            ));
        }
        let more = [
            (fl!("system-monitor-tip-volumes"), lines.filesystems.clone()),
            (fl!("system-monitor-tip-network"), lines.network.clone()),
            (fl!("system-monitor-tip-sensors"), lines.sensors.clone()),
            (fl!("system-monitor-tip-power"), lines.power.clone()),
            (fl!("system-monitor-tip-battery"), lines.battery.clone()),
            (fl!("system-monitor-tip-agents"), lines.agents.clone()),
        ];
        for (label, text) in more {
            if let Some(text) = text {
                body = body.child(line(theme, label, div().child(text)));
            }
        }
        if let Some(error) = &self.error {
            body = body.child(div().text_color(rgb(theme.muted)).child(error.clone()));
        }
        body.child(
            div()
                .pt_1()
                .text_color(rgb(theme.muted))
                .child(fl!("system-monitor-tip-open")),
        )
    }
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
                .w(px(CORE_WIDTH))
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
