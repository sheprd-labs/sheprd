//! A bedside host's page below its header: the graph sections, then its
//! top processes (sorted by CPU or memory, a click on the column away),
//! listening ports, coding agents, running jobs and alerts. A table shows
//! only for a daemon that serves it; until its first answer it says it is
//! reading, and a failed answer shows why in its place.

use super::{Page, Span, feed::Part, format, sections};
use crate::{
    SheprdWindow,
    browser::{Slot, TabId},
    devices_overview::Look,
    i18n::fl,
    system_load::bedside::records::{Agent, AgentState, Job},
};
use bedside_client::{Listening, Processes, SortKey, proto::alerts::Alerts};
use gpui::{prelude::*, *};

/// Rows a table shows at most.
const ROWS: usize = 25;

pub(super) fn bedside_body(
    look: &Look,
    page: &Page,
    slot: Slot,
    id: TabId,
    cx: &mut Context<SheprdWindow>,
) -> Div {
    let data = &page.data;
    let Some(glance) = &data.glance else {
        return div();
    };
    let info = &glance.info;
    let graphs = if data.has(page.span) {
        let energy = data
            .catalog()
            .and_then(|catalog| data.charts.energy(catalog));
        sections::sections(look, &data.charts, glance, energy, slot)
    } else {
        vec![note(
            look,
            reading(data.errors.get(&Part::History), page.span),
        )]
    };
    let now = bedside_client::proto::unix_secs(std::time::SystemTime::now());
    div()
        .flex()
        .flex_col()
        .gap_5()
        .when(data.unlinked, |body| {
            body.child(note(look, fl!("system-monitor-unlinked")))
        })
        .children(graphs)
        .when(info.serves_procs(), |body| {
            body.child(table(
                look,
                slot,
                "processes", // i18n: data
                fl!("system-monitor-processes"),
                data.processes
                    .as_ref()
                    .map(|answer| processes(look, answer, page.sort, id, cx)),
                data.errors.get(&Part::Processes),
            ))
        })
        // Every protocol 4 daemon lists its listening sockets.
        .child(table(
            look,
            slot,
            "ports", // i18n: data
            fl!("system-monitor-ports"),
            data.listening.as_ref().map(|answer| ports(look, answer)),
            data.errors.get(&Part::Listening),
        ))
        .when(info.serves_agents(), |body| {
            body.child(table(
                look,
                slot,
                "agents", // i18n: data
                fl!("system-monitor-agents"),
                data.agents
                    .as_deref()
                    .map(|answer| agents(look, answer, now)),
                data.errors.get(&Part::Agents),
            ))
        })
        .when(info.tracks_jobs(), |body| {
            body.child(table(
                look,
                slot,
                "jobs", // i18n: data
                fl!("system-monitor-jobs"),
                data.jobs.as_deref().map(|answer| jobs(look, answer, now)),
                data.errors.get(&Part::Jobs),
            ))
        })
        .when(info.serves_alerts(), |body| {
            body.child(table(
                look,
                slot,
                "alerts", // i18n: data
                fl!("system-monitor-alerts"),
                data.alerts.as_ref().map(|answer| alerts(look, answer, now)),
                data.errors.get(&Part::Alerts),
            ))
        })
}

/// "Reading…", or why the last answer failed.
fn reading(error: Option<&String>, span: Span) -> String {
    match error {
        Some(error) => fl!("system-monitor-failed", error = error.as_str()),
        None => fl!("system-monitor-reading-span", span = span.label()),
    }
}

fn note(look: &Look, text: String) -> Div {
    look.panel()
        .p_4()
        .text_color(rgb(look.theme.subtext()))
        .child(text)
}

/// A titled table, its rows once answered, else why not.
fn table(
    look: &Look,
    slot: Slot,
    key: &str,
    title: String,
    rows: Option<Div>,
    error: Option<&String>,
) -> Div {
    let selector = slot.selector(&format!("system-monitor-{key}")); // i18n: data
    let missing = rows.is_none();
    div()
        .debug_selector(move || selector.clone())
        .flex()
        .flex_col()
        .gap_2()
        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
        .child(
            look.panel()
                .p_3()
                .flex()
                .flex_col()
                .gap_1()
                .text_size(look.small())
                .children(error.map(|error| {
                    div()
                        .text_color(rgb(look.theme.ink(look.theme.palette[1])))
                        .child(fl!("system-monitor-failed", error = error.as_str()))
                }))
                .when(missing && error.is_none(), |panel| {
                    panel.child(
                        div()
                            .text_color(rgb(look.theme.muted))
                            .child(fl!("system-monitor-reading")),
                    )
                })
                .children(rows),
        )
}

