//! The Sensors panel's model against real `n` answers: a MacBook Pro's
//! (304 readings, SMC keys) and a Linux desktop's (hwmon, RAPL, NVIDIA),
//! grouped, ordered and summarised as bedside's sensors box does.
use crate::system_monitor::{
    elide,
    sensors::{self, Entry, Line, Shade},
};
use bedside_client::proto::sensors::{Group, Unit, Value};

const MAC: &[u8] = include_bytes!("fixtures/sensors-mac.txt");
const LINUX: &[u8] = include_bytes!("fixtures/sensors-linux.txt");

fn groups(entries: &[Entry]) -> Vec<(String, usize)> {
    let mut out: Vec<(String, usize)> = Vec::new();
    for entry in entries {
        match out.last_mut() {
            Some((group, count)) if group == entry.group.name() => *count += 1,
            _ => out.push((entry.group.name().to_owned(), 1)),
        }
    }
    out
}

#[test]
fn a_macs_readings_come_in_bedsides_group_order() {
    let entries = sensors::parse(MAC);
    assert_eq!(entries.len(), 304);
    let counts = groups(&entries);
    let expected = [
        ("cpu", 49),
        ("gpu", 4),
        ("soc", 11),
        ("memory", 6),
        ("drives", 3),
        ("battery", 13),
        ("fans", 2),
        ("power", 36),
        ("other", 108),
        ("voltage", 44),
        ("current", 28),
    ]
    .map(|(group, count)| (group.to_owned(), count));
    assert_eq!(counts, expected);
    // The battery's state is a text; its cycles carry their design top.
    let state = entries.iter().find(|entry| entry.label == "State").unwrap();
    assert_eq!((state.number(), state.text()), (None, Some("full")));
    let cycles = entries
        .iter()
        .find(|entry| entry.label == "Cycles")
        .unwrap();
    assert_eq!((cycles.number(), cycles.max), (Some(627.), Some(1000.)));
    assert_eq!(sensors::value_text(cycles), "627");
    let charge = entries
        .iter()
        .find(|entry| entry.label == "Full charge")
        .unwrap();
    assert_eq!(sensors::value_text(charge), "4676mAh");
}

#[test]
fn the_hottest_is_the_hottest_temperature_of_every_group() {
    let entries = sensors::parse(MAC);
    let (group, celsius) = sensors::hottest(&entries).unwrap();
    let top = entries
        .iter()
        .filter(|entry| entry.unit == Unit::Celsius)
        .filter_map(|entry| entry.number())
        .fold(f64::MIN, f64::max);
    assert_eq!(celsius, top);
    assert!(Group::ALL.iter().any(|known| known.name() == group));
    // Linux: the CPU's power rails do not count, only its temperatures.
    let linux = sensors::parse(LINUX);
    let layout = sensors::layout(&linux, 1, 4);
    let cpu = &layout.groups[0];
    assert_eq!((cpu.name.as_str(), cpu.count), ("cpu", 4));
    assert_eq!(cpu.max, Some(71.38));
}

/// The room bedside's box had on this Mac (85 × 15 characters: three
/// columns): a header per group, readings dealt to the groups in turn,
/// the largest first where some are hidden, `+N max X` on their header.
#[test]
fn a_full_box_deals_readings_to_every_group_in_turn() {
    let entries = sensors::parse(MAC);
    let layout = sensors::layout(&entries, 3, 15);
    let lines: usize = layout.columns.iter().map(Vec::len).sum();
    assert!(lines <= 45, "{lines} lines in 3 × 15");
    for group in &layout.groups {
        assert!(group.shown >= 1, "{} shows a reading", group.name);
    }
    // The CPU's readings shown are its hottest, hottest first.
    let cpu = &layout.groups[0];
    assert!(cpu.shown < cpu.count);
    let shown: Vec<f64> = layout.columns[0]
        .iter()
        .take_while(|line| !matches!(line, Line::Header { group, .. } if *group == 1))
        .filter_map(|line| match line {
            Line::Reading { entry } => entries[*entry].number(),
            _ => None,
        })
        .collect();
    assert_eq!(shown.len(), cpu.shown);
    assert!(shown.windows(2).all(|pair| pair[0] >= pair[1]), "{shown:?}");
    assert_eq!(shown[0], cpu.max.unwrap());
    let Line::Header { hidden, .. } = layout.columns[0][0] else {
        panic!("{:?}", layout.columns[0][0]);
    };
    assert_eq!(hidden, cpu.count - cpu.shown);
    let more = plain(sensors::more_text(cpu, hidden).unwrap());
    assert_eq!(more, format!("+{hidden} max {:.0}°C", cpu.max.unwrap()));
    // A group without temperatures says only how many are hidden.
    let power = layout
        .groups
        .iter()
        .find(|group| group.name == "power")
        .unwrap();
    assert!(!power.temperatures);
    assert_eq!(
        plain(sensors::more_text(power, power.count - power.shown).unwrap()),
        format!("+{}", power.count - power.shown)
    );
}

/// With room for every reading, they keep the daemon's order and no
/// header counts any hidden.
#[test]
fn readings_that_all_fit_keep_the_daemons_order() {
    let entries = sensors::parse(LINUX);
    let layout = sensors::layout(&entries, 2, 20);
    let shown: Vec<usize> = layout
        .columns
        .iter()
        .flatten()
        .filter_map(|line| match line {
            Line::Reading { entry } => Some(*entry),
            _ => None,
        })
        .collect();
    assert_eq!(shown, (0..entries.len()).collect::<Vec<_>>());
    assert!(
        layout
            .columns
            .iter()
            .flatten()
            .all(|line| !matches!(line, Line::Header { hidden, .. } if *hidden > 0))
    );
}

