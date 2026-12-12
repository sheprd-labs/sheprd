//! The rich tooltip's reading of a bedside host.
use super::*;
use crate::system_monitor::{summary::Summary, tip};

#[test]
fn the_box_at_a_glance() {
    let glance = glance(1_000 + 3 * 86_400 + 3_600, 42.);
    let summary = Summary::of(&glance);
    assert_eq!(summary.host.as_deref(), Some("box"));
    assert_eq!(summary.cpu_model.as_deref(), Some("Ryzen 5"));
    assert_eq!(summary.uptime, Some(3 * 86_400 + 3_600));
    assert_eq!(summary.cpu, Some(42.));
    assert_eq!(summary.cores, [10., 20., 30., 95.]);
    assert_eq!(summary.load, Some([1.5, 1.2, 0.9]));
    let memory = summary.memory.as_ref().unwrap();
    assert_eq!(
        (memory.used, memory.total, memory.available),
        (8_192., 16_384., Some(7_000.))
    );
    assert_eq!(memory.swap_total, Some(2_048.));
    let [card] = summary.cards.as_slice() else {
        panic!("{:?}", summary.cards);
    };
    assert_eq!(card.name, "RTX 3090");
    assert_eq!(
        (card.busy, card.temperature, card.power),
        (Some(45.), Some(64.), Some(210.))
    );
    let home = summary.home.as_ref().unwrap();
    assert_eq!(home.mount, "/");
    assert!((home.used_percent() - 40.).abs() < 0.01);
    assert_eq!(summary.filesystems.len(), 1, "the other filesystem");
    assert_eq!((summary.received, summary.sent), (Some(1_024.), Some(256.)));
    assert_eq!(summary.hottest, Some(("cpu".to_owned(), 71.)));
    assert_eq!(summary.fan, Some(1_200.));
    assert_eq!(
        (summary.power.cpu, summary.power.total),
        (Some(45.), Some(120.))
    );
    let battery = summary.battery.as_ref().unwrap();
    assert_eq!(
        (battery.charge, battery.plugged, battery.minutes),
        (80., Some(true), Some(95.))
    );
    assert_eq!(summary.counts.agents_working, Some(2));
}

#[test]
fn the_text_tooltip_has_every_part_the_host_reports() {
    let glance = glance(5_000, 42.);
    let text = crate::i18n::leak_tests::unmarked(&tip::summary_text("box", &glance));
    for part in [
        "box",
        "Ryzen 5",
        "42%",
        "RTX 3090",
        "71 °C",
        "2 working",
        "3 jobs running",
        "1 alert",
    ] {
        assert!(text.contains(part), "{part} in {text}");
    }
    // A host reporting little leaves the rest out.
    let lines = tip::lines(&Summary::default());
    assert_eq!(lines, tip::Lines::default());
}
