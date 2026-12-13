//! Graph colours: every kind starts on its own hue, and neighbouring
//! items of a kind, and the lines of one graph, never share a colour.
use super::super::hues::{
    self, BATTERY, CPU, DISKS, GPU, MEMORY, NETWORK, POWER, SENSORS, WHEEL, slot,
};
use std::collections::HashSet;

const KINDS: [usize; 8] = [CPU, MEMORY, GPU, DISKS, NETWORK, SENSORS, POWER, BATTERY];

#[test]
fn each_kind_starts_on_its_own_hue() {
    let starts: HashSet<usize> = KINDS.iter().map(|base| slot(*base, 0, 0)).collect();
    assert_eq!(starts.len(), KINDS.len());
}

#[test]
fn a_kinds_items_in_a_row_and_a_graphs_lines_all_differ() {
    for base in KINDS {
        let items: HashSet<usize> = (0..WHEEL).map(|item| slot(base, item, 0)).collect();
        assert_eq!(items.len(), WHEEL, "items of {base}");
        let lines: HashSet<usize> = (0..WHEEL).map(|line| slot(base, 0, line)).collect();
        assert_eq!(lines.len(), WHEEL, "lines of {base}");
    }
}

#[test]
fn the_default_themes_wheel_has_twelve_colours() {
    let theme = crate::config::Theme::default();
    let colours: HashSet<u32> = hues::wheel(&theme).into_iter().collect();
    assert_eq!(colours.len(), WHEEL);
}