/// Less room than a header and a reading per group: one summary line per
/// group with its hottest (or, without temperatures, largest) reading.
#[test]
fn a_cramped_box_sums_each_group_up_on_one_line() {
    let entries = sensors::parse(MAC);
    let layout = sensors::layout(&entries, 2, 6);
    let lines: Vec<&Line> = layout.columns.iter().flatten().collect();
    assert_eq!(lines.len(), 11, "a line per group");
    let Line::Summary {
        group: 0,
        best: Some(best),
    } = lines[0]
    else {
        panic!("{:?}", lines[0]);
    };
    assert_eq!(entries[*best].number(), layout.groups[0].max);
}

/// A header that would end a column moves to the next one with its
/// readings.
#[test]
fn a_header_does_not_end_a_column() {
    let entries = sensors::parse(LINUX);
    let layout = sensors::layout(&entries, 2, 5);
    for column in &layout.columns {
        assert!(
            !matches!(column.last(), Some(Line::Header { .. })) || column.len() == 1,
            "{column:?}"
        );
    }
}

#[test]
fn readings_are_coloured_by_heat_or_share() {
    let mut entry = Entry::new(Group::Cpu, "CPU Tp0I", Unit::Celsius, Value::Number(100.));
    assert_eq!(sensors::shade(&entry), Shade::Heat(1.));
    assert_eq!(sensors::value_text(&entry), "100°C");
    entry.value = Value::Number(150.);
    assert_eq!(sensors::shade(&entry), Shade::Heat(1.), "capped");
    let fan = Entry::new(Group::Fans, "Fan 0", Unit::Rpm, Value::Number(2320.)).with_max(4640.);
    assert_eq!(sensors::shade(&fan), Shade::Share(0.5));
    assert_eq!(sensors::value_text(&fan), "2320rpm");
    let rail = Entry::new(Group::Power, "PSTR", Unit::Watts, Value::Number(32.8));
    assert_eq!(sensors::shade(&rail), Shade::Plain);
    assert_eq!(sensors::value_text(&rail), "32.8W");
    let missing = Entry::new(
        Group::Battery,
        "State",
        Unit::None,
        Value::Text(String::new()),
    );
    assert_eq!(sensors::shade(&missing), Shade::Missing);
}

#[test]
fn names_are_cut_in_the_middle_keeping_their_end() {
    assert_eq!(elide::middle("CPU Tp0I", 12), None);
    assert_eq!(
        elide::middle("/usr/local/bin/cargo", 12).as_deref(),
        Some("/us…in/cargo")
    );
    assert_eq!(elide::middle("abc", 1).as_deref(), Some("…"));
}

#[test]
fn sensor_panel_layout_cache_retains_entries_arc_identity() {
    let first: std::sync::Arc<[Entry]> = sensors::parse(LINUX).into();
    let cached = crate::system_monitor::sensor_panel::laid(&first, 2, 10);
    let hit = crate::system_monitor::sensor_panel::laid(&first, 2, 10);
    assert!(std::rc::Rc::ptr_eq(&cached, &hit));
    let second: std::sync::Arc<[Entry]> = sensors::parse(MAC).into();
    let miss = crate::system_monitor::sensor_panel::laid(&second, 2, 10);
    assert!(!std::rc::Rc::ptr_eq(&cached, &miss));
    assert_ne!(cached.groups.len(), miss.groups.len());
}

/// `text` without Fluent's invisible isolation marks.
fn plain(text: String) -> String {
    text.replace(['\u{2068}', '\u{2069}'], "")
}

/// Dumps the model for this machine's daemon, read-only, as text to diff
/// against bedside's own sensors box (`bedside --dump`): a line per box
/// line, `left|right`, columns one after another, for the box's room in
/// `SHEPRD_SENSORS_GRID` (`columns,lines`).
#[test]
#[ignore = "needs this machine's bedside daemon"]
fn bedside_live_sensors_dump() {
    use bedside_client::{Addr, Client};
    let grid = std::env::var("SHEPRD_SENSORS_GRID").unwrap_or_else(|_| "3,15".to_owned());
    let (columns, lines) = grid.split_once(',').unwrap();
    let (columns, lines): (usize, usize) = (columns.parse().unwrap(), lines.parse().unwrap());
    let mut client = Client::connect(&Addr::default_local()).unwrap();
    let entries = sensors::entries(client.sensors().unwrap());
    let layout = sensors::layout(&entries, columns, lines);
    let mut out = String::new();
    for (index, column) in layout.columns.iter().enumerate() {
        out.push_str(&format!("# column {index}\n"));
        for line in column {
            let (left, right) = match line {
                Line::Header { group, hidden } => {
                    let group = &layout.groups[*group];
                    (
                        group.name.clone(),
                        plain(sensors::more_text(group, *hidden).unwrap_or_default()),
                    )
                }
                Line::Reading { entry } => (
                    entries[*entry].label.clone(),
                    sensors::value_text(&entries[*entry]),
                ),
                Line::Summary { group, best } => {
                    let group = &layout.groups[*group];
                    (
                        format!("{} {}", group.name, group.count),
                        best.map(|best| sensors::value_text(&entries[best]))
                            .unwrap_or_default(),
                    )
                }
            };
            out.push_str(&format!("{left}|{right}\n"));
        }
    }
    for (group, count) in groups(&entries) {
        out.push_str(&format!("= {group} {count}\n"));
    }
    print!("{out}");
}
