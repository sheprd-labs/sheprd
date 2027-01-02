#![allow(clippy::unwrap_used)]
use super::*;
use crate::{config::elsewhere::Files, settings_window::tests::skill_fixture};
use core::prelude::v1::test;
use std::{fs, path::PathBuf};

/// Runs `work` with settings files of its own. Everything in a GPUI test runs
/// on this thread, background work too, so none of it sees the real ones.
fn sandboxed(text: &str, work: impl FnOnce(PathBuf)) {
    let temp = tempfile::tempdir().unwrap();
    let files = Files {
        sheprd: temp.path().join("config-gpui.toml"),
        herdr: temp.path().join("herdr.toml"),
    };
    let local = temp.path().join("config-gpui.local.toml");
    fs::write(&local, text).unwrap();
    files.with(|| work(local));
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| crate::sidebar::layout_tests::full_draw(window, cx).clear(cx));
    cx.run_until_parked();
}

fn opened(cx: &mut TestAppContext) -> (Entity<SettingsWindow>, &mut VisualTestContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(960.), px(700.)));
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.select_section(Section::ConfigFile, window, cx)
        })
    });
    settle(cx);
    (view, cx)
}

/// Lets a pause in typing pass, and what it starts finish.
fn settle(cx: &mut VisualTestContext) {
    draw(cx);
    cx.executor().advance_clock(CHECK_DELAY * 2);
    draw(cx);
    draw(cx);
}

fn write(view: &Entity<SettingsWindow>, text: &str, cx: &mut VisualTestContext) {
    view.update(cx, |view, cx| {
        let input = view.config_file.fields.as_ref().unwrap().text.clone();
        input.update(cx, |input, cx| input.rewrite(text, 0..0, cx));
    });
    settle(cx);
}

fn text(view: &Entity<SettingsWindow>, cx: &VisualTestContext) -> String {
    view.read_with(cx, |view, cx| {
        let fields = view.config_file.fields.as_ref().unwrap();
        fields.text.read(cx).text().to_owned()
    })
}

fn click(id: &'static str, cx: &mut VisualTestContext) {
    let at = cx.debug_bounds(id).unwrap_or_else(|| panic!("no {id}"));
    cx.simulate_click(at.center(), Default::default());
    settle(cx);
}

#[gpui::test]
fn a_problem_is_under_its_line_and_fixed_from_there(cx: &mut TestAppContext) {
    sandboxed("theme = \"Nord\"\n", |local| {
        let (view, cx) = opened(cx);
        assert_eq!(text(&view, cx), "theme = \"Nord\"\n");
        assert!(cx.debug_bounds("config-file-problem-0").is_none());

        write(
            &view,
            "theme = \"Nord\"\n\n[terminal]\nsize = \"16\"\nfamly = \"Menlo\"\n",
            cx,
        );
        let first = cx.debug_bounds("config-file-problem-0").unwrap();
        let second = cx.debug_bounds("config-file-problem-1").unwrap();
        assert!(first.bottom() < second.top(), "{first:?} {second:?}");
        view.read_with(cx, |view, cx| {
            assert!(!view.can_save_config(cx));
            assert_eq!(view.footer_text(), "Unsaved changes");
        });
        // Save does nothing while the file would not load.
        click("config-file-save", cx);
        assert_eq!(fs::read_to_string(&local).unwrap(), "theme = \"Nord\"\n");

        click("config-file-fix-0", cx);
        assert!(text(&view, cx).contains("size = 16\n"));
        // The warning is left, which does not keep the file from being saved.
        assert!(cx.debug_bounds("config-file-problem-0").is_some());
        click("config-file-save", cx);
        assert!(fs::read_to_string(&local).unwrap().contains("size = 16\n"));
        view.read_with(cx, |view, cx| {
            assert!(!view.config_file_edited(cx));
            assert_eq!(view.config.terminal.size, 16.);
        });
    });
}

