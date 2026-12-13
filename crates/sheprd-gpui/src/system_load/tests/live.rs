//! Open load tooltips follow the newer readings a window publishes, and a
//! host read only from its bedside shows nothing until it has a sample.
use super::super::{LiveHint, Reading, SystemLoad, publish, render};
use crate::{
    system_load::{Memory, Sample},
    usage::Host,
};
use gpui::TestAppContext;

fn sample(cpu: f32) -> Sample {
    Sample {
        cpu: Some(cpu),
        memory: Some(Memory {
            used: 4 << 30,
            total: 16 << 30,
        }),
        ..Sample::default()
    }
}

/// The plain tooltip of a host without bedside says the newest reading
/// while it is open, not the one it opened on.
#[gpui::test]
fn an_open_plain_tooltip_follows_newer_samples(cx: &mut TestAppContext) {
    let host = Host::Ssh("live-tooltip-test".into());
    let mut load = SystemLoad::default();
    load.record(host.clone(), sample(12.));
    let window = cx.add_window(|_, _| gpui::Empty);
    let hint = window
        .update(cx, |_, window, cx| {
            publish(&load, cx);
            let theme = crate::config::Theme::default();
            let build = render::tooltip(&Reading::default(), &host, &theme);
            build(window, cx)
                .downcast::<LiveHint>()
                .expect("the plain tooltip")
        })
        .unwrap();
    // Without Fluent's isolation marks around the numbers.
    let text = |cx: &mut TestAppContext| {
        hint.read_with(cx, |hint, _| {
            hint.text().replace(['\u{2068}', '\u{2069}'], "")
        })
    };
    assert!(text(cx).contains("12%"), "{}", text(cx));
    load.record(host, sample(80.));
    cx.update(|cx| publish(&load, cx));
    cx.run_until_parked();
    assert!(text(cx).contains("80%"), "{}", text(cx));
}

/// A host read only from its bedside is not shown before its first sample,
/// so one without bedside shows nothing, as when it was not sampled; and it
/// is read only so while no window reads it otherwise.
#[test]
fn a_host_read_only_from_bedside_shows_once_it_has_a_sample() {
    // A host no other test samples, and that opens no connection.
    let host = Host::Wsl("bedside-only-test".into());
    let mut first = SystemLoad::default();
    first.poll_with(Vec::new(), vec![host.clone()], false);
    assert!(super::super::only(&host));
    assert!(first.get(&host).is_none(), "nothing before a sample");
    if let Some(monitor) = first.monitors.get_mut(&host) {
        monitor.reading = Reading::sampled([sample(30.)]);
    }
    assert_eq!(
        first
            .get(&host)
            .and_then(Reading::latest)
            .and_then(|sample| sample.cpu),
        Some(30.)
    );
    let mut second = SystemLoad::default();
    second.poll(vec![host.clone()], false);
    assert!(!super::super::only(&host), "another window reads it");
    drop(second);
    assert!(super::super::only(&host));
}
