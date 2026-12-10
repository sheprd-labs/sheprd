//! The activity bar in a real window: a repository named in
//! `[sidebar] uncounted_repositories` adds nothing to the pull-request or
//! issue badges, and both lists still show it.
//!
//! Oracle, independent of the counter's own arithmetic: the security badge
//! is fed 150 alerts, which the bar already draws as `99+`. While the busy
//! repository is counted, its pull-request and issue badges are the same
//! width as that security badge. After the setting names it, those two
//! badges are narrower, and the issues list still paints a row from each
//! repository. A partial name leaves the wide badges in place. A string
//! where a list belongs is refused by the config parser.

use super::{sections::show, *};
use crate::{
    config::Config,
    orchestrator::Provider,
    security::{Alert, Alerts, Reports, Severity},
    sidebar::layout_tests::{SidebarFixture, fixture_window, full_draw, snapshot},
    state::ConnectionStatus,
};
use chrono::{DateTime, Utc};
use gpui::{AppContext as _, Entity, Pixels, VisualTestContext, px, size};
use sheprd_client::ConnectTarget;
use std::sync::Arc;

const BUSY: &str = "kunchenguid/firstmate";
const MINE: &str = "sheprd-labs/sheprd";
/// Newest busy items. A later closed item must not become the badge's time.
const NEWEST: &str = "2026-12-01T00:00:00Z";
const MINE_AT: &str = "2026-06-01T00:00:00Z";
const OLDEST: &str = "2026-01-01T00:00:00Z";
const CLOSED_AT: &str = "2026-12-15T00:00:00Z";

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap()
        .with_timezone(&Utc)
}

fn issue(repo: &str, id: &str, title: &str, when: &str) -> Item {
    let mut item = item(id, title);
    item.key.source.repository = repo.into();
    item.updated_at = Some(at(when));
    item
}

fn pull(repo: &str, number: u64, title: &str, when: &str) -> Item {
    let mut item = issue(repo, &format!("pr/{number}"), title, when);
    item.pull_request = Some(pull_request(number));
    item
}

fn bead(repo: &str, id: &str, when: &str) -> Item {
    let mut item = issue(repo, id, &format!("{repo} task"), when);
    item.key.source.provider = Provider::Beads;
    item
}

fn alerts(count: u64) -> crate::security::Repo {
    let alert = |number| Alert {
        number,
        severity: Severity::Critical,
        package: "rustls-webpki".into(),
        ecosystem: "rust".into(),
        vulnerable: "< 0.102.8".into(),
        patched: Some("0.102.8".into()),
        manifest: "Cargo.lock".into(),
        advisory: "GHSA-xpw8-rcwv-8f8p".into(),
        summary: "Name constraints were ignored".into(),
        created_at: Some(at(NEWEST)),
    };
    crate::security::Repo {
        name: MINE.into(),
        host: "Local".into(),
        alerts: Ok(Alerts::Open {
            alerts: (1..=count).map(alert).collect(),
            total: count,
        }),
        reports: Ok(Reports::Off),
        account: None,
        checkouts: Vec::new(),
    }
}

/// Two checkouts. The busy repository is in both, so a missed dedup would
/// count it twice; the user's repository is only in the first.
fn checkouts() -> [Vec<Item>; 2] {
    let mut featured = Vec::new();
    for number in 1..=2 {
        featured.push(issue(
            BUSY,
            &number.to_string(),
            &format!("firstmate issue {number}"),
            NEWEST,
        ));
        featured.push(pull(
            BUSY,
            number,
            &format!("firstmate pull {number}"),
            NEWEST,
        ));
    }
    featured.push(bead(BUSY, "fm-1", NEWEST));
    let mut closed = pull(BUSY, 9000, "firstmate closed pull", CLOSED_AT);
    closed.state = "closed".into();

    let mut bulk = Vec::new();
    for number in 3..=100 {
        bulk.push(issue(
            BUSY,
            &number.to_string(),
            &format!("firstmate issue {number}"),
            OLDEST,
        ));
        bulk.push(pull(
            BUSY,
            number,
            &format!("firstmate pull {number}"),
            OLDEST,
        ));
    }

    let mut mine = Vec::new();
    for number in 1..=3 {
        mine.push(issue(
            MINE,
            &(500 + number).to_string(),
            &format!("sheprd issue {number}"),
            MINE_AT,
        ));
    }
    for number in 1..=2 {
        mine.push(pull(
            MINE,
            500 + number,
            &format!("sheprd pull {number}"),
            MINE_AT,
        ));
    }
    mine.push(bead(MINE, "sh-1", MINE_AT));
    let mut closed_issue = issue(MINE, "599", "sheprd closed issue", CLOSED_AT);
    closed_issue.state = "closed".into();
    mine.push(closed_issue);

    let mut first = mine;
    first.extend(featured.iter().cloned());
    let mut second = featured;
    second.extend(bulk);
    second.push(closed);
    [first, second]
}

