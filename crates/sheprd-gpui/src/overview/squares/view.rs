//! Drawing the squares, or their counts in a narrow bar, and the line
//! beside them.
// i18n: migrated

use super::{Line, Measured, Phase, Square, fits, panel::MARGIN};
use crate::{
    SheprdWindow,
    agent_answers::Request,
    config::{Theme, corners, mix},
    direction::Logical,
    i18n::{Localize, fl},
    motion,
    overview::Pick,
    window::{Flash, chrome_focus::Region},
};
use gpui::{prelude::*, *};
use std::time::{Duration, Instant};

const WIDTH: f32 = 7.;
const GAP: f32 = 2.;
/// Extra room between two devices.
const HOST_GAP: f32 = 6.;
/// How tall a square is; one that needs the user stands up, so color is
/// not all that tells it apart.
const HEIGHT: f32 = 9.;
const TALL: f32 = 16.;
/// The share of the bar squares may take before they fold into counts.
const MOST: f32 = 0.35;
/// What the line keeps of a full bar before other items leave for the shelf.
const LINE_ROOM: f32 = 60.;
const CALL_ROOM: f32 = 260.;
/// What a host's bar keeps for its own items, the shelf's button at least,
/// beside the squares and a question.
const BAR_REST: f32 = 110.;
/// The share of the bar a question may keep, so it can be answered there.
const QUESTION_MOST: f32 = 0.65;
/// The widest the folded squares get: three counts of two digits.
const FOLDED: f32 = 130.;
/// What a host's layout leaves before the question.
pub(crate) const QUESTION_PADDING: f32 = 8.;
const LINE_GAP: f32 = 8.;
const NAME_MOST: f32 = 200.;
const BUTTON_PADDING: f32 = 7.;
const PULSE: Duration = Duration::from_millis(1800);

pub(super) fn color(phase: Phase, theme: &Theme) -> u32 {
    match phase {
        Phase::Idle => mix(theme.surface, theme.foreground, 16),
        Phase::Working => theme.ink(theme.palette[3]),
        Phase::Finished => theme.ink(theme.palette[4]),
        Phase::Needs => theme.ink(theme.palette[1]),
    }
}

pub(super) fn dot(phase: Phase, theme: &Theme) -> Div {
    div()
        .flex_none()
        .size(px(8.))
        .rounded_full()
        .bg(rgb(color(phase, theme)))
}

/// One agent's square.
fn mark(phase: Phase, theme: &Theme) -> Div {
    div()
        .flex_none()
        .w(px(WIDTH))
        .h(px(if phase == Phase::Needs { TALL } else { HEIGHT }))
        .rounded(px(2.))
        .bg(rgb(color(phase, theme)))
}

/// The squares of a few made-up agents, for Settings' preview of the bar.
pub(crate) fn sample(theme: &Theme) -> Div {
    use Phase::{Finished, Idle, Needs, Working};
    div()
        .row()
        .items_center()
        .gap(px(GAP))
        .children([Working, Idle, Finished, Idle, Needs, Working, Idle].map(|p| mark(p, theme)))
}

fn state_words(phase: Phase) -> String {
    match phase {
        Phase::Idle => fl!("squares-idle"),
        Phase::Working => fl!("squares-working"),
        Phase::Finished => fl!("squares-finished"),
        Phase::Needs => fl!("squares-needs"),
    }
}

impl SheprdWindow {
    /// What the line keeps while other items could still leave the bar: a
    /// question all of it, up to a share of the bar.
    pub(crate) fn squares_line_room(&self, bar: Pixels) -> Pixels {
        match &self.overview.squares.line {
            Line::Quiet | Line::Working(_) => px(LINE_ROOM),
            Line::Needs {
                request: Some(request),
                given: None,
                ..
            } if fits(request) => {
                let whole = self.overview.squares.measured.get().whole;
                whole.clamp(px(CALL_ROOM), (bar * QUESTION_MOST).max(px(CALL_ROOM)))
            }
            Line::Finished { .. } | Line::Needs { .. } => px(CALL_ROOM),
        }
    }