/// One row of cells, each `widths[i]` wide; the last takes the rest.
fn row(cells: Vec<AnyElement>, widths: &[f32]) -> Div {
    let last = cells.len().saturating_sub(1);
    div()
        .flex()
        .items_center()
        .gap_2()
        .children(cells.into_iter().enumerate().map(|(index, cell)| {
            let column = div().min_w_0().truncate().child(cell);
            match widths.get(index) {
                Some(width) if index < last => column.flex_none().w(px(*width)),
                _ => column.flex_1(),
            }
        }))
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

const PROCESS_COLUMNS: [f32; 5] = [64., 72., 80., 120., 0.];

fn processes(
    look: &Look,
    answer: &Processes,
    sort: SortKey,
    id: TabId,
    cx: &mut Context<SheprdWindow>,
) -> Div {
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
    let rows = answer.processes.iter().take(ROWS).map(|process| {
        row(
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
                text(match &process.args {
                    Some(args) if !args.is_empty() => args.clone(),
                    _ => process.name.clone(),
                }),
            ],
            &PROCESS_COLUMNS,
        )
    });
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(row(
            vec![
                head(look, fl!("system-monitor-column-pid")),
                sorter(SortKey::Cpu, fl!("system-monitor-column-cpu")),
                sorter(SortKey::Mem, fl!("system-monitor-column-memory")),
                head(look, fl!("system-monitor-column-user")),
                head(look, fl!("system-monitor-column-command")),
            ],
            &PROCESS_COLUMNS,
        ))
        .children(rows)
}

const PORT_COLUMNS: [f32; 4] = [56., 200., 64., 0.];

fn ports(look: &Look, answer: &Listening) -> Div {
    let rows = answer.listeners.iter().take(ROWS).map(|listener| {
        row(
            vec![
                mono(look, listener.proto.name().to_owned()),
                mono(look, format!("{}:{}", listener.addr, listener.port)), // i18n: data
                mono(
                    look,
                    listener.pid.map(|pid| pid.to_string()).unwrap_or_default(),
                ),
                text(listener.name.clone()),
            ],
            &PORT_COLUMNS,
        )
    });
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(row(
            vec![
                head(look, fl!("system-monitor-column-protocol")),
                head(look, fl!("system-monitor-column-address")),
                head(look, fl!("system-monitor-column-pid")),
                head(look, fl!("system-monitor-column-program")),
            ],
            &PORT_COLUMNS,
        ))
        .children(rows)
        .when(answer.listeners.is_empty(), |table| {
            table.child(fl!("system-monitor-ports-none"))
        })
}

const AGENT_COLUMNS: [f32; 5] = [80., 80., 72., 80., 0.];

fn agents(look: &Look, answer: &[Agent], now: i64) -> Div {
    let rows = answer.iter().take(ROWS).map(|agent| {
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
                text(doing),
            ],
            &AGENT_COLUMNS,
        )
    });
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(row(
            vec![
                head(look, fl!("system-monitor-column-agent")),
                head(look, fl!("system-monitor-column-state")),
                head(look, fl!("system-monitor-column-cpu")),
                head(look, fl!("system-monitor-column-started")),
                head(look, fl!("system-monitor-column-doing")),
            ],
            &AGENT_COLUMNS,
        ))
        .children(rows)
        .when(answer.is_empty(), |table| {
            table.child(fl!("system-monitor-agents-none"))
        })
}

const JOB_COLUMNS: [f32; 4] = [72., 80., 80., 0.];

fn jobs(look: &Look, answer: &[Job], now: i64) -> Div {
    let rows = answer.iter().take(ROWS).map(|job| {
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
                text(job.name().to_owned()),
            ],
            &JOB_COLUMNS,
        )
    });
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(row(
            vec![
                head(look, fl!("system-monitor-column-cpu")),
                head(look, fl!("system-monitor-column-memory")),
                head(look, fl!("system-monitor-column-started")),
                head(look, fl!("system-monitor-column-job")),
            ],
            &JOB_COLUMNS,
        ))
        .children(rows)
        .when(answer.is_empty(), |table| {
            table.child(fl!("system-monitor-jobs-none"))
        })
}

const ALERT_COLUMNS: [f32; 3] = [72., 96., 0.];

fn alerts(look: &Look, answer: &Alerts, now: i64) -> Div {
    let theme = look.theme;
    let rows = answer.list.iter().take(ROWS).map(|alert| {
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
                text(if alert.msg.is_empty() {
                    alert.rule.clone()
                } else {
                    alert.msg.clone()
                }),
            ],
            &ALERT_COLUMNS,
        )
    });
    div()
        .flex()
        .flex_col()
        .gap_1()
        .children(rows)
        .when(answer.list.is_empty(), |table| {
            table.child(fl!("system-monitor-alerts-none"))
        })
}
