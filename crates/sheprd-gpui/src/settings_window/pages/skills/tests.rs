#![allow(clippy::unwrap_used)]

use crate::settings_window::{
    Section, SettingsWindow,
    pages::skills::{
        Computer, Inventory, Page, Pair, Status,
        sync::{Skill, Source},
    },
    tests::skill_fixture,
};
use gpui::{TestAppContext, VisualTestContext, px, size};

fn host(target: Option<&str>, names: &[String]) -> Computer {
    let skills = names
        .iter()
        .map(|name| {
            (
                name.clone(),
                Skill {
                    digest: Some("a".repeat(64)),
                    paths: vec!["SKILL.md".into()],
                    managed: false,
                    partial: false,
                },
            )
        })
        .collect();
    Computer {
        label: target.unwrap_or("Here").to_owned(),
        target: target.map(String::from),
        scan: Some(Ok(Inventory {
            system: "Darwin".into(), // i18n: data
            arch: "arm64".into(),
            missing: vec![],
            skills,
        })),
    }
}

fn add_sheprd_skills(computer: &mut Computer) {
    let inventory = computer.scan.as_mut().unwrap().as_mut().unwrap();
    for name in crate::agent_skill::NAMES {
        inventory.skills.insert(
            name.into(),
            Skill {
                digest: None,
                paths: vec![],
                managed: true,
                partial: false,
            },
        );
    }
}

fn catalog() -> Page {
    let names: Vec<_> = (0..100).map(|i| format!("feature-{i:02}")).collect();
    let local = host(None, &names);
    let remote = host(Some("studio"), &names[..98]);
    Page {
        hosts: vec![local, remote],
        skill: names[0].clone(),
        names: names.into_iter().collect(),
        ..Page::default()
    }
}

#[test]
fn review_selects_only_missing_and_never_writes_local_or_offline_hosts() {
    let mut page = catalog();
    let remote = page.hosts[1].scan.as_mut().unwrap().as_mut().unwrap();
    remote.skills.get_mut("feature-00").unwrap().digest = Some("b".repeat(64));
    remote.skills.get_mut("feature-01").unwrap().digest = None;
    let change = |host, name: &str| {
        page.change(&Pair {
            host,
            name: name.into(),
        })
    };
    assert!(change(0, "feature-00").is_none());
    let different = change(1, "feature-00").unwrap();
    assert!(!different.selected);
    assert_eq!(
        different.source,
        Source::Copy {
            digest: "a".repeat(64),
            before: Some("b".repeat(64)),
        }
    );
    assert_eq!(different.target.as_deref(), Some("studio"));
    assert!(change(1, "feature-01").is_none());
    assert!(change(1, "feature-02").is_none());
    assert!(change(1, "feature-99").unwrap().selected);
    page.hosts[1].scan = None;
    assert_eq!(page.status(1, "feature-99"), Status::Unavailable);
    assert!(
        page.change(&Pair {
            host: 1,
            name: "feature-99".into()
        })
        .is_none()
    );
}

#[test]
fn sheprds_own_skills_are_listed_everywhere_and_install_where_missing() {
    let name = "herdr-gpui-browser";
    let pair = |host| Pair {
        host,
        name: name.into(),
    };
    let mut local = host(None, &[]);
    add_sheprd_skills(&mut local);
    let mut page = Page {
        hosts: vec![local, host(Some("studio"), &[])],
        names: crate::agent_skill::NAMES.map(String::from).into(),
        ..Page::default()
    };
    page.summarize();
    assert_eq!(page.host_issues, [0, crate::agent_skill::NAMES.len()]);
    assert_eq!(page.status(0, name), Status::Ready);
    assert_eq!(page.status(1, name), Status::Missing);
    let change = page.change(&pair(1)).unwrap();
    assert!(change.selected && change.source == Source::Sheprd);

    // One agent there lacks it though the shared copy is present.
    add_sheprd_skills(&mut page.hosts[1]);
    assert_eq!(page.status(1, name), Status::Ready);
    let studio = page.hosts[1].scan.as_mut().unwrap().as_mut().unwrap();
    studio.skills.get_mut(name).unwrap().partial = true;
    assert_eq!(page.status(1, name), Status::Missing);
    assert!(page.change(&pair(1)).is_some());

    // Gone from this computer, it is still listed and installs here too.
    page.hosts[0] = host(None, &[]);
    assert!(page.relevant(0, name));
    let change = page.change(&pair(0)).unwrap();
    assert!(change.target.is_none() && change.source == Source::Sheprd);

    // One the person wrote on the host is theirs.
    page.hosts[1] = host(Some("studio"), &[name.into()]);
    assert_eq!(page.status(1, name), Status::Blocked);
    assert!(page.change(&pair(1)).is_none());

    // One they wrote here copies like any other skill.
    page.hosts[0] = host(None, &[name.into()]);
    page.hosts[1] = host(Some("studio"), &[]);
    assert!(matches!(
        page.change(&pair(1)).unwrap().source,
        Source::Copy { .. }
    ));
}