fn open<'a>(
    cx: &'a mut gpui::TestAppContext,
    uncounted: &str,
) -> (Entity<SheprdWindow>, &'a mut VisualTestContext) {
    let listed = Config::parse(uncounted)
        .unwrap()
        .sidebar_style
        .uncounted_repositories;
    let (fixture, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| {
            let mut view = fixture_window(window, cx);
            view.config.sidebar_style.activity_bar = true;
            view.config.sidebar_style.uncounted_repositories = listed;
            view.endpoints[0].connection.target = ConnectTarget::Local;
            let mut listing = snapshot(4);
            listing.focused_workspace_id = Some("w0".into());
            view.live.snapshot = Some(Arc::new(listing));
            view.live.status = ConnectionStatus::Connected;
            view.security.read_for_test(vec![alerts(150)]);
            view
        });
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        SidebarFixture(view)
    });
    cx.simulate_resize(size(px(1100.), px(700.)));
    let view = cx.update(|_, cx| fixture.read(cx).0.clone());
    (view, cx)
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.refresh();
        full_draw(window, cx).clear(cx);
    });
}

fn apply(view: &Entity<SheprdWindow>, cx: &mut VisualTestContext, uncounted: &str) {
    let listed = Config::parse(uncounted)
        .unwrap()
        .sidebar_style
        .uncounted_repositories;
    view.update(cx, |view, cx| {
        view.config.sidebar_style.uncounted_repositories = listed;
        cx.notify();
    });
    draw(cx);
}

#[derive(Debug)]
struct Bar {
    pulls: usize,
    issues: usize,
    tasks: usize,
    pull_latest: Option<DateTime<Utc>>,
    issue_latest: Option<DateTime<Utc>>,
    pull_width: Pixels,
    issue_width: Pixels,
    security_width: Pixels,
}

fn bar(view: &Entity<SheprdWindow>, cx: &mut VisualTestContext) -> Bar {
    let counts = cx.update(|_, cx| view.read(cx).activity_counts(cx));
    let mut width = |selector| {
        cx.debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"))
            .size
            .width
    };
    Bar {
        pulls: counts.of(ActivityPanel::PullRequests).unwrap(),
        issues: counts.of(ActivityPanel::Issues).unwrap(),
        tasks: counts.of(ActivityPanel::Tasks).unwrap(),
        pull_latest: counts.latest(ActivityPanel::PullRequests),
        issue_latest: counts.latest(ActivityPanel::Issues),
        pull_width: width("activity-pull-requests-bubble"),
        issue_width: width("activity-issues-bubble"),
        security_width: width("activity-security-bubble"),
    }
}

fn keys(view: &Entity<SheprdWindow>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| {
        view.read(cx)
            .section_view()
            .unwrap()
            .read(cx)
            .shown_item_keys_for_test()
    })
}

fn painted(cx: &mut VisualTestContext, key: &str) -> bool {
    let selector: &'static str = Box::leak(format!("orchestrator-row-{key}").into_boxed_str());
    cx.debug_bounds(selector).is_some()
}

fn capture(cx: &mut VisualTestContext, name: &str) {
    let Ok(dir) = std::env::var("SHEPRD_TEST_EVIDENCE") else {
        return;
    };
    let path = std::path::Path::new(&dir).join(name);
    let image = cx.update(|window, _| window.render_to_image());
    match image {
        Ok(image) => {
            let mut png = Vec::new();
            image
                .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .unwrap();
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, png).unwrap();
            println!("captured {}", path.display());
        }
        Err(error) => println!("capture {name} failed: {error}"),
    }
}

fn note(line: &str) {
    println!("uncounted-window: {line}");
    let Ok(dir) = std::env::var("SHEPRD_TEST_EVIDENCE") else {
        return;
    };
    let path = std::path::Path::new(&dir).join("uncounted-window.log");
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    use std::io::Write as _;
    writeln!(file, "{line}").unwrap();
}

