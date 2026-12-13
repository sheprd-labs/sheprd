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

/// At wide, medium and narrow widths, in the pseudo-locale's longer
/// words: no text is cut at its end, and the only texts cut at all are
/// names and commands, cut in the middle (each with its whole text as a
/// tooltip, as [`crate::system_monitor::elide::mono`] makes them).
#[cfg(feature = "bedside")]
#[test]
fn nothing_is_cut_but_names_in_the_middle_at_any_width() {
    use crate::system_monitor::{elide, feed::Update, sensors};
    let _serial = super::SERIAL
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    under_en_xa("System monitor cuts", |cx, recorder| {
        let (view, cx) = window(cx, true);
        click(cx, "system-load");
        cx.update(|_, cx| view.update(cx, |view, cx| view.poll_system_monitor(cx)));
        let entries: std::sync::Arc<[sensors::Entry]> =
            sensors::parse(include_bytes!("fixtures/sensors-mac.txt")).into();
        let command = "/Users/someone/.cargo/bin/cargo test --workspace --all-features -- --include-ignored --test-threads 1";
        let mut row = format!("42\tme\t12.5\t1048576\t-\t-\t-\t-\t-\tcargo\t{command}");
        row.push_str(&"\t-".repeat(14));
        let processes = bedside_client::proto::procs::parse(
            format!("sort=cpu\nkeys=cpu,mem\n\n{row}\n").as_bytes(),
        )
        .unwrap();
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                for page in view.system_monitor.pages.values_mut() {
                    page.data.apply(Update::Sensors(entries.clone()));
                    page.data.apply(Update::Processes(processes.clone()));
                }
                cx.notify();
            })
        });
        let mut allowed: Vec<String> = entries.iter().map(|entry| entry.label.clone()).collect();
        allowed.push(command.to_owned());
        for (width, height) in [(1700., 1000.), (1100., 900.), (640., 1000.)] {
            elide::CUT.with(|cut| cut.borrow_mut().clear());
            recorder.baseline();
            cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(height)));
            draw(cx);
            draw(cx);
            let shown = recorder.take();
            let ends_cut: Vec<&String> = shown
                .iter()
                .filter(|line| line.trim_end().ends_with('…'))
                .collect();
            assert!(
                ends_cut.is_empty(),
                "{width}: cut at their end: {ends_cut:?}"
            );
            let cut: Vec<String> = elide::CUT.with(|cut| cut.borrow().clone());
            for whole in &cut {
                assert!(allowed.contains(whole), "{width}: {whole:?} is not a name");
            }
            let middles: Vec<&String> = shown.iter().filter(|line| line.contains('…')).collect();
            assert!(
                middles.len() <= cut.len(),
                "{width}: {middles:?} cut, {cut:?} by elide"
            );
        }
    });
}
