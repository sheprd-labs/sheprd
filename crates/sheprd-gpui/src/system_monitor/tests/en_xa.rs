//! The `en-XA` leak test for the System monitor: a host without bedside,
//! and a bedside host's sections and tooltip.
use super::page::{click, draw, window};
use crate::i18n::leak_tests::{assert_translated, uncut, under_en_xa};

#[test]
fn the_system_monitor_shows_only_messages_and_its_hosts_names() {
    let _serial = super::SERIAL
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    under_en_xa("System monitor en-XA leak", |cx, recorder| {
        let (view, cx) = window(cx, cfg!(feature = "bedside"));
        recorder.baseline();
        click(cx, "system-load");
        cx.update(|_, cx| view.update(cx, |view, cx| view.poll_system_monitor(cx)));
        draw(cx);
        // The host's own names: its device, card, disk, interface, mount
        // points, sensors, fan and power series, as bedside names them.
        let mut data: Vec<String> = view.read_with(cx, |view, _| {
            view.endpoints
                .iter()
                .map(|device| device.label.clone())
                .collect()
        });
        data.extend(
            [
                "box", "Ryzen 5", "RTX 3090", "nvme0n1", "eth0", "/", "/data", "cpu", "nvme0",
                "CPU fan", "p.wall", "p.pkg", "bedside",
            ]
            .map(str::to_owned),
        );
        assert_translated("System monitor", &uncut(recorder.take()), &data);
    });
}