#[test]
fn setup_is_separate_from_installed_files() {
    let name = "bloodshot-short";
    let names = [name.to_owned()];
    let mut page = Page {
        hosts: vec![host(None, &names), host(Some("studio"), &names)],
        ..Page::default()
    };
    assert_eq!(page.status(1, name), Status::Ready);
    page.hosts[1]
        .scan
        .as_mut()
        .unwrap()
        .as_mut()
        .unwrap()
        .missing
        .push("ffmpeg".into());
    assert_eq!(page.status(1, name), Status::Setup);
    assert!(
        page.change(&Pair {
            host: 1,
            name: name.into()
        })
        .is_none()
    );
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| crate::sidebar::layout_tests::full_draw(window, cx).clear(cx));
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let point = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("missing {id}"))
        .center();
    cx.simulate_click(point, Default::default());
    cx.run_until_parked();
    draw(cx);
}

#[gpui::test]
fn a_hundred_skills_support_filter_pivot_and_review_without_writing(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    view.update(cx, |view: &mut SettingsWindow, cx| {
        view.section = Section::Skills;
        view.skills = catalog();
        view.skills.summarize();
        view.init_skill_search(cx);
        cx.notify();
    });
    cx.simulate_resize(size(px(1100.), px(740.)));
    draw(cx);
    view.read_with(cx, |view, cx| {
        let bounds = cx
            .global::<crate::settings_window::search::RowBounds>()
            .0
            .get("skills-library")
            .unwrap();
        assert!(view.body_scroll.bounds().contains(&bounds.center()));
        assert!(view.skills.jobs.is_empty());
    });
    click(cx, "skills-by-host");
    click(cx, "skills-item-1");
    view.read_with(cx, |v, _| {
        assert!(v.skills.by_host && v.skills.attention);
        assert_eq!(v.skills.host, 1);
        assert_eq!(v.skills.pairs().len(), v.skills.names.len());
    });
    assert!(cx.debug_bounds("skills-pair-2").is_none());
    click(cx, "skills-sync");
    click(cx, "skills-select-0");
    view.read_with(cx, |v, _| {
        assert_eq!(v.skills.review.iter().filter(|c| c.selected).count(), 1)
    });
    click(cx, "skills-cancel");
    let field = view.read_with(cx, |v, _| v.skills.search.as_ref().unwrap().right.clone());
    field.update(cx, |input, cx| input.set_text_at("feature-22", 10, cx));
    cx.run_until_parked();
    draw(cx);
    click(cx, "skills-pair-0");
    click(cx, "skills-cross");
    view.read_with(cx, |v, _| {
        assert!(!v.skills.by_host);
        assert_eq!(v.skills.skill, "feature-22");
        assert!(v.skills.review.is_empty());
    });
}

#[gpui::test]
fn outstanding_jobs_cancel_on_deadline_and_page_drop(cx: &mut TestAppContext) {
    use std::{sync::atomic::Ordering, time::Duration};
    let (view, cx) = cx.add_window_view(skill_fixture);
    let flag = view.update(cx, |view, cx| view.start_skill_job(0, cx));
    cx.run_until_parked();
    assert!(!flag.load(Ordering::Acquire));
    cx.cx.executor().advance_clock(Duration::from_secs(60));
    cx.run_until_parked();
    assert!(flag.load(Ordering::Acquire));
    let flag = view.update(cx, |view, cx| view.start_skill_job(1, cx));
    view.update(cx, |view, _| view.skills = Page::default());
    assert!(flag.load(Ordering::Acquire));
}

#[gpui::test]
fn pending_pause_excludes_duplicate_sessions_before_catalog_update(cx: &mut TestAppContext) {
    use sheprd_client::ConnectTarget;
    let (source, cx) = cx.add_window_view(crate::sidebar::layout_tests::fixture_window);
    source.update(cx, |source, cx| {
        let id = "ssh:0123456789abcdef0123456789abcdef";
        source.endpoints[0].connection.target = ConnectTarget::Local;
        for session in ["one", "two"] {
            source.endpoints.push(crate::endpoint::Endpoint::new(
                id.into(),
                "studio".into(),
                ConnectTarget::Ssh {
                    target: "studio".into(),
                    session: session.into(),
                },
                true,
            ));
        }
        let available = |source: &crate::SheprdWindow| {
            source
                .endpoints
                .iter()
                .filter(|endpoint| {
                    crate::settings_window::pages::skills::available_target(source, endpoint)
                        == Some("studio")
                })
                .count()
        };
        assert_eq!(available(source), 2);
        assert!(source.set_device_paused(id, true, cx).is_some());
        assert_eq!(available(source), 0);
        assert!(source.set_device_paused(id, false, cx).is_some());
        assert_eq!(available(source), 2);
    });
}

