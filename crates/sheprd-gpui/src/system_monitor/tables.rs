//! The list panel beside a bedside host's graphs: its top processes
//! (sorted by CPU or memory, a click on the column away), or, a click on
//! the panel's title line away, its listening ports, coding agents, running
//! jobs or alerts. A list shows only for a daemon that serves it; until its
//! first answer it says it is reading, and a failed answer shows why.

use super::{Page, feed::Part, format};
use crate::{
    SheprdWindow,
    browser::{Slot, TabId},
    devices_overview::Look,
    i18n::fl,
    system_load::bedside::records::{Agent, AgentState, Job},
};
use bedside_client::{Info, Listening, Processes, SortKey, proto::alerts::Alerts};
use gpui::{prelude::*, *};

const ROW_HEIGHT: f32 = 16.;

/// A list's column heads, which stay put, and its rows, which scroll
/// under them; `empty` says why there are none.
pub(super) struct Table {
    head: Option<Div>,
    rows: Vec<Div>,
    empty: Option<String>,
}

/// Which list the panel shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum List {
    #[default]
    Processes,
    Ports,
    Agents,
    Jobs,
    Alerts,
}

impl List {
    pub(crate) const ALL: [Self; 5] = [
        Self::Processes,
        Self::Ports,
        Self::Agents,
        Self::Jobs,
        Self::Alerts,
    ];

    /// Whether the host's daemon serves it.
    pub(crate) fn served(self, info: &Info) -> bool {
        match self {
            Self::Processes => info.serves_procs(),
            // Every protocol 4 daemon lists its listening sockets.
            Self::Ports => true,
            Self::Agents => info.serves_agents(),
            Self::Jobs => info.tracks_jobs(),
            Self::Alerts => info.serves_alerts(),
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Processes => "processes", // i18n: data
            Self::Ports => "ports",         // i18n: data
            Self::Agents => "agents",       // i18n: data
            Self::Jobs => "jobs",           // i18n: data
            Self::Alerts => "alerts",       // i18n: data
        }
    }

    fn title(self) -> String {
        match self {
            Self::Processes => fl!("system-monitor-processes"),
            Self::Ports => fl!("system-monitor-ports"),
            Self::Agents => fl!("system-monitor-agents"),
            Self::Jobs => fl!("system-monitor-jobs"),
            Self::Alerts => fl!("system-monitor-alerts"),
        }
    }

    fn part(self) -> Part {
        match self {
            Self::Processes => Part::Processes,
            Self::Ports => Part::Listening,
            Self::Agents => Part::Agents,
            Self::Jobs => Part::Jobs,
            Self::Alerts => Part::Alerts,
        }
    }
}

/// The list panel's room: `narrow` drops columns, and its last column's
/// names are cut to `width`.
#[derive(Clone, Copy, Debug)]
pub(super) struct Room {
    pub narrow: bool,
    pub width: f32,
}