#[gpui::test]
fn a_change_made_elsewhere_is_never_overwritten_unasked(cx: &mut TestAppContext) {
    sandboxed("theme = \"Nord\"\n", |local| {
        let (view, cx) = opened(cx);
        // With nothing edited, the page follows the file.
        fs::write(&local, "theme = \"Gruvbox\"\n").unwrap();
        view.update(cx, |view, cx| view.refresh_config_file(cx));
        settle(cx);
        assert_eq!(text(&view, cx), "theme = \"Gruvbox\"\n");

        write(&view, "theme = \"Dracula\"\n", cx);
        fs::write(&local, "theme = \"Nord\"\n").unwrap();
        // The page has not heard of it when Save is pressed.
        click("config-file-save", cx);
        assert_eq!(fs::read_to_string(&local).unwrap(), "theme = \"Nord\"\n");
        assert!(cx.debug_bounds("config-file-elsewhere").is_some());
        assert_eq!(text(&view, cx), "theme = \"Dracula\"\n");
        view.read_with(cx, |view, cx| assert!(!view.can_save_config(cx)));

        click("config-file-elsewhere-keep", cx);
        assert!(cx.debug_bounds("config-file-elsewhere").is_none());
        click("config-file-save", cx);
        assert_eq!(fs::read_to_string(&local).unwrap(), "theme = \"Dracula\"\n");
    });
}

#[gpui::test]
fn edits_are_there_when_the_window_opens_again(cx: &mut TestAppContext) {
    sandboxed("theme = \"Nord\"\n", |_| {
        {
            let (view, cx) = opened(cx);
            write(&view, "theme = \"Dracula\"\n", cx);
        }
        let (view, cx) = opened(cx);
        assert_eq!(text(&view, cx), "theme = \"Dracula\"\n");
        click("config-file-undo", cx);
        assert_eq!(text(&view, cx), "theme = \"Nord\"\n");
        view.read_with(cx, |view, cx| assert!(!view.config_file_edited(cx)));
        cx.update(|_, cx| assert!(cx.global::<Drafts>().0.is_empty()));
    });
}

#[gpui::test]
fn a_password_stays_hidden_also_in_what_is_wrong_with_it(cx: &mut TestAppContext) {
    sandboxed("", |_| {
        let (view, cx) = opened(cx);
        write(&view, "[code]\nurl = [\"hunter2\"]\n", cx);
        view.read_with(cx, |view, _| {
            let problems = &view.config_file.problems;
            assert_eq!(problems.len(), 1, "{problems:?}");
            assert!(view.config_secret(&problems[0].range));
        });
        assert!(cx.debug_bounds("config-file-secrets").is_some());
    });
}

#[gpui::test]
fn the_setting_at_the_caret_goes_back_to_its_default(cx: &mut TestAppContext) {
    sandboxed("theme = \"Nord\"\n\n[terminal]\nsize = 16\n", |_| {
        let (view, cx) = opened(cx);
        view.update(cx, |view, cx| {
            let find = view.config_file.fields.as_ref().unwrap().find.clone();
            find.update(cx, |input, cx| input.set_text_at("SIZE", 4, cx));
        });
        settle(cx);
        view.read_with(cx, |view, cx| {
            assert_eq!(view.config_file.found, Some(Some(3)));
            assert_eq!(view.config_setting(cx), Some("terminal.size"));
        });
        click("config-file-use-default", cx);
        assert!(!text(&view, cx).contains("size"));
    });
}

#[test]
fn what_was_found_follows_its_text() {
    let edit = edited("a = 1\nb = 2\n", "a = 100\nb = 2\n");
    assert_eq!(moved(&(6..7), &edit), Some(8..9));
    assert_eq!(moved(&(0..1), &edit), Some(0..1));
    assert_eq!(moved(&(0..6), &edit), None);
    assert_eq!(edited("aa", "aaa"), (2..2, 1));
    assert_eq!(edited("same", "same"), (4..4, 0));
}