#[gpui::test]
fn a_slow_first_scan_does_not_block_later_hosts(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    view.update(cx, |view, cx| {
        let page = &mut view.skills;
        page.hosts = (0..5)
            .map(|i| Computer {
                label: i.to_string(),
                target: (i > 0).then(|| i.to_string()),
                scan: None,
            })
            .collect();
        page.progress = Some((0, 5));
        for i in 0..4 {
            view.start_skill_job(i, cx);
        }
        let scan = || {
            let mut computer = host(None, &["docs".into()]);
            add_sheprd_skills(&mut computer);
            computer.scan.unwrap()
        };
        assert_eq!(view.skills.finish_scan(3, scan()), Some(4));
        assert!(view.skills.hosts[0].scan.is_none());
        assert!(view.skills.hosts[3].inventory().is_some());
        view.start_skill_job(4, cx);
        for index in [4, 2, 1, 0] {
            assert_eq!(view.skills.finish_scan(index, scan()), None);
        }
        assert!(view.skills.jobs.is_empty());
        assert!(view.skills.progress.is_none());
        assert_eq!(view.skills.counts["docs"].installed, 5);
        assert_eq!(view.skills.host_issues, vec![0; 5]);
    });
}

#[gpui::test]
fn skills_search_fields_follow_appearance_updates(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    view.update(cx, |view, cx| view.init_skill_search(cx));
    cx.run_until_parked();
    let updated = crate::config::Theme::builtin("Catppuccin Latte").unwrap(); // i18n: data
    view.update(cx, |view: &mut SettingsWindow, cx| {
        assert_ne!(view.theme, updated);
        view.theme = updated.clone();
        view.refresh_control_appearance(cx);
    });
    view.read_with(cx, |view, cx| {
        let search = view.skills.search.as_ref().unwrap();
        assert_eq!(search.left.read(cx).theme(), &updated);
        assert_eq!(search.right.read(cx).theme(), &updated);
    });
}

#[test]
fn local_read_returns_promptly_when_cancelled_even_if_blocked() {
    use crate::settings_window::pages::skills::sync::{self, Error};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    };

    let cancelled = Arc::new(AtomicBool::new(false));
    let (started_tx, started_rx) = mpsc::sync_channel::<()>(1);
    let (release_tx, release_rx) = mpsc::sync_channel::<()>(1);
    let cancel_handle = cancelled.clone();
    let trigger = std::thread::spawn(move || {
        started_rx.recv().unwrap();
        cancel_handle.store(true, Ordering::Release);
    });
    let result = sync::run_local_cancellable(cancelled, move |_| {
        let _ = started_tx.send(());
        let _ = release_rx.recv();
        Ok(())
    });
    let _ = release_tx.send(());
    trigger.join().unwrap();
    assert!(matches!(
        result,
        Err(Error::Local(
            sheprd_remote_control::skills::Error::Cancelled
        ))
    ));
}

#[test]
fn abandoned_local_worker_counts_against_concurrency_bound() {
    use crate::settings_window::pages::skills::sync::{self, Error};
    use std::{
        sync::{
            Arc,
            atomic::{AtomicBool, AtomicUsize, Ordering},
            mpsc,
        },
        time::{Duration, Instant},
    };

    static GATE: AtomicUsize = AtomicUsize::new(0);

    let cancelled = Arc::new(AtomicBool::new(false));
    let (started_tx, started_rx) = mpsc::sync_channel::<()>(1);
    let (release_tx, release_rx) = mpsc::sync_channel::<()>(1);
    let cancel_handle = cancelled.clone();
    let trigger = std::thread::spawn(move || {
        started_rx.recv().unwrap();
        cancel_handle.store(true, Ordering::Release);
    });
    let first = sync::run_local_cancellable_in(&GATE, 1, cancelled, move |_| {
        let _ = started_tx.send(());
        let _ = release_rx.recv();
        Ok(())
    });
    trigger.join().unwrap();
    assert!(matches!(
        first,
        Err(Error::Local(
            sheprd_remote_control::skills::Error::Cancelled
        ))
    ));

    // While the abandoned worker is still blocked, a retry refuses to spawn another thread.
    let retry: Result<(), _> =
        sync::run_local_cancellable_in(&GATE, 1, Arc::new(AtomicBool::new(false)), |_| {
            panic!("retry should not run while worker slot is occupied");
        });
    assert!(matches!(retry, Err(Error::LocalBusy)));

    // Once the stuck worker unwinds, its slot is released and a new read succeeds.
    let _ = release_tx.send(());
    let deadline = Instant::now() + Duration::from_secs(2);
    while GATE.load(Ordering::Acquire) != 0 {
        assert!(Instant::now() < deadline, "worker slot did not release");
        std::thread::sleep(Duration::from_millis(5));
    }
    let after =
        sync::run_local_cancellable_in(&GATE, 1, Arc::new(AtomicBool::new(false)), |_| Ok(42usize));
    assert_eq!(after.unwrap(), 42);
}