#[gpui::test]
fn a_named_repository_drops_out_of_the_badges_and_stays_in_both_lists(
    cx: &mut gpui::TestAppContext,
) {
    // A string is not a list of repositories, so the file is refused rather
    // than applied as a name.
    let rejected = Config::parse("[sidebar]\nuncounted_repositories = 'kunchenguid/firstmate'");
    assert!(rejected.is_err(), "{rejected:?}");
    let trimmed =
        Config::parse("[sidebar]\nuncounted_repositories = [' Kunchenguid/FirstMate ', '  ', '']")
            .unwrap()
            .sidebar_style
            .uncounted_repositories;
    assert_eq!(trimmed, ["Kunchenguid/FirstMate"]);

    let repositories = tempfile::tempdir().unwrap();
    for folder in ["worktrees", "other"] {
        gix::init(repositories.path().join(folder)).unwrap();
    }
    let (view, cx) = open(cx, "[sidebar]\nuncounted_repositories = []");
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.prepare_orchestrator_projects_for_tests(repositories.path(), cx);
        });
    });
    let orch = view.read_with(cx, |view, _| view.section_view().unwrap());
    let listed = orch.read_with(cx, |view, _| view.repository_count_for_test());
    assert_eq!(listed, 2, "the window should hold both checkouts");
    let [first, second] = checkouts();
    orch.update(cx, |view, _| {
        view.set_repository_items_for_test(vec![first, second]);
    });

    // Nothing named: both repositories count, so both badges pin at 99+.
    // 100 busy pull requests plus 2 of the user's, counted once across the
    // two checkouts. 100 busy issues, 3 of the user's, and one open bead
    // from each repository. The closed pull request dated later does not win.
    show(&view, cx, ActivityPanel::Issues);
    let pinned = bar(&view, cx);
    note(&format!("pinned {pinned:?}"));
    assert_eq!((pinned.pulls, pinned.issues, pinned.tasks), (102, 105, 2));
    assert_eq!(pinned.pull_latest, Some(at(NEWEST)));
    assert_eq!(pinned.issue_latest, Some(at(NEWEST)));
    assert_eq!(pinned.pull_width, pinned.security_width);
    assert_eq!(pinned.issue_width, pinned.security_width);
    let issue_keys = keys(&view, cx);
    let firstmate = issue_keys
        .iter()
        .find(|key| key.contains(BUSY))
        .unwrap()
        .clone();
    let sheprd = issue_keys
        .iter()
        .find(|key| key.contains(MINE))
        .unwrap()
        .clone();
    assert!(painted(cx, &firstmate), "busy issue row");
    assert!(painted(cx, &sheprd), "own issue row");
    assert!(issue_keys.iter().all(|key| !key.contains("599")));
    capture(cx, "uncounted-pinned.png");

    // A prefix, a bare name, and a different repository leave the pin in place.
    apply(
        &view,
        cx,
        "[sidebar]\nuncounted_repositories = ['kunchenguid', 'firstmate', 'kunchenguid/firstmate-fork']",
    );
    let missed = bar(&view, cx);
    note(&format!("partial name {missed:?}"));
    assert_eq!((missed.pulls, missed.issues, missed.tasks), (102, 105, 2));
    assert_eq!(missed.pull_width, missed.security_width);

    // The same repository, whatever the case and surrounding space, drops
    // out of both badges. The user's counts replace 99+, and the busy
    // repository's newer change is no longer the badge's time.
    apply(
        &view,
        cx,
        "[sidebar]\nuncounted_repositories = [' Kunchenguid/FirstMate ', '  ', '']",
    );
    let excluded = bar(&view, cx);
    note(&format!("excluded {excluded:?}"));
    assert_eq!((excluded.pulls, excluded.issues, excluded.tasks), (2, 4, 1));
    assert_eq!(excluded.pull_latest, Some(at(MINE_AT)));
    assert_eq!(excluded.issue_latest, Some(at(MINE_AT)));
    assert!(excluded.pull_width < excluded.security_width);
    assert!(excluded.issue_width < excluded.security_width);
    let issue_keys = keys(&view, cx);
    assert!(issue_keys.iter().any(|key| key.contains(BUSY)));
    assert!(issue_keys.iter().any(|key| key.contains(MINE)));
    assert!(painted(cx, &firstmate), "busy issue still painted");
    assert!(painted(cx, &sheprd), "own issue still painted");
    capture(cx, "uncounted-excluded-issues.png");

    show(&view, cx, ActivityPanel::PullRequests);
    let pull_keys = keys(&view, cx);
    let busy_pull = pull_keys
        .iter()
        .find(|key| key.contains(BUSY))
        .unwrap()
        .clone();
    let own_pull = pull_keys
        .iter()
        .find(|key| key.contains(MINE))
        .unwrap()
        .clone();
    assert!(painted(cx, &busy_pull), "busy pull still painted");
    assert!(painted(cx, &own_pull), "own pull still painted");
    assert!(pull_keys.iter().all(|key| !key.contains("pr/9000")));
    let still = bar(&view, cx);
    assert_eq!((still.pulls, still.issues), (2, 4));
    capture(cx, "uncounted-excluded-pulls.png");
}
