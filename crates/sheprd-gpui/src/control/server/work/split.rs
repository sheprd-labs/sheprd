//! `tab split`: a shell beside the caller's own pane, in its tab. Unlike the
//! window's Split Down it never acts on the pane in focus, which may be
//! another chat's, and it leaves focus where it is.
use super::super::{socket::Incoming, tabs::finished, window_for};
use crate::{
    SheprdWindow,
    browser::TabId,
    chat::core_pane::parse_key,
    control::protocol::{
        Call, Caller, ErrorCode, Request, Response,
        work::{Reply, WorkOp},
    },
    core_terminals::{Purpose, StartReply, panes::Axis},
};
use gpui::App;
use sheprd_backend::{Spawn, TerminalBackend, TerminalId};
use sheprd_control_protocol::socket::Answer;
use std::{
    sync::mpsc::{Receiver, TryRecvError},
    time::Duration,
};

/// How often a split that is starting is looked at.
const TICK: Duration = Duration::from_millis(50);

/// For a caller on this computer.
pub(super) fn serve(caller: &Caller, right: bool, incoming: Incoming, cx: &mut App) {
    let started = window_for(caller, cx).and_then(|handle| {
        handle
            .update(cx, |view, _, cx| {
                let (_, _, tab, terminal) = finished::resolve_local_space(view, caller, cx)?;
                let Some(terminal) = terminal else {
                    return Err(Response::error(
                        ErrorCode::Unsupported,
                        "Run this from a Herdr 2 terminal or chat; in Herdr 1 use `herdr pane split --current --direction down --no-focus`",
                    ));
                };
                let tab = tab.ok_or_else(|| {
                    Response::error(
                        ErrorCode::WorkspaceNotFound,
                        "No tab of this window drives the caller's terminal",
                    )
                })?;
                begin(view, tab, &terminal, right, cx)
            })
            .unwrap_or_else(|_| Err(Response::error(ErrorCode::NoWindow, "The window closed")))
    });
    match started {
        Ok(started) => answer(started, incoming, cx),
        Err(refused) => incoming.respond(refused),
    }
}

/// For a caller on another host, whose tab the window resolved itself.
pub(super) fn relayed(
    view: &mut SheprdWindow,
    tab: TabId,
    terminal: &TerminalId,
    right: bool,
    cx: &App,
) -> Result<Answer, Response> {
    let started = begin(view, tab, terminal, right, cx)?;
    let (incoming, later) = Incoming::relayed(Request::Work(Call {
        caller: Caller::default(),
        op: WorkOp::SplitPane { right },
    }));
    answer(started, incoming, cx);
    Ok(later)
}

/// Starts a shell to go beside `terminal` in `tab`.
fn begin(
    view: &mut SheprdWindow,
    tab: TabId,
    terminal: &TerminalId,
    right: bool,
    cx: &App,
) -> Result<Receiver<StartReply>, Response> {
    // A workspace the window has not shown yet has its tabs unread.
    view.load_core_tab(tab, cx);
    let purpose = Purpose::Split {
        tab,
        at: terminal.clone(),
        axis: if right { Axis::Row } else { Axis::Column },
    };
    view.start_space_program(
        purpose,
        Spawn::default(),
        TerminalBackend::owner(terminal),
        cx,
    )
    .ok_or_else(|| {
        Response::error(
            ErrorCode::Failed,
            "Sheprd cannot split this tab now; its host may be disconnected, or another app keeps its layout",
        )
    })
}

/// Answers `incoming` once the shell is in its tab, or could not be.
fn answer(started: Receiver<StartReply>, incoming: Incoming, cx: &App) {
    let timer = cx.background_executor().clone();
    cx.spawn(async move |_| {
        while incoming.is_live() {
            match started.try_recv() {
                Ok(reply) => return incoming.respond(respond(reply)),
                Err(TryRecvError::Empty) => timer.timer(TICK).await,
                Err(TryRecvError::Disconnected) => {
                    return incoming.respond(respond(Err("The split was interrupted".into())));
                }
            }
        }
    })
    .detach();
}

/// The caller knows its panes by their terminal IDs on its own host.
fn respond(reply: StartReply) -> Response {
    match reply {
        Ok(key) => Response::Work {
            reply: Reply::PaneSplit {
                pane: parse_key(&key).map_or(key, |(_, terminal)| terminal.to_string()),
            },
        },
        Err(error) => Response::error(ErrorCode::Failed, error),
    }
}
