//! What a bedside daemon's info says about its host, and its samples read
//! as a [`Sample`], through bedside-client's typed readings: sizes come in
//! MiB, shares in percent, and a series the daemon has no value for reads
//! as none. Each GPU's series are named by the daemon's info
//! (`Info::gpus`), whatever its vendor, so a new kind of card needs no
//! change here.

use super::super::{
    Memory, Sample,
    gpu::{Card, Gpu},
    sample::Disk,
};
use bedside_client::{GpuVendor, Info, Sample as Live, proto::info::Os};
use std::{path::Path, time::SystemTime};

const MIB: f64 = (1u64 << 20) as f64;
/// Maximum GPU cards tracked per host, matching history backfill so a
/// misbehaving daemon cannot force unbounded work on every sample.
pub(super) const MAX_CARDS: usize = 16;

/// Where home directories usually are, for a daemon too old to say which
/// filesystem holds its user's (`home_fs`, bedside after 0.3.0) on a host
/// whose home is not known here.
// i18n: data
const LINUX_HOMES: &str = "/home/user";
// i18n: data
const MACOS_HOMES: &str = "/Users/user";

/// What the daemon's info says, read once per connection.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Described {
    cores: Option<u32>,
    boot: Option<SystemTime>,
    cards: Vec<bedside_client::Gpu>,
    /// The label of the filesystem holding home directories.
    home_fs: Option<String>,
}

impl Described {
    /// `home` is the home directory when known (this machine). The disk
    /// shown is the filesystem the daemon says holds its user's home; a
    /// daemon too old to say has it found by mount point instead.
    pub(super) fn new(info: &Info, home: Option<&Path>) -> Self {
        let home_fs = info.home_fs().map(str::to_owned).or_else(|| {
            let guessed = Path::new(if info.os() == Some(Os::MacOs) {
                MACOS_HOMES
            } else {
                LINUX_HOMES
            });
            home_filesystem(info, home.unwrap_or(guessed))
        });
        let mut cards = info.gpus();
        cards.truncate(MAX_CARDS);
        Self {
            cores: info
                .cores()
                .map(|cores| cores.logical)
                .filter(|cores| *cores > 0),
            boot: info.boot(),
            cards,
            home_fs,
        }
    }

    /// Each card's usage series (`g0.u`, `a0.u`, ...), for those that have
    /// one.
    pub(super) fn usage_series(&self) -> impl Iterator<Item = &str> {
        self.cards.iter().filter_map(|card| card.usage.as_deref())
    }

    pub(super) fn sample(&self, live: &Live<'_>, gpu: bool) -> Sample {
        let disk = self.home_fs.as_deref().and_then(|label| {
            let fs = live.fs(label)?;
            let total = bytes(fs.size)?;
            (total > 0).then(|| Disk {
                available: bytes(fs.avail).unwrap_or(0).min(total),
                total,
            })
        });
        Sample {
            cpu: live.cpu().map(percent),
            memory: live
                .memory()
                .and_then(|memory| memory_of(memory.used, memory.total)),
            cores: self.cores,
            load: live
                .load()
                .map(|load| [load.one as f32, load.five as f32, load.fifteen as f32]),
            disk,
            uptime: self
                .boot
                .and_then(|boot| Some(live.system_time().duration_since(boot).ok()?.as_secs())),
            gpu: if gpu {
                Gpu::combine(self.cards.iter().map(|card| {
                    let reading = live.gpu(card);
                    Card {
                        busy: reading.usage.map(percent),
                        memory: reading
                            .mem_used
                            .zip(reading.mem_total)
                            .filter(|_| dedicated(card.vendor))
                            .and_then(|(used, total)| memory_of(used, total)),
                    }
                }))
            } else {
                None
            },
        }
    }
}

/// Whether `vendor`'s cards have video memory of their own. Apple and
/// Raspberry Pi GPUs share the system's, which the memory gauge already
/// shows, so they read as busy share alone, as they do when read by tools.
fn dedicated(vendor: GpuVendor) -> bool {
    !matches!(vendor, GpuVendor::Apple | GpuVendor::Broadcom)
}

/// The label of the listed filesystem holding `home`: the one with the
/// longest mount point above it.
fn home_filesystem(info: &Info, home: &Path) -> Option<String> {
    info.filesystems()
        .into_iter()
        .filter(|fs| home.starts_with(&fs.mount))
        .max_by_key(|fs| fs.mount.len())
        .map(|fs| fs.label)
}

/// Used and total MiB as bytes; None without a total.
fn memory_of(used: f64, total: f64) -> Option<Memory> {
    let total = bytes(total).filter(|total| *total > 0)?;
    Some(Memory {
        used: bytes(used).unwrap_or(0).min(total),
        total,
    })
}

/// MiB in bytes; None when negative or not a number.
fn bytes(mib: f64) -> Option<u64> {
    (mib.is_finite() && mib >= 0.).then_some((mib * MIB) as u64)
}

fn percent(value: f64) -> f32 {
    (value as f32).clamp(0., 100.)
}
