//! The colours load graphs and meters are drawn in, from the theme: its
//! six hues (red, yellow, green, cyan, blue, magenta) and, between each two
//! neighbours, their even mix, twelve around the wheel. Each kind of
//! reading starts at its own hue ([`CPU`], [`MEMORY`], ...); its second
//! card, disk or core is five hues on, and each further line of one graph
//! seven, so neighbours never share a colour. The sidebar, the tooltip and
//! the System monitor all take theirs from [`of`].

use crate::config::{Theme, mix};

/// The palette slots of the six hues, in wheel order.
const HUES: [usize; 6] = [1, 3, 2, 6, 4, 5];
/// How many colours the wheel has.
pub(crate) const WHEEL: usize = HUES.len() * 2;
/// Hues from one item of a kind to the next: coprime with [`WHEEL`], so
/// twelve items in a row all differ, and far apart.
const ITEM_STEP: usize = 5;
/// Hues from one line of a graph to the next.
const LINE_STEP: usize = 7;

/// Where each kind starts on the wheel.
#[cfg(any(feature = "bedside", test))]
pub(crate) const SENSORS: usize = 0;
pub(crate) const DISKS: usize = 1;
#[cfg(any(feature = "bedside", test))]
pub(crate) const POWER: usize = 2;
#[cfg(any(feature = "bedside", test))]
pub(crate) const BATTERY: usize = 3;
pub(crate) const MEMORY: usize = 4;
#[cfg(any(feature = "bedside", test))]
pub(crate) const NETWORK: usize = 6;
pub(crate) const CPU: usize = 8;
pub(crate) const GPU: usize = 10;

/// The twelve colours, red first.
pub(crate) fn wheel(theme: &Theme) -> [u32; WHEEL] {
    let hue = |index: usize| theme.ink(theme.palette[HUES[index % HUES.len()]]);
    std::array::from_fn(|slot| {
        let index = slot / 2;
        if slot % 2 == 0 {
            hue(index)
        } else {
            mix(hue(index), hue(index + 1), 50)
        }
    })
}

/// Line `line` of item `item` of the kind starting at `base`.
pub(crate) fn of(theme: &Theme, base: usize, item: usize, line: usize) -> u32 {
    wheel(theme)[slot(base, item, line)]
}

/// Where on the wheel line `line` of item `item` of `base`'s kind is.
pub(crate) fn slot(base: usize, item: usize, line: usize) -> usize {
    (base + ITEM_STEP * (item % WHEEL) + LINE_STEP * (line % WHEEL)) % WHEEL
}
