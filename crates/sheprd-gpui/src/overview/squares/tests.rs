use super::{
    panel::{Cell, cells},
    *,
};
use crate::overview::tests::{
    answers::{ask, attach, permission, sent},
    page::{bounds, click, draw, window},
    row,
};
use gpui::{Entity, TestAppContext, VisualTestContext, px, size};
use sheprd_chat_protocol::{Command, Cursor, PermissionId};

mod hosted;

fn observe(squares: &mut Squares, rows: Vec<(Row, Phase)>, now: Instant) -> bool {
    squares.observe(rows, now, |_| false)
}

fn order(squares: &Squares) -> Vec<&str> {
    squares
        .squares
        .iter()
        .map(|s| s.row.title.as_str())
        .collect()
}

#[test]
fn squares_keep_their_places_as_the_daemon_reorders_and_adds() {
    let mut squares = Squares::default();
    let now = Instant::now();
    let at = |name: &str, host: &str| {
        let mut row = row(name, State::Idle);
        row.title = name.into();
        row.endpoint = host.into();
        (row, Phase::Idle)
    };
    observe(
        &mut squares,
        vec![at("a", "mac"), at("b", "mac"), at("c", "box")],
        now,
    );
    observe(
        &mut squares,
        vec![
            at("new", "mac"),
            at("b", "mac"),
            at("a", "mac"),
            at("c", "box"),
        ],
        now,
    );
    assert_eq!(order(&squares), ["a", "b", "new", "c"]);
}

#[test]
fn only_a_known_agent_that_starts_calling_is_news() {
    let mut squares = Squares::default();
    let now = Instant::now();
    let rows = |a, b| vec![(row("a", State::Idle), a), (row("b", State::Idle), b)];
    // What waited before the window opened is no beep.
    observe(&mut squares, rows(Phase::Needs, Phase::Working), now);
    assert!(squares.news.is_none());
    observe(&mut squares, rows(Phase::Needs, Phase::Finished), now);
    assert_eq!(squares.subject().unwrap().row.title, "b task");
    // Then the line goes back to the one waiting.
    assert!(!squares.expire(now + NEWS_FOR / 2));
    assert!(squares.expire(now + NEWS_FOR));
    assert_eq!(squares.subject().unwrap().row.title, "a task");
    // One in front of the user is seen already.
    observe(&mut squares, rows(Phase::Needs, Phase::Working), now);
    squares.observe(rows(Phase::Needs, Phase::Finished), now, |_| true);
    assert!(squares.news.is_none());
}

#[test]
fn the_longest_wait_leads_and_the_pointer_holds_the_line() {
    let mut squares = Squares::default();
    let now = Instant::now();
    let since = |name, seconds: Option<u64>| {
        let mut row = row(name, State::Blocked);
        row.since = seconds.map(crate::overview::tests::at);
        (row, Phase::Needs)
    };
    observe(
        &mut squares,
        vec![
            since("unknown", None),
            since("new", Some(90)),
            since("old", Some(10)),
        ],
        now,
    );
    assert_eq!(squares.subject().unwrap().row.title, "old task");
    let shown = squares.find(&since("new", None).0.pick()).unwrap();
    squares.line = Line::Finished {
        pick: shown.pick.clone(),
        title: String::new(),
        said: None,
    };
    squares.held = true;
    assert_eq!(squares.subject().unwrap().row.title, "new task");
}

#[test]
fn held_agents_call_no_one() {
    assert_eq!(Phase::of(State::Blocked, false, true), Phase::Idle);
    assert_eq!(Phase::of(State::Done, true, true), Phase::Idle);
    assert_eq!(Phase::of(State::Working, false, true), Phase::Working);
    assert_eq!(Phase::of(State::Idle, true, false), Phase::Finished);
}

#[test]
fn five_minutes_make_a_square_and_the_last_says_where_it_stands() {
    let minute = |working, blocked| Some(Counts { working, blocked });
    let mut lane = vec![minute(1, 0); 5];
    lane.extend([
        minute(0, 0),
        minute(1, 0),
        minute(0, 1),
        minute(0, 0),
        minute(0, 0),
    ]);
    lane.extend(vec![minute(0, 0); 10]);
    let shown = cells(lane.clone(), Phase::Finished, Some(9));
    assert_eq!(shown.len(), 24);
    assert_eq!(shown[0], Cell::Empty);
    assert_eq!(
        shown[20..],
        [Cell::Worked(5), Cell::Waited, Cell::Empty, Cell::Finished]
    );
    assert_eq!(cells(Vec::new(), Phase::Needs, None)[23], Cell::Waited);
    assert_eq!(cells(lane, Phase::Idle, None)[23], Cell::Empty);
}

