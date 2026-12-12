//! The words for the catalog's sections, graphs and lines.

use super::catalog::{Kind, Label, Title};
use crate::i18n::fl;

pub(crate) fn kind(kind: Kind) -> String {
    match kind {
        Kind::Cpu => fl!("system-monitor-section-cpu"),
        Kind::Memory => fl!("system-monitor-section-memory"),
        Kind::Gpu => fl!("system-monitor-section-gpu"),
        Kind::Disks => fl!("system-monitor-section-disks"),
        Kind::Network => fl!("system-monitor-section-network"),
        Kind::Sensors => fl!("system-monitor-section-sensors"),
        Kind::Power => fl!("system-monitor-section-power"),
        Kind::Battery => fl!("system-monitor-section-battery"),
    }
}

pub(crate) fn title(title: &Title) -> String {
    match title {
        Title::Cpu => fl!("system-monitor-chart-cpu"),
        Title::Cores => fl!("system-monitor-chart-cores"),
        Title::Load => fl!("system-monitor-chart-load"),
        Title::Memory => fl!("system-monitor-chart-memory"),
        Title::Swap => fl!("system-monitor-chart-swap"),
        Title::Gpu(name) => name.clone(),
        Title::Disk(disk) => fl!("system-monitor-chart-disk", disk = disk.as_str()),
        Title::Network(iface) => fl!("system-monitor-chart-network", interface = iface.as_str()),
        Title::Temperatures => fl!("system-monitor-chart-temperatures"),
        Title::Fans => fl!("system-monitor-chart-fans"),
        Title::Power => fl!("system-monitor-chart-power"),
        Title::Battery => fl!("system-monitor-chart-battery"),
        Title::BatteryPower => fl!("system-monitor-chart-battery-power"),
    }
}

pub(crate) fn label(label: &Label) -> String {
    match label {
        Label::Total => fl!("system-monitor-line-total"),
        Label::Busiest => fl!("system-monitor-line-busiest"),
        Label::OneMinute => fl!("system-monitor-line-one-minute"),
        Label::FiveMinutes => fl!("system-monitor-line-five-minutes"),
        Label::FifteenMinutes => fl!("system-monitor-line-fifteen-minutes"),
        Label::Used => fl!("system-monitor-line-used"),
        Label::Cache => fl!("system-monitor-line-cache"),
        Label::Compressed => fl!("system-monitor-line-compressed"),
        Label::Swap => fl!("system-monitor-line-swap"),
        Label::Busy => fl!("system-monitor-line-busy"),
        Label::VideoMemory => fl!("system-monitor-line-video-memory"),
        Label::Temperature => fl!("system-monitor-line-temperature"),
        Label::Power => fl!("system-monitor-line-power"),
        Label::Read => fl!("system-monitor-line-read"),
        Label::Write => fl!("system-monitor-line-write"),
        Label::Received => fl!("system-monitor-line-received"),
        Label::Sent => fl!("system-monitor-line-sent"),
        Label::Charge => fl!("system-monitor-line-charge"),
        Label::TimeLeft => fl!("system-monitor-line-time-left"),
        Label::Named(name) => name.clone(),
    }
}