/// The list panel: a title line naming each list the daemon serves, the
/// shown one marked, then its rows. `narrow` drops the processes' pid and
/// user columns.
pub(super) fn list_panel(
    look: &Look,
    page: &Page,
    info: &Info,
    room: Room,
    slot: Slot,
    id: TabId,
    cx: &mut Context<SheprdWindow>,
) -> Option<Div> {
    let Room { narrow, width } = room;
    let served: Vec<List> = List::ALL
        .into_iter()
        .filter(|list| list.served(info))
        .collect();
    let shown = if served.contains(&page.list) {
        page.list
    } else {
        *served.first()?
    };
    let theme = look.theme;
    let data = &page.data;
    let now = bedside_client::proto::unix_secs(std::time::SystemTime::now());
    let rows = match shown {
        List::Processes => data
            .processes
            .as_ref()
            .map(|answer| processes(look, answer, page.sort, narrow, width, id, cx)),
        List::Ports => data
            .listening
            .as_ref()
            .map(|answer| ports(look, answer, narrow, width)),
        List::Agents => data
            .agents
            .as_deref()
            .map(|answer| agents(look, answer, now, width)),
        List::Jobs => data
            .jobs
            .as_deref()
            .map(|answer| jobs(look, answer, now, width)),
        List::Alerts => data
            .alerts
            .as_ref()
            .map(|answer| alerts(look, answer, now, width)),
    };
    let error = data.errors.get(&shown.part());
    let missing = rows.is_none();
    let selector = slot.selector(&format!("system-monitor-{}", shown.key())); // i18n: data
    let scroll = slot.selector("system-monitor-rows"); // i18n: data
    let tabs = served.into_iter().map(|list| {
        let selector = slot.selector(&format!("system-monitor-list-{}", list.key())); // i18n: data
        let on = list == shown;
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .role(Role::Tab)
            .cursor_pointer()
            .text_color(rgb(if on {
                crate::system_monitor::graph::color(theme, 0)
            } else {
                theme.muted
            }))
            .when(on, |tab| tab.font_weight(FontWeight::SEMIBOLD))
            .child(list.title())
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(page) = this.system_monitor.pages.get_mut(&id) {
                    if page.list != list {
                        page.rows.set_offset(point(px(0.), px(0.)));
                    }
                    page.list = list;
                }
                cx.notify();
            }))
    });
    let (head, rows, empty) = match rows {
        Some(table) => (table.head, table.rows, table.empty),
        None => (None, Vec::new(), None),
    };
    let last = rows.len().saturating_sub(1);
    let rows = rows.into_iter().enumerate().map(|(index, row)| {
        // The last row's selector, for tests of the scrolling.
        row.when(index == last, |row| {
            row.debug_selector(|| "system-monitor-last-row".to_owned()) // i18n: data
        })
    });
    Some(
        div()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap_1()
            .px_2()
            .py_1()
            .rounded(px(crate::config::corners::CONTROL))
            .border_1()
            .border_color(rgb(theme.active))
            .bg(rgb(theme.surface))
            .text_size(look.small())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .gap_x_3()
                    .children(tabs),
            )
            .child(
                div()
                    .debug_selector(move || selector.clone())
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .children(error.map(|error| {
                        div()
                            .text_color(rgb(theme.ink(theme.palette[1])))
                            .child(fl!("system-monitor-failed", error = error.as_str()))
                    }))
                    .when(missing && error.is_none(), |list| {
                        list.child(
                            div()
                                .text_color(rgb(theme.muted))
                                .child(fl!("system-monitor-reading")),
                        )
                    })
                    .children(head.map(|head| head.flex_none()))
                    .child(
                        // The rows scroll under the column heads.
                        div()
                            .id(SharedString::from(format!("{scroll}-rows"))) // i18n: data
                            .debug_selector(move || scroll.clone())
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&page.rows)
                            .children(rows)
                            .children(empty),
                    ),
            ),
    )
}

/// One row of cells, each `widths[i]` wide; the last takes the rest.
fn row(cells: Vec<AnyElement>, widths: &[f32]) -> Div {
    let last = cells.len().saturating_sub(1);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .h(px(ROW_HEIGHT))
        .children(cells.into_iter().enumerate().map(|(index, cell)| {
            // A column at least its width and never cut; the last, a name
            // or command already cut to its room, takes the rest.
            let column = div().child(cell);
            match widths.get(index) {
                Some(width) if index < last => {
                    column.flex_none().min_w(px(*width)).whitespace_nowrap()
                }
                _ => column.flex_1().min_w_0(),
            }
        }))
}

/// The characters left for the last column of a list `width` wide whose
/// other columns are `widths` wide.
fn room(look: &Look, width: f32, widths: &[f32]) -> usize {
    let fixed: f32 = widths.iter().take(widths.len().saturating_sub(1)).sum();
    let gaps = 8. * widths.len().saturating_sub(1) as f32;
    // The panel's padding and the scroll bar.
    let left = width - fixed - gaps - 28.;
    (left / super::elide::mono_char(look)).floor().max(8.) as usize
}

/// The last column's name or command, cut in the middle to `room` with
/// the whole as a tooltip.
fn last(look: &Look, text: &str, room: usize, list: &str, index: usize) -> AnyElement {
    super::elide::mono(
        look,
        text,
        room,
        ElementId::from(SharedString::from(format!(
            "system-monitor-cell-{list}-{index}" // i18n: data
        ))),
    )
}

fn head(look: &Look, text: String) -> AnyElement {
    div()
        .text_color(rgb(look.theme.muted))
        .child(text)
        .into_any_element()
}

fn mono(look: &Look, text: String) -> AnyElement {
    look.mono(text).into_any_element()
}

fn text(value: impl Into<SharedString>) -> AnyElement {
    div().child(value.into()).into_any_element()
}

const PROCESS_COLUMNS: [f32; 5] = [56., 56., 64., 88., 0.];
/// A narrow panel's: no pid, no user.
const NARROW_COLUMNS: [f32; 3] = [56., 64., 0.];