/// A window whose blocked agent is a chat waiting on a short question,
/// with answers that already take a press.
fn asking(cx: &mut TestAppContext) -> (Entity<SheprdWindow>, &mut VisualTestContext) {
    let (view, cx) = window(cx);
    cx.simulate_resize(size(px(1600.), px(800.)));
    view.update(cx, |view, _| {
        attach(view, "p0", crate::chat::Surface::Herdr, vec![permission(4)])
    });
    tick(&view, cx);
    settle(&view, cx);
    (view, cx)
}

fn tick(view: &Entity<SheprdWindow>, cx: &mut VisualTestContext) {
    view.update(cx, |view, cx| {
        view.poll_overview(cx);
        view.tick_squares(SystemTime::now(), cx);
    });
    draw(cx);
}

fn settle(view: &Entity<SheprdWindow>, cx: &mut VisualTestContext) {
    view.update(cx, |view, _| view.overview.squares.arrived = None);
}

#[gpui::test]
fn a_waiting_square_stands_up_and_is_answered_in_the_bar(cx: &mut TestAppContext) {
    let (view, cx) = asking(cx);
    assert!(bounds(cx, "agent-square-0").is_some());
    click(cx, "squares-answer-0");
    assert_eq!(
        sent(&view, cx, "p0"),
        [Command::Answer {
            option: "once".into(),
            permission: PermissionId(4),
        }]
    );
    assert!(bounds(cx, "squares-answer-0").is_none());
}

#[gpui::test]
fn a_press_meant_for_the_line_before_answers_nothing(cx: &mut TestAppContext) {
    let (view, cx) = asking(cx);
    view.update(cx, |view, _| {
        ask(view, "p0", Cursor::new_epoch(), vec![permission(5)]);
    });
    tick(&view, cx);
    click(cx, "squares-answer-0");
    assert!(sent(&view, cx, "p0").is_empty());
}

#[gpui::test]
fn a_question_too_long_for_the_bar_is_opened_not_answered(cx: &mut TestAppContext) {
    let (view, cx) = asking(cx);
    let mut long = permission(6);
    long.title = "Remove the old build folders and ".repeat(4);
    view.update(cx, |view, _| {
        ask(view, "p0", Cursor::new_epoch(), vec![long]);
    });
    tick(&view, cx);
    assert!(bounds(cx, "squares-answer-0").is_none());
    assert!(bounds(cx, "squares-open").is_some());
}

#[gpui::test]
fn the_list_opens_over_the_bar_and_escape_closes_it(cx: &mut TestAppContext) {
    let (view, cx) = asking(cx);
    click(cx, "agent-squares");
    assert!(bounds(cx, "squares-row-0").is_some());
    cx.update(|window, cx| {
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
    });
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(bounds(cx, "squares-list").is_none());
    // Turned off, nothing shows and nothing opens.
    view.update(cx, |view, cx| {
        view.config.status_bar.agents = false;
        assert!(!view.open_squares(cx));
    });
    draw(cx);
    assert!(bounds(cx, "agent-squares").is_none());
}

#[gpui::test]
fn a_narrow_bar_folds_the_squares_into_counts(cx: &mut TestAppContext) {
    let (view, cx) = asking(cx);
    view.update(cx, |view, _| {
        let mut shown = (**view.live.snapshot.as_ref().unwrap()).clone();
        for index in 0..30 {
            let mut agent = shown.agents[1].clone();
            agent.pane_id = format!("more{index}");
            shown.agents.push(agent);
        }
        view.live.snapshot = Some(std::sync::Arc::new(shown));
    });
    tick(&view, cx);
    draw(cx);
    let wide = bounds(cx, "agent-square-0").is_some();
    cx.simulate_resize(size(px(800.), px(800.)));
    draw(cx);
    draw(cx);
    assert!(wide);
    assert!(bounds(cx, "agent-square-0").is_none());
    assert!(bounds(cx, "agent-squares").is_some());
}

/// A Herdr 2 agent in a workspace the window never showed.
#[cfg(unix)]
fn session(agents: &[(&str, sheprd_backend::AgentStatus)]) -> sheprd_session::Session {
    sheprd_session::Session {
        focused: None,
        workspaces: Vec::new(),
        agents: agents
            .iter()
            .map(|(pane, status)| sheprd_session::Agent {
                focused: false,
                identity: Some("claude".into()),
                name: "claude".into(),
                pane: (*pane).into(),
                status: *status,
                tab: "9".into(),
                workspace: "cw9".into(),
            })
            .collect(),
    }
}