    /// What the window's own question takes of a host's bar, where only it
    /// gives way: one too long to answer there still says what it is about.
    pub(super) fn squares_question_room(&self, bar: Pixels) -> Pixels {
        let asks = self
            .squares_line_room(bar)
            .max(match &self.overview.squares.line {
                Line::Needs {
                    request: Some(request),
                    given: None,
                    ..
                } if !fits(request) => bar * 0.4,
                // The answer on its way, and Undo.
                Line::Needs { given: Some(_), .. } => bar * 0.4,
                _ => px(0.),
            });
        // Room before it, and as much for a wait that grows a digit.
        (asks + px(QUESTION_PADDING * 2.)).min(self.hosted_line_room(bar))
    }

    /// The most a host's layout has for what it draws beside the squares.
    pub(super) fn hosted_line_room(&self, bar: Pixels) -> Pixels {
        (bar - self.squares_width(bar) - px(BAR_REST)).max(px(0.))
    }

    /// The squares side by side, unfolded.
    fn squares_whole(&self) -> Pixels {
        let squares = &self.overview.squares.squares;
        let hosts = squares
            .windows(2)
            .filter(|pair| pair[0].row.endpoint != pair[1].row.endpoint)
            .count();
        px(squares.len() as f32 * (WIDTH + GAP) + hosts as f32 * HOST_GAP)
    }

    /// The squares as they show: folded, a count for each state at most.
    fn squares_width(&self, bar: Pixels) -> Pixels {
        if self.squares_fold(bar) {
            px(FOLDED)
        } else {
            self.squares_whole()
        }
    }

    /// Whether the squares would crowd the bar, and fold into counts.
    pub(super) fn squares_fold(&self, bar: Pixels) -> bool {
        self.squares_whole() > bar * MOST
    }

    /// The squares in words, for a screen reader.
    pub(super) fn squares_label(&self) -> String {
        let squares = &self.overview.squares;
        fl!(
            "squares-label",
            needs = squares.count(Phase::Needs),
            finished = squares.count(Phase::Finished),
            working = squares.count(Phase::Working),
            idle = squares.count(Phase::Idle)
        )
    }

    /// One square in words: its agent, device and state.
    pub(super) fn square_words(&self, square: &Square) -> String {
        fl!(
            "squares-hint",
            agent = square.row.title.as_str(),
            host = square.row.host.as_str(),
            state = state_words(square.phase)
        )
    }