/// `cells` without the pid (first) and user (fourth) when `narrow`.
fn columns(mut cells: Vec<AnyElement>, narrow: bool) -> Vec<AnyElement> {
    if narrow && cells.len() == 5 {
        cells.remove(3);
        cells.remove(0);
    }
    cells
}

fn processes(
    look: &Look,
    answer: &Processes,
    sort: SortKey,
    narrow: bool,
    width: f32,
    id: TabId,
    cx: &mut Context<SheprdWindow>,
) -> Table {
    let theme = look.theme;
    let sorter = |key: SortKey, label: String| {
        let selector = format!("system-monitor-sort-{}", key.name()); // i18n: data
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .role(Role::Button)
            .cursor_pointer()
            .text_color(rgb(if sort == key {
                theme.foreground
            } else {
                theme.muted
            }))
            .when(sort == key, |cell| cell.font_weight(FontWeight::SEMIBOLD))
            .child(if sort == key {
                fl!("system-monitor-sorted", column = label)
            } else {
                label
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(page) = this.system_monitor.pages.get_mut(&id) {
                    page.sort = key;
                }
                cx.notify();
            }))
            .into_any_element()
    };
    let widths: &[f32] = if narrow {
        &NARROW_COLUMNS
    } else {
        &PROCESS_COLUMNS
    };
    let room = room(look, width, widths);
    let rows = answer.processes.iter().enumerate().map(|(index, process)| {
        row(
            columns(
                vec![
                    mono(look, process.pid.to_string()),
                    mono(
                        look,
                        process
                            .cpu
                            .map(|cpu| format::value(cpu as f32, format::Unit::Percent))
                            .unwrap_or_default(),
                    ),
                    mono(
                        look,
                        process
                            .mem
                            .map(|mem| format::bytes(mem as f64))
                            .unwrap_or_default(),
                    ),
                    text(process.user.clone()),
                    last(
                        look,
                        match &process.args {
                            Some(args) if !args.is_empty() => args,
                            _ => &process.name,
                        },
                        room,
                        "processes", // i18n: data
                        index,
                    ),
                ],
                narrow,
            ),
            widths,
        )
    });
    Table {
        head: Some(row(
            columns(
                vec![
                    head(look, fl!("system-monitor-column-pid")),
                    sorter(SortKey::Cpu, fl!("system-monitor-column-cpu")),
                    sorter(SortKey::Mem, fl!("system-monitor-column-memory")),
                    head(look, fl!("system-monitor-column-user")),
                    head(look, fl!("system-monitor-column-command")),
                ],
                narrow,
            ),
            widths,
        )),
        rows: rows.collect(),
        empty: None,
    }
}

const PORT_COLUMNS: [f32; 4] = [56., 200., 64., 0.];

/// A narrow panel's: no pid.
const NARROW_PORT_COLUMNS: [f32; 3] = [56., 200., 0.];

fn ports(look: &Look, answer: &Listening, narrow: bool, width: f32) -> Table {
    let widths: &[f32] = if narrow {
        &NARROW_PORT_COLUMNS
    } else {
        &PORT_COLUMNS
    };
    let room = room(look, width, widths);
    let drop_pid = |mut cells: Vec<AnyElement>| {
        if narrow && cells.len() == 4 {
            cells.remove(2);
        }
        cells
    };
    let rows = answer
        .listeners
        .iter()
        .enumerate()
        .map(|(index, listener)| {
            row(
                drop_pid(vec![
                    mono(look, listener.proto.name().to_owned()),
                    mono(look, format!("{}:{}", listener.addr, listener.port)), // i18n: data
                    mono(
                        look,
                        listener.pid.map(|pid| pid.to_string()).unwrap_or_default(),
                    ),
                    last(look, &listener.name, room, "ports", index), // i18n: data
                ]),
                widths,
            )
        });
    Table {
        head: Some(row(
            drop_pid(vec![
                head(look, fl!("system-monitor-column-protocol")),
                head(look, fl!("system-monitor-column-address")),
                head(look, fl!("system-monitor-column-pid")),
                head(look, fl!("system-monitor-column-program")),
            ]),
            widths,
        )),
        rows: rows.collect(),
        empty: answer
            .listeners
            .is_empty()
            .then(|| fl!("system-monitor-ports-none")),
    }
}

const AGENT_COLUMNS: [f32; 5] = [80., 80., 72., 80., 0.];