#[cfg(unix)]
#[gpui::test]
fn herdr_2_agents_the_page_leaves_out_have_squares(cx: &mut TestAppContext) {
    use sheprd_backend::AgentStatus::{Blocked, Working};
    let (view, cx) = window(cx);
    let dir = tempfile::tempdir().unwrap();
    let show = |cx: &mut VisualTestContext, status| {
        view.update(cx, |view, cx| {
            view.set_core_session_for_test(session(&[("t91", status), ("t92", Working)]));
            view.overview.inputs = Default::default();
            view.poll_overview(cx);
            view.tick_squares(SystemTime::now(), cx);
        });
    };
    view.update(cx, |view, _| {
        view.connect_idle_core_for_test(&crate::core_terminals::Host::Local, dir.path());
    });
    show(cx, Working);
    let find = |view: &SheprdWindow, pane: &str| {
        view.overview
            .squares
            .find(&Pick::Pane {
                endpoint: crate::overview::core::ENDPOINT.into(),
                pane: pane.into(),
            })
            .cloned()
    };
    let since = view.read_with(cx, |view, cx| {
        assert!(find(view, "t92").is_some());
        assert!(
            !view
                .overview_rows(cx)
                .iter()
                .any(|row| matches!(row.open, crate::overview::Open::Listed { .. }))
        );
        find(view, "t91").unwrap().row.since
    });
    assert!(since.is_some());
    show(cx, Blocked);
    view.read_with(cx, |view, _| {
        let square = find(view, "t91").unwrap();
        assert_eq!(square.phase, Phase::Needs);
        assert!(square.row.since > since);
        // It was known, so its call is news.
        assert_eq!(view.overview.squares.news.as_ref().unwrap().0, square.pick);
    });
}

#[gpui::test]
fn answers_the_bar_has_no_room_for_give_way_to_open(cx: &mut TestAppContext) {
    let (view, cx) = asking(cx);
    draw(cx);
    let answer = bounds(cx, "squares-answer-0").unwrap();
    let line = bounds(cx, "squares-line").unwrap();
    assert!(answer.right() <= line.right());
    cx.simulate_resize(size(px(420.), px(800.)));
    for _ in 0..3 {
        draw(cx);
    }
    assert!(bounds(cx, "squares-answer-0").is_none());
    assert!(bounds(cx, "squares-open").is_some());
    // The list hangs right over the bar.
    cx.simulate_resize(size(px(1600.), px(800.)));
    draw(cx);
    view.update(cx, |view, cx| assert!(view.open_squares(cx)));
    draw(cx);
    let (list, strip) = (
        bounds(cx, "squares-list").unwrap(),
        bounds(cx, "agent-squares").unwrap(),
    );
    assert!((list.bottom() - strip.top()).abs() <= px(8.));
}

#[test]
fn an_answer_that_can_be_taken_back_keeps_the_line() {
    let mut squares = Squares::default();
    let now = Instant::now();
    let rows = |b| {
        vec![
            (row("a", State::Blocked), Phase::Needs),
            (row("b", State::Idle), b),
        ]
    };
    observe(&mut squares, rows(Phase::Working), now);
    let line = |held| Line::Needs {
        pick: row("a", State::Blocked).pick(),
        title: String::new(),
        waiting: 1,
        waited: None,
        request: None,
        given: Some(Given {
            label: "Allow".into(),
            index: 0,
            held,
        }),
    };
    squares.line = line(true);
    // Another agent calls while the answer waits to go out.
    observe(&mut squares, rows(Phase::Finished), now);
    assert_eq!(squares.subject().unwrap().row.title, "a task");
    squares.line = line(false);
    assert_eq!(squares.subject().unwrap().row.title, "b task");
}

#[gpui::test]
fn the_list_stays_inside_the_smallest_window(cx: &mut TestAppContext) {
    let (view, cx) = asking(cx);
    cx.simulate_resize(size(px(640.), px(400.)));
    draw(cx);
    view.update(cx, |view, cx| assert!(view.open_squares(cx)));
    draw(cx);
    let list = bounds(cx, "squares-list").unwrap();
    assert!(list.left() >= px(0.) && list.right() <= px(640.));
    assert!(list.top() >= px(0.) && list.bottom() <= px(400.));
}

#[gpui::test]
fn the_keyboard_opens_and_closes_the_list(cx: &mut TestAppContext) {
    let (view, cx) = asking(cx);
    view.update(cx, |view, cx| {
        view.chrome_region = Some(crate::window::chrome_focus::Region::StatusBar);
        cx.notify();
    });
    draw(cx);
    let enter = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("enter");
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        draw(cx);
    };
    cx.update(|window, cx| {
        window.activate_window();
        window.focus_next(cx);
    });
    draw(cx);
    enter(cx);
    assert!(bounds(cx, "squares-list").is_some());
    enter(cx);
    assert!(bounds(cx, "squares-list").is_none());
}
