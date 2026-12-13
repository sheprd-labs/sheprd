//! A host's sensors as bedside's own sensors box shows them: every
//! reading of the daemon's `n` answer (temperatures, fans, power rails,
//! voltages, currents, the battery), grouped in bedside's order, flowing
//! down columns, with each group's hidden readings counted and, for
//! temperatures, the hottest named in its header.
//!
//! The readings are bedside's client's own; the layout is a port of the
//! btop view's `sensors_box` (src/tui/panels.rs) at a4d5c58, so the groups,
//! their order, which readings show and the `+N max X` summaries are the
//! same as in bedside's terminal UI for the same answer and room.
// i18n: migrated

use crate::i18n::fl;
use bedside_client::proto::{self, sensors::Unit};

/// Readings read from one answer at most, as bedside's TUI.
pub(crate) const MAX_SENSORS: usize = 1024;
/// Groups shown at most, as bedside's TUI.
const MAX_GROUPS: usize = 32;

/// One reading, as bedside's client reads it.
pub(crate) type Entry = proto::sensors::Reading;

fn is_temperature(entry: &Entry) -> bool {
    entry.unit == Unit::Celsius
}

/// An `N` answer's readings (at most [`MAX_SENSORS`] of them, read in the
/// daemon's order) in display order: by group, stable within one.
pub(crate) fn entries(mut sensors: proto::sensors::Sensors) -> Vec<Entry> {
    sensors.sort_by_group();
    sensors.readings
}

/// [`entries`] of a raw `N` payload: the fixtures' and the live dump's.
#[cfg(test)]
pub(crate) fn parse(payload: &[u8]) -> Vec<Entry> {
    proto::sensors::parse_at_most(payload, MAX_SENSORS)
        .map(entries)
        .unwrap_or_default()
}

/// One group's run of readings.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Group {
    pub name: String,
    pub first: usize,
    pub count: usize,
    pub shown: usize,
    /// The hottest of its temperatures.
    pub max: Option<f64>,
    /// It has temperatures: only they count for its hottest reading.
    pub temperatures: bool,
}

/// One line of a column.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Line {
    /// A group's name; `hidden` of its readings did not fit.
    Header { group: usize, hidden: usize },
    /// A reading, by its index in the entries.
    Reading { entry: usize },
    /// Too little room for a header and a reading per group: the group's
    /// name, its count and its hottest (or largest) reading.
    Summary { group: usize, best: Option<usize> },
}

/// The sensors laid out in columns.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Layout {
    pub groups: Vec<Group>,
    pub columns: Vec<Vec<Line>>,
}

