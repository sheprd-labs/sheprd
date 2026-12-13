//! Drawing a monitor tab: one header line with the device, what it is, its
//! load and the span picker, then a bedside host's panels placed for the
//! tab's size (`body`), or, for a host without bedside, what Sheprd samples
//! itself and a note on what bedside adds. Everything is read from state
//! the tick prepared; the tab's size is measured as it paints and places
//! the panels on the next frame.

use super::{Page, Span};
use crate::{
    SheprdWindow,
    browser::{Slot, Tab, TabId},
    config::status_bar::Detail,
    devices_overview::Look,
    fonts::StyledFont,
    i18n::fl,
    system_load::Reading,
};
use gpui::{prelude::*, *};

impl SheprdWindow {
    /// A monitor tab, drawn in `slot` where a page would be.
    pub(crate) fn render_system_monitor_tab(
        &mut self,
        slot: Slot,
        tab: &Tab,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = tab.id;
        let Some(page) = self.system_monitor.pages.get_mut(&id) else {
            return div()
                .id(SharedString::from(slot.selector("system-monitor-loading")))
                .size_full()
                .into_any_element();
        };
        // Its reader asks only while it is drawn.
        page.drawn = Some(std::time::Instant::now());
        let Some(page) = self.system_monitor.pages.get(&id) else {
            return div().into_any_element();
        };
        let look = self.overview_look(cx);
        let host = self.monitored_host(&page.endpoint);
        let reading = host.as_ref().and_then(|host| self.system_load.get(host));
        let label = self
            .endpoints
            .iter()
            .find(|device| device.id == page.endpoint)
            .map(|device| device.label.clone())
            .unwrap_or_else(|| page.endpoint.clone());
        let focus = page.focus.clone();
        let measured = page.size.clone();
        let tab_size = page.size.get().unwrap_or(size(px(1200.), px(800.)));
        div()
            .id(SharedString::from(slot.selector("system-monitor-tab")))
            .debug_selector(move || slot.selector("system-monitor-tab"))
            .relative()
            .size_full()
            .min_w_0()
            .track_focus(&focus)
            .bg(rgb(look.theme.background))
            .text_color(rgb(look.theme.foreground))
            .text_font(look.ui)
            .text_size(px(look.ui.size))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |_, _, window, cx| window.focus(&focus, cx)),
            )
            .child(
                canvas(
                    move |bounds, window, _| {
                        if measured.get() != Some(bounds.size) {
                            measured.set(Some(bounds.size));
                            window.refresh();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .id(SharedString::from(slot.selector("system-monitor-scroll")))
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&page.scroll)
                    .child(
                        div()
                            .px_2()
                            .pt_1()
                            .pb_2()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(header(&look, page, &label, reading, slot, id, cx))
                            .child(body(&look, page, reading, tab_size, slot, id, cx)),
                    ),
            )
            .into_any_element()
    }
}

#[allow(clippy::too_many_arguments)]
fn header(
    look: &Look,
    page: &Page,
    label: &str,
    reading: Option<&Reading>,
    slot: Slot,
    id: TabId,
    cx: &mut Context<SheprdWindow>,
) -> Div {
    let about = about(page, reading);
    div()
        .debug_selector(move || slot.selector("system-monitor-header"))
        .flex()
        .flex_wrap()
        .flex_none()
        .items_center()
        .gap_3()
        .min_h(px(26.))
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .child(fl!("system-monitor-title", host = label)),
        )
        .children(about.map(|about| look.mono(about).min_w_0()))
        .child(div().flex_1())
        .when(reading.is_some_and(bedside), |row| {
            row.child(spans(look, page, slot, id, cx))
        })
}

/// Whether the host is read through bedside, so it has history.
fn bedside(reading: &Reading) -> bool {
    #[cfg(feature = "bedside")]
    return reading.glance().is_some();
    #[cfg(not(feature = "bedside"))]
    {
        let _ = reading;
        false
    }
}