    /// The squares, and their list while it is open. `bar` is the bar's
    /// width, which decides whether they fold into counts.
    pub(crate) fn render_squares(
        &self,
        bar: Pixels,
        window: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.squares_shown() {
            return None;
        }
        let theme = &self.theme;
        let squares = &self.overview.squares;
        let counts = [Phase::Needs, Phase::Finished, Phase::Working, Phase::Idle]
            .map(|phase| (phase, squares.count(phase)));
        let label = self.squares_label();
        let open = squares.open;
        let strip = div()
            .id("agent-squares")
            .debug_selector(|| "agent-squares".into())
            .role(Role::Button)
            .aria_label(label)
            .map(|control| self.chrome_stop(Region::StatusBar, control))
            .relative()
            .flex_none()
            .row()
            .items_center()
            .h_full()
            .px(px(4.))
            .rounded(px(corners::CONTROL))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme.active)))
            // On press, with the state this frame drew: a press on the
            // squares also closes the list as a press outside it.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if open {
                        this.close_squares(cx);
                    } else {
                        this.open_squares(cx);
                    }
                }),
            )
            // The pointer acted on press already.
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.is_keyboard() && !this.close_squares(cx) {
                    this.open_squares(cx);
                }
            }));
        let strip = if self.squares_fold(bar) {
            strip.gap(px(8.)).children(
                counts
                    .into_iter()
                    .filter(|(phase, count)| {
                        *count > 0 && (*phase != Phase::Idle || squares.squares.len() == *count)
                    })
                    .map(|(phase, count)| {
                        div()
                            .row()
                            .items_center()
                            .gap(px(4.))
                            .child(dot(phase, theme))
                            .child(count.to_string())
                    }),
            )
        } else {
            let mut before = None;
            strip.children(squares.squares.iter().enumerate().map(|(index, square)| {
                let host = square.row.endpoint.as_str();
                let apart = before.replace(host).is_some_and(|before| before != host);
                self.square(index, square, apart, cx)
            }))
        };
        Some(
            strip
                .when(open, |strip| {
                    let list = deferred(
                        anchored()
                            .anchor(Anchor::BottomLeft)
                            .snap_to_window_with_margin(px(MARGIN))
                            .child(motion::pop_in(
                                self.squares_list(window, cx),
                                "squares-list",
                            )),
                    )
                    .with_priority(1);
                    // Hung from the strip's top, not centered as its squares.
                    strip.child(div().absolute().top_0().left_0().child(list))
                })
                .into_any_element(),
        )
    }

    /// One agent's square, in a box as tall as the bar so its tooltip is
    /// easy to reach.
    fn square(&self, index: usize, square: &Square, apart: bool, cx: &App) -> Stateful<Div> {
        let theme = &self.theme;
        let hint = self.square_words(square);
        let called = self
            .overview
            .squares
            .news
            .as_ref()
            .filter(|(pick, _)| *pick == square.pick)
            .map(|(_, at)| *at);
        let glow = color(square.phase, theme);
        let still = cx.reduce_motion();
        div()
            .id(("agent-square", index))
            .debug_selector(move || format!("agent-square-{index}"))
            .relative()
            .flex_none()
            .row()
            .items_center()
            .h_full()
            .when(apart, |square| square.ms(px(HOST_GAP)))
            .px(px(GAP / 2.))
            .when(!self.overview.squares.open, |square| {
                square.tooltip(self.square_hint(hint))
            })
            .child(mark(square.phase, theme))
            .children(called.map(|at| {
                // Three beats, then a ring that stays while the line names it.
                let ring = div()
                    .debug_selector(|| "agent-square-ring".into())
                    .absolute()
                    .left(px(GAP / 2. - 3.))
                    .right(px(GAP / 2. - 3.))
                    .top_1()
                    .bottom_1()
                    .rounded(px(corners::SMALL))
                    .border_2()
                    .border_color(rgb(glow));
                if still || cfg!(test) {
                    return ring.into_any_element();
                }
                ring.with_animation(
                    ElementId::from(SharedString::from(format!("square-ring-{index}-{at:?}"))),
                    Animation::new(motion::duration(PULSE)),
                    |ring, k| ring.opacity(0.65 + 0.35 * (k * 6. * std::f32::consts::PI).cos()),
                )
                .into_any_element()
            }))
    }

    fn square_hint(&self, text: String) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let text = SharedString::from(text);
        let (foreground, surface) = (self.theme.foreground, self.theme.surface);
        move |_, cx| {
            cx.new(|_| crate::usage::Hint {
                text: text.clone(),
                foreground,
                surface,
            })
            .into()
        }
    }

    /// The line while it is a question, for a host's layout.
    pub(crate) fn render_squares_question(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.overview
            .squares
            .line
            .is_question()
            .then(|| self.render_squares_line(cx))
            .flatten()
    }

    /// The line beside the squares; it takes the room the bar has left.
    pub(crate) fn render_squares_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.squares_shown() {
            return None;
        }
        let theme = &self.theme;
        let line = div()
            .id("squares-line")
            .debug_selector(|| "squares-line".into())
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .row()
            .items_center()
            .gap(px(LINE_GAP))
            .relative()
            .whitespace_nowrap()
            .on_hover(cx.listener(|this, hovered: &bool, _, _| {
                this.overview.squares.held = *hovered;
            }));
        let muted = rgb(theme.subtext());
        Some(match &self.overview.squares.line {
            Line::Quiet => line.into_any_element(),
            Line::Working(count) => line
                .text_color(muted)
                .child(fl!("squares-count-working", count = *count))
                .into_any_element(),
            Line::Finished { pick, title, said } => line
                .child(self.squares_name(pick, title, Phase::Finished, cx))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(muted)
                        .child(match said {
                            Some(said) => fl!("squares-said", said = said.as_str()),
                            None => fl!("squares-finished"),
                        }),
                )
                .child(self.squares_open_button(pick, fl!("squares-read"), cx))
                .into_any_element(),
            Line::Needs {
                pick,
                title,
                waiting,
                waited,
                request,
                given,
            } => {
                let several = *waiting > 1;
                let line = line
                    .when(several, |line| {
                        line.child(
                            div()
                                .flex_none()
                                .when(given.is_some(), yields)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(color(Phase::Needs, theme)))
                                .child(fl!("squares-count-needs", count = *waiting)),
                        )
                    })
                    .child(
                        self.squares_name(pick, title, Phase::Needs, cx)
                            .when(given.is_some(), yields),
                    );
                if let Some(given) = given {
                    let text = if given.held {
                        fl!("overview-answer-sending", answer = given.label.as_str())
                    } else {
                        fl!("overview-answer-sent", answer = given.label.as_str())
                    };
                    let undo = request.clone().filter(|_| given.held).map(|request| {
                        self.squares_button("squares-undo", fl!("overview-answer-undo"))
                            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                                // Not the second half of a double click.
                                if event.click_count() < 2 {
                                    this.undo_overview_answer(Some(&request), cx);
                                }
                            }))
                    });
                    return Some(
                        line.child(yields(div()).text_color(muted).child(text))
                            .children(undo)
                            .into_any_element(),
                    );
                }
                let short = request.as_deref().filter(|request| fits(request));
                // Answers cut off by the bar's end could not be pressed.
                let measured = self.overview.squares.measured.get();
                let whole = short.filter(|_| measured.whole <= measured.room);
                let asks = match request {
                    Some(request) => fl!("squares-asks", question = asked(request)),
                    None => fl!("squares-needs"),
                };
                let measure = short.map(|request| {
                    let several = several.then(|| {
                        (
                            fl!("squares-count-needs", count = *waiting),
                            fl!("squares-next"),
                        )
                    });
                    self.measure_question(title, &asks, waited.as_deref(), request, several)
                });
                line.children(measure)
                    .child(
                        div()
                            .debug_selector(|| "squares-question".into())
                            .text_color(muted)
                            // Never cut what an answer beside it allows.
                            .map(|text| match whole {
                                Some(_) => text.flex_none(),
                                None => text.min_w_0().truncate(),
                            })
                            .child(asks),
                    )
                    .children(waited.as_ref().map(|waited| {
                        div()
                            .flex_none()
                            .text_color(rgb(color(Phase::Needs, theme)))
                            .child(waited.clone())
                    }))
                    .map(|line| match whole {
                        Some(request) => line.children(self.squares_answers(request, cx)),
                        None => line.child(self.squares_open_button(pick, fl!("squares-open"), cx)),
                    })
                    .when(several, |line| {
                        let pick = pick.clone();
                        line.child(
                            self.squares_button("squares-next", fl!("squares-next"))
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.next_square(&pick, cx)),
                                ),
                        )
                    })
                    .into_any_element()
            }
        })
    }

    /// Measures, without drawing, the line with `request`'s answers beside
    /// the room it has; the next frame shows answers only when all fit.
    /// `several` is the count before the name and Next after the answers.
    fn measure_question(
        &self,
        title: &str,
        asks: &str,
        waited: Option<&str>,
        request: &Request,
        several: Option<(String, String)>,
    ) -> impl IntoElement + use<> {
        let measured = self.overview.squares.measured.clone();
        let title = title.to_owned();
        let mut bold = Vec::new();
        let mut plain = vec![asks.to_owned()];
        plain.extend(waited.map(str::to_owned));
        let mut buttons: Vec<String> = request
            .answers
            .iter()
            .map(|answer| answer.label.clone())
            .collect();
        if let Some((count, next)) = several {
            bold.push(count);
            buttons.push(next);
        }
        canvas(
            move |bounds, window, _| {
                let count = 1 + bold.len() + plain.len() + buttons.len();
                let total = |texts: &[String], weight| {
                    texts
                        .iter()
                        .map(|text| text_width(text, weight, window))
                        .fold(px(0.), |sum, width| sum + width)
                };
                let name = text_width(&title, FontWeight::SEMIBOLD, window).min(px(NAME_MOST));
                let whole = name
                    + total(&bold, FontWeight::SEMIBOLD)
                    + total(&plain, FontWeight::NORMAL)
                    + total(&buttons, FontWeight::NORMAL)
                    + px((BUTTON_PADDING + 1.) * 2. * buttons.len() as f32)
                    + px(LINE_GAP * (count - 1) as f32);
                let now = Measured {
                    room: bounds.size.width,
                    whole: whole.ceil(),
                };
                if measured.replace(now) != now {
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    /// The agent the line is about; a click shows it.
    fn squares_name(
        &self,
        pick: &Pick,
        title: &str,
        phase: Phase,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let pick = pick.clone();
        div()
            .id("squares-name")
            .debug_selector(|| "squares-name".into())
            .flex_none()
            .max_w(px(NAME_MOST))
            .truncate()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(match phase {
                Phase::Finished => color(phase, &self.theme),
                _ => self.theme.foreground,
            }))
            .cursor_pointer()
            .hover(|name| name.underline())
            .child(title.to_owned())
            .on_click(cx.listener(move |this, _, window, cx| this.open_square(&pick, window, cx)))
    }

    fn squares_open_button(
        &self,
        pick: &Pick,
        label: String,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let pick = pick.clone();
        self.squares_button("squares-open", label)
            .on_click(cx.listener(move |this, _, window, cx| this.open_square(&pick, window, cx)))
    }

    fn squares_answers(&self, request: &Request, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        // Dimmed while a press would go unheard.
        let arriving = !self.overview.squares.takes_answers(Instant::now());
        request
            .answers
            .iter()
            .enumerate()
            .map(|(index, answer)| {
                let request = request.clone();
                self.squares_button(format!("squares-answer-{index}"), answer.label.clone())
                    .when(arriving, |button| button.opacity(0.5))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.answer_square(&request, index, window, cx);
                    }))
            })
            .collect()
    }

    fn squares_button(&self, id: impl Into<SharedString>, label: String) -> Stateful<Div> {
        let theme = &self.theme;
        let id = id.into();
        let selector = id.to_string();
        div()
            .id(id)
            .debug_selector(move || selector.clone())
            .role(Role::Button)
            .aria_label(label.clone())
            .map(|control| self.chrome_stop(Region::StatusBar, control))
            .flex_none()
            .px(px(BUTTON_PADDING))
            .rounded(px(corners::SMALL))
            .border_1()
            .border_color(rgb(mix(theme.surface, theme.foreground, 20)))
            .cursor_pointer()
            .hover(|button| button.bg(rgb(theme.active)))
            .child(label)
    }

    /// Shows the agent, and leaves the list.
    pub(super) fn open_square(&mut self, pick: &Pick, window: &mut Window, cx: &mut Context<Self>) {
        self.close_squares(cx);
        let Some(row) = self.overview.squares.find(pick).map(|s| s.row.clone()) else {
            return;
        };
        self.overview.squares.held = false;
        self.overview.squares.news = None;
        self.open_overview_row(&row, window, cx);
        // It came from the bar, so there is no page to go back to.
        self.activity.return_to = None;
    }

    /// Steps the line to the agent waiting after `pick`.
    pub(super) fn next_square(&mut self, pick: &Pick, cx: &mut Context<Self>) {
        let squares = &mut self.overview.squares;
        let waiting: Vec<Pick> = squares.waiting().iter().map(|s| s.pick.clone()).collect();
        if waiting.is_empty() {
            return;
        }
        let at = waiting.iter().position(|each| each == pick);
        squares.chosen = Some(waiting[at.map_or(0, |at| (at + 1) % waiting.len())].clone());
        squares.news = None;
        // The pointer is still on the line, which would keep this agent.
        squares.line = Line::Quiet;
        self.tick_squares(std::time::SystemTime::now(), cx);
        cx.notify();
    }

    /// Gives answer `index` to the very `request` the line showed. When its
    /// chat moved on, nothing is sent and the line says what it asks now.
    fn answer_square(
        &mut self,
        request: &Request,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.overview.squares.takes_answers(Instant::now()) {
            return;
        }
        match self.give_answer(request, index, cx) {
            Ok(true) => self.tick_squares(std::time::SystemTime::now(), cx),
            Ok(false) => {
                if let Some(pick) = self.overview.squares.line.pick().cloned() {
                    self.open_square(&pick, window, cx);
                }
            }
            Err(error) => self.show_flash(Flash::warning(error.localize()), cx),
        }
        cx.notify();
    }
}

/// Lets a text give way, so Undo beside it stays in reach.
fn yields<E: Styled>(text: E) -> E {
    text.flex_shrink(1.).min_w_0().truncate()
}

/// How wide `text` draws in the style around the element being laid out.
fn text_width(text: &str, weight: FontWeight, window: &Window) -> Pixels {
    let style = window.text_style();
    let mut run = style.to_run(text.len());
    run.font.weight = weight;
    let size = style.font_size.to_pixels(window.rem_size());
    let text = SharedString::from(text.replace('\n', " "));
    window
        .text_system()
        .shape_line(text, size, &[run], None)
        .width
}

/// What `request` asks on one line, with what it would run.
fn asked(request: &Request) -> String {
    let text = request.text.replace('\n', " ");
    match &request.detail {
        Some(detail) => format!("{text} · {}", detail.replace('\n', " ")),
        None => text,
    }
}
