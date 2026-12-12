//! A reading written out in its unit, as short as a legend or a table
//! column wants: `42%`, `6.8 GB`, `1.2 MB/s`, `71 °C`, `1,200 rpm`,
//! `38 W`, `2h 5m`.

use crate::i18n::fl;

/// What a series measures, as bedside stores it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Unit {
    /// A share, 0 to 100 (a core's can pass 100).
    Percent,
    /// Mebibytes.
    Mib,
    /// Kibibytes a second.
    KibPerSec,
    Celsius,
    Rpm,
    Watts,
    Minutes,
    /// A load average: tasks.
    Tasks,
}

impl Unit {
    /// The highest a graph in this unit draws to before it scales to its
    /// data: a share fills at 100%.
    pub(crate) fn ceiling(self) -> Option<f32> {
        (self == Self::Percent).then_some(100.)
    }
}

/// `value` in `unit`.
pub(crate) fn value(value: f32, unit: Unit) -> String {
    match unit {
        Unit::Percent => fl!("system-monitor-percent", value = format!("{value:.0}")),
        Unit::Mib => bytes(f64::from(value) * MIB),
        Unit::KibPerSec => rate(f64::from(value) * 1024.),
        Unit::Celsius => fl!("system-monitor-celsius", value = format!("{value:.0}")),
        Unit::Rpm => fl!("system-monitor-rpm", value = format!("{value:.0}")),
        Unit::Watts if value < 10. => fl!("system-monitor-watts", value = format!("{value:.1}")),
        Unit::Watts => fl!("system-monitor-watts", value = format!("{value:.0}")),
        Unit::Minutes => crate::system_load::uptime((value.max(0.) as u64).saturating_mul(60)),
        Unit::Tasks => format!("{value:.2}"),
    }
}

const MIB: f64 = (1u64 << 20) as f64;

/// A size in binary units: `512 MB`, `6.8 GB`, `1.2 TB`.
pub(crate) fn bytes(bytes: f64) -> String {
    if bytes < 1024. * MIB {
        fl!(
            "system-monitor-megabytes",
            size = format!("{:.0}", (bytes / MIB).max(0.))
        )
    } else {
        crate::system_load::storage(bytes as u64)
    }
}

/// Bytes a second: `340 KB/s`, `1.2 MB/s`, `3.4 GB/s`.
pub(crate) fn rate(bytes: f64) -> String {
    let kib = bytes.max(0.) / 1024.;
    if kib < 1024. {
        fl!("system-monitor-rate-kilobytes", rate = format!("{kib:.0}"))
    } else if kib < 1024. * 1024. {
        fl!(
            "system-monitor-rate-megabytes",
            rate = format!("{:.1}", kib / 1024.)
        )
    } else {
        fl!(
            "system-monitor-rate-gigabytes",
            rate = format!("{:.1}", kib / 1024. / 1024.)
        )
    }
}

/// Watt-hours: `12 Wh`, `3.4 kWh`.
pub(crate) fn energy(watt_hours: f64) -> String {
    if watt_hours < 1000. {
        fl!(
            "system-monitor-watt-hours",
            energy = format!("{watt_hours:.0}")
        )
    } else {
        fl!(
            "system-monitor-kilowatt-hours",
            energy = format!("{:.1}", watt_hours / 1000.)
        )
    }
}