/// What the host is: its system, processor, cores, uptime, load and
/// bedside's version, as far as known.
fn about(page: &Page, reading: Option<&Reading>) -> Option<String> {
    #[cfg(feature = "bedside")]
    if let Some(glance) = &page.data.glance {
        let summary = super::summary::Summary::of(glance);
        let about = super::tip::about(&summary, glance.info.get("version"));
        return Some(match summary.load {
            Some([one, five, fifteen]) => fl!(
                "system-monitor-about-load",
                about = about,
                one = format!("{one:.2}"),
                five = format!("{five:.2}"),
                fifteen = format!("{fifteen:.2}")
            ),
            None => about,
        });
    }
    #[cfg(not(feature = "bedside"))]
    let _ = page;
    let sample = reading?.latest()?;
    let cores = sample.cores.unwrap_or_default();
    Some(match sample.uptime {
        Some(up) => fl!(
            "system-monitor-about-sampled",
            cores = cores,
            uptime = crate::system_load::uptime(up)
        ),
        None => fl!("system-monitor-about-cores", cores = cores),
    })
}

/// The span picker: one button per span, the shown one pressed. A press
/// shows the span at once, its graphs as soon as its history is read.
fn spans(look: &Look, page: &Page, slot: Slot, id: TabId, cx: &mut Context<SheprdWindow>) -> Div {
    let theme = look.theme;
    div()
        .flex()
        .flex_none()
        .rounded(px(crate::config::corners::CONTROL))
        .border_1()
        .border_color(rgb(theme.active))
        .overflow_hidden()
        .children(Span::ALL.into_iter().map(|span| {
            let shown = page.span == span;
            let selector = slot.selector(&format!("system-monitor-span-{}", span.key()));
            div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector.clone())
                .role(Role::Button)
                .aria_label(span.label())
                .px_2()
                .text_size(look.small())
                .cursor_pointer()
                .when(shown, |button| {
                    button
                        .bg(rgb(theme.active))
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when(!shown, |button| {
                    button.hover(|style| style.bg(rgb(theme.surface)))
                })
                .child(span.label())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(page) = this.system_monitor.pages.get_mut(&id) {
                        page.span = span;
                        #[cfg(feature = "bedside")]
                        page.data.shape(span);
                    }
                    cx.notify();
                }))
        }))
}

#[allow(clippy::too_many_arguments)]
fn body(
    look: &Look,
    page: &Page,
    reading: Option<&Reading>,
    size: Size<Pixels>,
    slot: Slot,
    id: TabId,
    cx: &mut Context<SheprdWindow>,
) -> AnyElement {
    #[cfg(feature = "bedside")]
    if reading.is_some_and(bedside) {
        return super::body::bedside_body(look, page, size, slot, id, cx).into_any_element();
    }
    #[cfg(not(feature = "bedside"))]
    let _ = (page, id, cx, size);
    sampled(look, reading, slot).into_any_element()
}

/// A host without bedside: Sheprd's own sample of it, as the status bar
/// shows it, and what bedside would add.
fn sampled(look: &Look, reading: Option<&Reading>, slot: Slot) -> Div {
    let theme = look.theme;
    let lines = reading.and_then(|reading| {
        reading.latest()?;
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(crate::system_load::line(
                    reading,
                    theme,
                    None,
                    Detail::Detailed,
                ))
                .children(crate::system_load::gpu_line(
                    reading,
                    theme,
                    None,
                    Detail::Detailed,
                ))
                .children(crate::system_load::disk_line(
                    reading,
                    theme,
                    None,
                    Detail::Detailed,
                )),
        )
    });
    let waiting = lines.is_none();
    look.panel()
        .debug_selector(move || slot.selector("system-monitor-sampled"))
        .p_4()
        .flex()
        .flex_col()
        .gap_3()
        .children(lines)
        .when(waiting, |panel| {
            panel.child(
                div()
                    .text_color(rgb(theme.muted))
                    .child(fl!("system-monitor-waiting")),
            )
        })
        .child(
            div()
                .debug_selector(move || slot.selector("system-monitor-no-bedside"))
                .text_color(rgb(theme.subtext()))
                .child(fl!("system-monitor-no-bedside")),
        )
}