fn agents(look: &Look, answer: &[Agent], now: i64, width: f32) -> Table {
    let room = room(look, width, &AGENT_COLUMNS);
    let rows = answer.iter().enumerate().map(|(index, agent)| {
        let doing = [&agent.title, &agent.branch, &agent.repo, &agent.model]
            .into_iter()
            .find_map(|text| text.as_deref().filter(|text| !text.is_empty()))
            .unwrap_or_default()
            .to_owned();
        row(
            vec![
                text(agent.kind.clone()),
                text(match agent.state {
                    AgentState::Working => fl!("system-monitor-agent-working"),
                    AgentState::Idle => fl!("system-monitor-agent-waiting"),
                    AgentState::Recent => fl!("system-monitor-agent-recent"),
                }),
                mono(
                    look,
                    agent
                        .cpu
                        .map(|cpu| format::value(cpu as f32, format::Unit::Percent))
                        .unwrap_or_default(),
                ),
                mono(
                    look,
                    agent
                        .start
                        .map(|start| crate::ago::text(crate::ago::since(start, now)))
                        .unwrap_or_default(),
                ),
                last(look, &doing, room, "agents", index), // i18n: data
            ],
            &AGENT_COLUMNS,
        )
    });
    Table {
        head: Some(row(
            vec![
                head(look, fl!("system-monitor-column-agent")),
                head(look, fl!("system-monitor-column-state")),
                head(look, fl!("system-monitor-column-cpu")),
                head(look, fl!("system-monitor-column-started")),
                head(look, fl!("system-monitor-column-doing")),
            ],
            &AGENT_COLUMNS,
        )),
        rows: rows.collect(),
        empty: answer.is_empty().then(|| fl!("system-monitor-agents-none")),
    }
}

const JOB_COLUMNS: [f32; 4] = [72., 80., 80., 0.];

fn jobs(look: &Look, answer: &[Job], now: i64, width: f32) -> Table {
    let room = room(look, width, &JOB_COLUMNS);
    let rows = answer.iter().enumerate().map(|(index, job)| {
        row(
            vec![
                mono(
                    look,
                    job.now
                        .cpu
                        .map(|cores| fl!("system-monitor-cores", cores = format!("{cores:.1}")))
                        .unwrap_or_default(),
                ),
                mono(
                    look,
                    job.now
                        .mem
                        .map(|mib| format::value(mib as f32, format::Unit::Mib))
                        .unwrap_or_default(),
                ),
                mono(
                    look,
                    job.start
                        .map(|start| crate::ago::text(crate::ago::since(start, now)))
                        .unwrap_or_default(),
                ),
                last(look, job.name(), room, "jobs", index), // i18n: data
            ],
            &JOB_COLUMNS,
        )
    });
    Table {
        head: Some(row(
            vec![
                head(look, fl!("system-monitor-column-cpu")),
                head(look, fl!("system-monitor-column-memory")),
                head(look, fl!("system-monitor-column-started")),
                head(look, fl!("system-monitor-column-job")),
            ],
            &JOB_COLUMNS,
        )),
        rows: rows.collect(),
        empty: answer.is_empty().then(|| fl!("system-monitor-jobs-none")),
    }
}

const ALERT_COLUMNS: [f32; 3] = [72., 96., 0.];

fn alerts(look: &Look, answer: &Alerts, now: i64, width: f32) -> Table {
    let theme = look.theme;
    let room = room(look, width, &ALERT_COLUMNS);
    let rows = answer.list.iter().enumerate().map(|(index, alert)| {
        let active = alert.state == bedside_client::proto::alerts::State::Active;
        row(
            vec![
                div()
                    .text_color(rgb(if active {
                        theme.ink(theme.palette[1])
                    } else {
                        theme.muted
                    }))
                    .child(if active {
                        fl!("system-monitor-alert-active")
                    } else {
                        fl!("system-monitor-alert-cleared")
                    })
                    .into_any_element(),
                mono(look, crate::ago::text(crate::ago::since(alert.since, now))),
                last(
                    look,
                    if alert.msg.is_empty() {
                        &alert.rule
                    } else {
                        &alert.msg
                    },
                    room,
                    "alerts", // i18n: data
                    index,
                ),
            ],
            &ALERT_COLUMNS,
        )
    });
    Table {
        head: None,
        rows: rows.collect(),
        empty: answer
            .list
            .is_empty()
            .then(|| fl!("system-monitor-alerts-none")),
    }
}
