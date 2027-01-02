//! The config file page on another computer's file.
use super::*;
use core::prelude::v1::test;

const BEFORE: &str = "theme = \"Nord\"\n";
const EDITED: &str = "# Mine\ntheme = \"Dracula\"\n";

/// The page open on `host`'s file, with edits in it.
fn edited(main: &Entity<SheprdWindow>, cx: &mut TestAppContext) -> WindowHandle<SettingsWindow> {
    let handle = open_linux(main, cx);
    handle
        .update(cx, |view, window, cx| {
            view.select_section(Section::ConfigFile, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |view, _, cx| {
            let input = view.config_input().unwrap();
            assert_eq!(input.read(cx).text(), BEFORE);
            input.update(cx, |input, cx| input.rewrite(EDITED, 0..0, cx));
        })
        .unwrap();
    cx.run_until_parked();
    handle
}

fn save(handle: WindowHandle<SettingsWindow>, cx: &mut TestAppContext) {
    handle
        .update(cx, |view, _, cx| view.save_config_file(cx))
        .unwrap();
    cx.run_until_parked();
}

/// The text on the page, and whether it is still to be saved.
fn shown(handle: WindowHandle<SettingsWindow>, cx: &mut TestAppContext) -> (String, bool) {
    handle
        .read_with(cx, |view, cx| {
            let text = view.config_input().unwrap().read(cx).text().to_owned();
            (text, view.config_file_edited(cx))
        })
        .unwrap()
}

#[gpui::test]
fn edits_a_host_did_not_get_stay_to_be_saved_again(cx: &mut TestAppContext) {
    let host = Fake::default();
    host.files().sheprd = Some(BEFORE.into());
    let main = main_window(&host, cx);
    let handle = edited(&main, cx);
    host.files().unreachable = true;
    save(handle, cx);
    assert_eq!(shown(handle, cx), (EDITED.into(), true));
    assert_eq!(host.sheprd(), BEFORE);
    // What was typed before the save can still be undone.
    handle
        .read_with(cx, |view, cx| {
            assert!(view.error.is_some());
            assert!(view.config_input().unwrap().read(cx).can_restore(false));
        })
        .unwrap();

    host.files().unreachable = false;
    save(handle, cx);
    assert_eq!(shown(handle, cx), (EDITED.into(), false));
    assert_eq!(host.sheprd(), EDITED);
}

#[gpui::test]
fn edits_stay_when_the_host_changed_the_file_first(cx: &mut TestAppContext) {
    let host = Fake::default();
    host.files().sheprd = Some(BEFORE.into());
    let main = main_window(&host, cx);
    let handle = edited(&main, cx);
    host.files().sheprd = Some("auto_pull = true\n".into());
    save(handle, cx);
    assert_eq!(shown(handle, cx), (EDITED.into(), true));
    // Not replaced before the person chose to.
    save(handle, cx);
    assert_eq!(host.sheprd(), "auto_pull = true\n");
}

#[gpui::test]
fn edits_saved_while_an_earlier_send_fails_stay(cx: &mut TestAppContext) {
    let host = Fake::default();
    host.files().sheprd = Some(BEFORE.into());
    let main = main_window(&host, cx);
    let handle = edited(&main, cx);
    handle
        .update(cx, |view, _, cx| {
            view.save_config_file(cx);
            assert!(view.saving);
            view.pushed(Err(Error::RemoteOutdated.into()), cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(shown(handle, cx), (EDITED.into(), true));
    assert_eq!(host.sheprd(), BEFORE);
}