/// `entries` laid out as bedside's sensors box lays them out in `columns`
/// of `height` lines: a header per group, then readings dealt to the
/// groups in turn until the room runs out; a group with hidden readings
/// shows its largest first. With less room than a header and a reading
/// per group, a summary line per group.
pub(crate) fn layout(entries: &[Entry], columns: usize, height: usize) -> Layout {
    let mut groups: Vec<Group> = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        if groups
            .last()
            .is_none_or(|group| group.name != entry.group.name())
        {
            if groups.len() == MAX_GROUPS {
                break;
            }
            groups.push(Group {
                name: entry.group.name().to_owned(),
                first: index,
                count: 0,
                shown: 0,
                max: None,
                temperatures: false,
            });
        }
        let Some(group) = groups.last_mut() else {
            break;
        };
        group.count += 1;
        if let Some(value) = entry.number()
            && is_temperature(entry)
        {
            group.temperatures = true;
            group.max = Some(group.max.map_or(value, |max| max.max(value)));
        }
    }
    let columns = columns.clamp(1, 6);
    let mut out = vec![Vec::new(); columns];
    if height == 0 {
        return Layout {
            groups,
            columns: out,
        };
    }
    let budget = columns * height;
    if budget < 2 * groups.len() {
        for (index, group) in groups.iter().enumerate() {
            let column = index / height;
            let Some(lines) = out.get_mut(column) else {
                break;
            };
            let mut best: Option<usize> = None;
            for at in group.first..group.first + group.count {
                let Some(value) = entries[at].number() else {
                    continue;
                };
                if group.temperatures && !is_temperature(&entries[at]) {
                    continue;
                }
                if best.is_none_or(|best| entries[best].number().is_none_or(|top| value > top)) {
                    best = Some(at);
                }
            }
            lines.push(Line::Summary { group: index, best });
        }
        return Layout {
            groups,
            columns: out,
        };
    }
    let mut left = budget.saturating_sub(groups.len());
    let mut progress = true;
    while left > 0 && progress {
        progress = false;
        for group in &mut groups {
            if left == 0 {
                break;
            }
            if group.shown < group.count {
                group.shown += 1;
                left -= 1;
                progress = true;
            }
        }
    }
    let (mut column, mut y) = (0, 0);
    'groups: for (index, group) in groups.iter().enumerate() {
        if column >= columns {
            break;
        }
        // A group whose header alone would end a column starts the next.
        if y + 1 >= height && group.shown > 0 && y > 0 {
            column += 1;
            y = 0;
            if column >= columns {
                break;
            }
        }
        out[column].push(Line::Header {
            group: index,
            hidden: group.count - group.shown,
        });
        y += 1;
        let mut order: Vec<usize> = (group.first..group.first + group.count).collect();
        if group.shown < group.count {
            // Largest first, stable, a reading without a value last.
            order.sort_by(|&a, &b| {
                let (first, second) = (
                    entries[a].number().unwrap_or(-1e9),
                    entries[b].number().unwrap_or(-1e9),
                );
                second
                    .partial_cmp(&first)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
        for &entry in order.iter().take(group.shown) {
            if y >= height {
                column += 1;
                y = 0;
                if column >= columns {
                    break 'groups;
                }
            }
            out[column].push(Line::Reading { entry });
            y += 1;
        }
    }
    Layout {
        groups,
        columns: out,
    }
}

/// The hottest temperature of all and its group, for the panel's title.
pub(crate) fn hottest(entries: &[Entry]) -> Option<(&str, f64)> {
    entries
        .iter()
        .filter(|entry| is_temperature(entry))
        .filter_map(|entry| entry.number().map(|value| (entry.group.name(), value)))
        .fold(
            None,
            |best: Option<(&str, f64)>, (group, value)| match best {
                Some((_, top)) if top >= value => best,
                _ => Some((group, value)),
            },
        )
}

/// A reading as bedside writes it: `79°C`, `2319rpm`, `12.74V`, `1h05m`.
pub(crate) fn value_text(entry: &Entry) -> String {
    let Some(value) = entry.number() else {
        return match entry.text() {
            Some(text) if !text.is_empty() => text.to_owned(),
            _ => "-".to_owned(), // i18n: data
        };
    };
    match entry.unit.name() {
        "C" => format!("{value:.0}°C"),                     // i18n: data
        "rpm" => format!("{value:.0}rpm"),                  // i18n: data
        "V" => format!("{value:.2}V"),                      // i18n: data
        "A" => format!("{value:.2}A"),                      // i18n: data
        "W" if value.abs() < 10. => format!("{value:.2}W"), // i18n: data
        "W" => format!("{value:.1}W"),                      // i18n: data
        "%" => format!("{value:.0}%"),                      // i18n: data
        "min" => {
            let minutes = value.max(0.) as u64;
            format!("{}h{:02}m", minutes / 60, minutes % 60)
        }
        "mAh" => format!("{value:.0}mAh"), // i18n: data
        "Wh" => format!("{value:.1}Wh"),   // i18n: data
        _ => format!("{value:.0}"),
    }
}

/// How a reading is coloured, as bedside's: a temperature by where it
/// lies on 0–100 °C, a reading with a top by its share of it, else plain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Shade {
    Plain,
    Missing,
    /// 0 cool to 1 at 100 °C or more.
    Heat(f32),
    /// 0 empty to 1 full.
    Share(f32),
}

pub(crate) fn shade(entry: &Entry) -> Shade {
    let Some(value) = entry.number() else {
        return Shade::Missing;
    };
    if is_temperature(entry) {
        return Shade::Heat((value / 100.).clamp(0., 1.) as f32);
    }
    match entry.max {
        Some(max) if max > 0. => Shade::Share((value / max).clamp(0., 1.) as f32),
        _ => Shade::Plain,
    }
}

/// A group header's right side, as bedside writes it: `+43 max 100°C` for
/// a temperature group with hidden readings, `+30` for another.
pub(crate) fn more_text(group: &Group, hidden: usize) -> Option<String> {
    if hidden == 0 {
        return None;
    }
    Some(match group.max {
        Some(max) if group.temperatures => fl!(
            "system-monitor-sensors-more-max",
            hidden = hidden,
            max = format!("{max:.0}°C") // i18n: data
        ),
        _ => fl!("system-monitor-sensors-more", hidden = hidden),
    })
}

/// A group's name: bedside's groups in the locale's words, another as the
/// daemon names it.
pub(crate) fn group_name(name: &str) -> String {
    match name {
        "cpu" => fl!("system-monitor-sensor-group-cpu"),
        "gpu" => fl!("system-monitor-sensor-group-gpu"),
        "soc" => fl!("system-monitor-sensor-group-soc"),
        "memory" => fl!("system-monitor-sensor-group-memory"),
        "drives" => fl!("system-monitor-sensor-group-drives"),
        "battery" => fl!("system-monitor-sensor-group-battery"),
        "fans" => fl!("system-monitor-sensor-group-fans"),
        "board" => fl!("system-monitor-sensor-group-board"),
        "power" => fl!("system-monitor-sensor-group-power"),
        "other" => fl!("system-monitor-sensor-group-other"),
        "voltage" => fl!("system-monitor-sensor-group-voltage"),
        "current" => fl!("system-monitor-sensor-group-current"),
        other => other.to_owned(),
    }
}
