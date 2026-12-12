//! What a bedside daemon's info says about its host, and its samples read
//! as a [`Sample`]. Series names, units and scales are bedside's
//! `docs/PROTOCOL.md` (Info keys, Series): sizes come in MiB, shares in
//! percent, and a series the daemon has no value for reads as none.

use super::super::{
    Memory, Sample,
    gpu::{Card, Gpu},
    sample::Disk,
};
use bedside_client::{Info, Sample as Live};
use std::path::Path;

const MIB: u64 = 1 << 20;

/// Where home directories usually are, for a host whose own is unknown.
// i18n: data
const LINUX_HOMES: &str = "/home/user";
// i18n: data
const MACOS_HOMES: &str = "/Users/user";

/// A GPU's series, by the vendor its prefix names.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CardSeries {
    /// `g0`, `a0`, `m0`, `v0`, ...
    prefix: String,
    /// Its used and total video memory series, for cards with their own.
    memory: Option<(&'static str, &'static str)>,
}

impl CardSeries {
    fn new(prefix: &str) -> Self {
        let memory = match prefix.as_bytes().first() {
            // NVIDIA
            Some(b'g') => Some(("mem", "memt")),
            // AMD
            Some(b'a') => Some(("vram", "vramt")),
            // Apple (`m`) and Raspberry Pi (`v`) GPUs share system memory;
            // a vendor added later reads as busy share alone.
            _ => None,
        };
        Self {
            prefix: prefix.to_owned(),
            memory,
        }
    }

    fn read(&self, live: &Live<'_>) -> Card {
        let series = |name: &str| format!("{}.{name}", self.prefix);
        let memory = self
            .memory
            .and_then(|(used, total)| mib(live, &series(used)).zip(mib(live, &series(total))))
            .map(|(used, total)| Memory {
                used: used.min(total),
                total,
            })
            .filter(|memory| memory.total > 0);
        Card {
            busy: percent(live, &series("u")),
            memory,
        }
    }
}

/// What the daemon's info says, read once per connection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Described {
    cores: Option<u32>,
    /// Boot time, Unix seconds.
    boot: Option<i64>,
    cards: Vec<CardSeries>,
    /// The `<label>` of the `fs.<label>` series holding home directories.
    home_fs: Option<String>,
}

impl Described {
    /// `home` is the home directory when known (this machine); else the
    /// usual place for the host's system is taken.
    pub(super) fn new(info: &Info, home: Option<&Path>) -> Self {
        let guessed = Path::new(if info.get("os") == Some("macos") {
            MACOS_HOMES
        } else {
            LINUX_HOMES
        });
        Self {
            cores: info
                .get("cores")
                .and_then(|cores| cores.parse().ok())
                .filter(|cores| *cores > 0),
            boot: info.get("boot").and_then(|boot| boot.parse().ok()),
            cards: info
                .iter()
                .filter_map(|(key, _)| key.strip_prefix("gpu."))
                .map(CardSeries::new)
                .collect(),
            home_fs: home_filesystem(info, home.unwrap_or(guessed)),
        }
    }

    /// Each card's series prefix (`g0`, `a0`, ...).
    pub(super) fn cards(&self) -> impl Iterator<Item = &str> {
        self.cards.iter().map(|card| card.prefix.as_str())
    }

    pub(super) fn sample(&self, live: &Live<'_>, gpu: bool) -> Sample {
        let memory = mib(live, "mem.used")
            .zip(mib(live, "mem.total"))
            .map(|(used, total)| Memory {
                used: used.min(total),
                total,
            })
            .filter(|memory| memory.total > 0);
        let load = (|| {
            Some([
                live.get("load1")? as f32,
                live.get("load5")? as f32,
                live.get("load15")? as f32,
            ])
        })();
        let disk = self.home_fs.as_ref().and_then(|label| {
            let used = mib(live, &format!("fs.{label}.used"))?;
            let total = mib(live, &format!("fs.{label}.size"))?;
            // `used` is the size less what users may still write, so what
            // is left is theirs.
            (total > 0).then(|| Disk {
                available: total.saturating_sub(used),
                total,
            })
        });
        Sample {
            cpu: percent(live, "cpu"),
            memory,
            cores: self.cores,
            load,
            disk,
            uptime: self
                .boot
                .and_then(|boot| u64::try_from(live.time().checked_sub(boot)?).ok()),
            gpu: if gpu {
                Gpu::combine(self.cards.iter().map(|card| card.read(live)))
            } else {
                None
            },
        }
    }
}

/// The label of the listed filesystem holding `home`: the one with the
/// longest mount point above it. bedside lists each local filesystem of a
/// gigabyte or more once, under its shortest mount point, as `fs.<label>`
/// keys whose value is that mount point (`fs.<label>.dev` keys name its
/// devices and are skipped).
fn home_filesystem(info: &Info, home: &Path) -> Option<String> {
    info.iter()
        .filter_map(|(key, mount)| Some((key.strip_prefix("fs.")?, mount)))
        .filter(|(label, _)| !label.contains('.'))
        .filter(|(_, mount)| home.starts_with(mount))
        .max_by_key(|(_, mount)| mount.len())
        .map(|(label, _)| label.to_owned())
}

/// A series in MiB, in bytes.
fn mib(live: &Live<'_>, name: &str) -> Option<u64> {
    live.get(name)
        .filter(|value| *value >= 0.)
        .map(|value| (value as u64).saturating_mul(MIB))
}

fn percent(live: &Live<'_>, name: &str) -> Option<f32> {
    live.get(name).map(|value| (value as f32).clamp(0., 100.))
}
