//! A bedside host at a glance, read from its newest sample and its
//! daemon's info for the rich tooltip: what the host is, CPU with each
//! core, load, memory and swap, each GPU, its filesystems, network,
//! the hottest sensor and fans, power and battery, and what its agents,
//! jobs and alerts amount to. Each part is None, or empty, where the host
//! does not report it.

use crate::system_load::Glance;
use bedside_client::{Info, OwnedSample, proto::info::Os, series};

/// Filesystems listed after the home one, at most.
pub(crate) const OTHER_FILESYSTEMS: usize = 4;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Memory {
    /// MiB.
    pub used: f32,
    pub total: f32,
    pub available: Option<f32>,
    pub swap_used: Option<f32>,
    pub swap_total: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Card {
    pub name: String,
    pub busy: Option<f32>,
    /// MiB.
    pub memory_used: Option<f32>,
    pub memory_total: Option<f32>,
    pub temperature: Option<f32>,
    pub power: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Filesystem {
    pub mount: String,
    /// MiB.
    pub available: f32,
    pub size: f32,
}

impl Filesystem {
    pub(crate) fn used_percent(&self) -> f32 {
        if self.size > 0. {
            ((self.size - self.available) / self.size * 100.).clamp(0., 100.)
        } else {
            0.
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Power {
    /// The CPU package's (or Apple's CPU), watts.
    pub cpu: Option<f32>,
    /// The whole machine's, when measured.
    pub total: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Battery {
    pub charge: f32,
    /// On external power.
    pub plugged: Option<bool>,
    /// Minutes left, or to full while charging.
    pub minutes: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Summary {
    pub host: Option<String>,
    pub os: Option<Os>,
    pub cpu_model: Option<String>,
    pub uptime: Option<u64>,
    pub cpu: Option<f32>,
    /// Each core's share, in order.
    pub cores: Vec<f32>,
    pub load: Option<[f32; 3]>,
    pub memory: Option<Memory>,
    pub cards: Vec<Card>,
    pub home: Option<Filesystem>,
    pub filesystems: Vec<Filesystem>,
    /// Every interface's together, KiB/s.
    pub received: Option<f32>,
    pub sent: Option<f32>,
    /// The hottest temperature, and its sensor.
    pub hottest: Option<(String, f32)>,
    /// The fastest fan, rpm.
    pub fan: Option<f32>,
    pub power: Power,
    pub battery: Option<Battery>,
    pub counts: crate::system_load::bedside::Counts,
}

impl Summary {
    pub(crate) fn of(glance: &Glance) -> Self {
        let (info, sample) = (&*glance.info, &glance.sample);
        let get = |name: &str| sample.get(name).map(|value| value as f32);
        let (home, filesystems) = filesystems(info, sample);
        let (received, sent) = network(sample);
        Self {
            host: info.host().map(str::to_owned),
            os: info.os(),
            cpu_model: info.cpu_model().map(str::to_owned),
            uptime: info
                .boot()
                .and_then(|boot| sample.system_time().duration_since(boot).ok())
                .map(|up| up.as_secs()),
            cpu: sample.cpu().map(|cpu| cpu as f32),
            cores: (0..super::catalog::CORES)
                .map_while(|core| get(&series::core(core)))
                .collect(),
            load: sample
                .load()
                .map(|load| [load.one as f32, load.five as f32, load.fifteen as f32]),
            memory: sample.memory().map(|memory| Memory {
                used: memory.used as f32,
                total: memory.total as f32,
                available: memory.avail.map(|value| value as f32),
                swap_used: memory.swap_used.map(|value| value as f32),
                swap_total: memory
                    .swap_total
                    .map(|value| value as f32)
                    .filter(|total| *total > 0.),
            }),
            cards: sample
                .gpus(info)
                .into_iter()
                .map(|(card, reading)| Card {
                    name: card.name,
                    busy: reading.usage.map(|value| value as f32),
                    memory_used: reading.mem_used.map(|value| value as f32),
                    memory_total: reading.mem_total.map(|value| value as f32),
                    temperature: reading.temp.map(|value| value as f32),
                    power: reading.power.map(|value| value as f32),
                })
                .collect(),
            home,
            filesystems,
            received,
            sent,
            hottest: sample
                .iter()
                .filter_map(|(name, value)| Some((name.strip_prefix("t.")?, value? as f32))) // i18n: data
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(name, value)| (name.to_owned(), value)),
            fan: sample
                .iter()
                .filter(|(name, _)| name.starts_with("fan.")) // i18n: data
                .filter_map(|(_, value)| value)
                .map(|value| value as f32)
                .max_by(f32::total_cmp),
            power: Power {
                cpu: get(series::P_PKG).or_else(|| get(series::P_CPU)),
                total: [series::P_WALL, series::P_SYS, series::P_IN]
                    .into_iter()
                    .find_map(|name| get(name).filter(|watts| *watts > 0.)),
            },
            battery: get(series::BATT).map(|charge| Battery {
                charge,
                plugged: get(series::AC).map(|ac| ac > 0.),
                minutes: get("batt.min").filter(|minutes| *minutes > 0.), // i18n: data
            }),
            counts: glance.counts,
        }
    }
}

/// The home filesystem, and up to [`OTHER_FILESYSTEMS`] others.
fn filesystems(info: &Info, sample: &OwnedSample) -> (Option<Filesystem>, Vec<Filesystem>) {
    let home = info.home_fs();
    let mut others = Vec::new();
    let mut found = None;
    for (label, shown) in measured(info, sample) {
        if home == Some(label.as_str()) {
            found = Some(shown);
        } else if others.len() < OTHER_FILESYSTEMS {
            others.push(shown);
        }
    }
    (found, others)
}

/// Every filesystem the daemon measures, in the order its info lists them.
pub(crate) fn every_filesystem(glance: &Glance) -> Vec<Filesystem> {
    measured(&glance.info, &glance.sample)
        .map(|(_, shown)| shown)
        .collect()
}

/// Each filesystem with a size, by label.
fn measured<'a>(
    info: &'a Info,
    sample: &'a OwnedSample,
) -> impl Iterator<Item = (String, Filesystem)> + 'a {
    info.filesystems().into_iter().filter_map(move |fs| {
        let reading = sample.fs(&fs.label).filter(|reading| reading.size > 0.)?;
        Some((
            fs.label,
            Filesystem {
                mount: fs.mount,
                available: reading.avail as f32,
                size: reading.size as f32,
            },
        ))
    })
}

/// Every interface's traffic together, KiB/s.
fn network(sample: &OwnedSample) -> (Option<f32>, Option<f32>) {
    let mut sums = (None::<f32>, None::<f32>);
    for (name, value) in sample.iter() {
        let Some(value) = value else { continue };
        let Some(rest) = name.strip_prefix("n.") else {
            continue;
        }; // i18n: data
        let slot = if rest.ends_with(".rx") {
            &mut sums.0
        } else if rest.ends_with(".tx") {
            &mut sums.1
        } else {
            continue;
        };
        *slot = Some(slot.unwrap_or(0.) + value as f32);
    }
    sums
}
