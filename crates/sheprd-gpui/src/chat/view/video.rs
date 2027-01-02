//! A video an agent sent: a frame of it with a play button, its name, its
//! length and its size. Pressed, it plays in place.

use super::loading::spinner;
use crate::{
    SheprdWindow,
    automations::format::bytes,
    chat::{
        video::{Card, Progress, Remote, clock},
        visual::{Shown, Source, VisualId, Visuals},
    },
    config::corners,
    i18n::fl,
    window::FileLink,
};
use gpui::{prelude::*, *};

/// Widest and tallest the picture is drawn; a portrait one keeps bars at its
/// sides.
const WIDTH: f32 = 560.;
const TALLEST: f32 = 420.;
/// Width over height before a frame says otherwise.
const ASPECT: f32 = 16. / 9.;
const DISC: f32 = 52.;

impl SheprdWindow {
    pub(super) fn render_chat_video(
        &self,
        (id, card): (VisualId, Card),
        title: AnyElement,
        visuals: &Visuals,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = &self.theme;
        let videos = &self.chats.videos;
        if !card.is_local() {
            videos.want(&card);
        }
        let link = self.chat_video_link(&card);
        if let Some(link) = &link
            && cfg!(any(target_os = "macos", target_os = "linux"))
        {
            visuals.request_visible(id, Source::Thumbnail(link.clone()));
        }
        let poster = match visuals.shown(id) {
            Shown::Ready(drawn) => Some(drawn),
            Shown::Pending | Shown::Failed(_) => None,
        };
        let facts = visuals.video_facts(id);
        let remote = videos.remote(&card);
        let progress = videos.progress(&card);
        let busy = videos.opening(&card)
            || matches!(remote, Some(Remote::Fetching))
            || progress.as_ref().is_some_and(|now| now.frame.is_none());
        let aspect = poster.map_or(ASPECT, |drawn| drawn.width / drawn.height.max(1.));
        let height = (WIDTH / aspect).min(TALLEST);
        let playing = progress.as_ref().is_some_and(|now| now.playing);

        let picture = match (progress.as_ref().and_then(|now| now.frame.clone()), poster) {
            #[cfg(target_os = "macos")]
            (Some(frame), _) => Some(
                surface(frame)
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .into_any_element(),
            ),
            (_, Some(drawn)) => Some(
                img(drawn.texture.clone())
                    .debug_selector(|| "chat-video-poster".into())
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .into_any_element(),
            ),
            _ => None,
        };
        let disc = (!playing).then(|| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .debug_selector(|| "chat-video-disc".into())
                        .size(px(DISC))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(rgba((theme.surface << 8) | 0xeb))
                        .shadow_md()
                        .child(if busy {
                            spinner(20., theme.foreground).into_any_element()
                        } else {
                            crate::icons::icon("icons/play.svg", 22., theme.foreground)
                        }),
                )
        });
        let length = facts
            .and_then(|facts| facts.length)
            .filter(|_| progress.is_none())
            .map(|length| {
                div()
                    .debug_selector(|| "chat-video-length".into())
                    .absolute()
                    .top(px(8.))
                    .right(px(8.))
                    .px(px(7.))
                    .py(px(2.))
                    .rounded(px(corners::SMALL))
                    .bg(rgba((theme.surface << 8) | 0xeb))
                    .text_size(self.chat_small_text())
                    .text_color(rgb(theme.foreground))
                    .child(clock(length.as_secs_f64()))
            });
        let pressed = card.clone();
        let screen = div()
            .id("chat-video-screen")
            .debug_selector(|| "chat-video-screen".into())
            .role(Role::Button)
            .aria_label(if playing {
                fl!("chat-video-pause")
            } else {
                fl!("chat-video-play")
            })
            .relative()
            .w_full()
            .h(px(height))
            .bg(if picture.is_some() {
                black()
            } else {
                rgb(theme.surface).into()
            })
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_chat_video(&pressed, cx);
            }))
            .children(picture)
            .children(length)
            .children(disc);

        let status = match remote {
            _ if progress.is_some() => None,
            Some(Remote::Failed(error)) => Some(error.clone()),
            Some(Remote::Fetching) => Some(fl!("chat-video-loading")),
            Some(Remote::Large(size)) => Some(bytes(*size)),
            Some(Remote::Unknown(_)) => Some(fl!("chat-file-on-host")),
            Some(Remote::Here(_)) | None => facts.map(|facts| bytes(facts.bytes)),
        };
        let foot = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .py(px(6.))
            .bg(rgb(theme.surface))
            .text_size(self.chat_small_text())
            .text_color(rgb(theme.subtext()))
            .map(|foot| match progress {
                Some(now) => foot.child(self.chat_video_track(card.clone(), &now, cx)),
                None => foot.child(
                    div()
                        .debug_selector(|| "chat-video-status".into())
                        .flex_1()
                        .min_w_0()
                        .children(status),
                ),
            })
            .children(link.map(|link| self.chat_video_actions(link, card.is_local(), cx)));
        div()
            .debug_selector(|| "chat-video-card".into())
            .w(px(WIDTH))
            .max_w_full()
            .self_start()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(corners::CONTROL))
            .border_1()
            .border_color(rgb(theme.active))
            .child(
                div()
                    .px(px(10.))
                    .py(px(6.))
                    .bg(rgb(theme.surface))
                    .child(title),
            )
            .child(screen)
            .child(foot)
            .into_any_element()
    }

    /// How far it is, and a bar to move along it.
    fn chat_video_track(&self, card: Card, now: &Progress, cx: &mut Context<Self>) -> Div {
        let theme = &self.theme;
        let whole = now.whole.unwrap_or(0.);
        let part = if whole > 0. {
            (now.at / whole).clamp(0., 1.) as f32
        } else {
            0.
        };
        let bar = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        let (placed, pressed) = (bar.clone(), card.clone());
        let at = |bar: Bounds<Pixels>, x: Pixels| {
            f64::from(f32::from(x - bar.left()) / f32::from(bar.size.width).max(1.))
        };
        let moved = bar.clone();
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .debug_selector(|| "chat-video-time".into())
                    .flex_none()
                    .child(match now.whole {
                        Some(whole) => format!("{} / {}", clock(now.at), clock(whole)),
                        None => clock(now.at),
                    }),
            )
            .child(
                div()
                    .id("chat-video-track")
                    .debug_selector(|| "chat-video-track".into())
                    .role(Role::Slider)
                    .aria_label(fl!("chat-video-seek"))
                    .relative()
                    .flex_1()
                    .min_w(px(40.))
                    .h(px(18.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .child(
                        canvas(move |bounds, _, _| placed.set(bounds), |_, (), _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(4.))
                            .rounded_full()
                            .bg(rgb(theme.active))
                            .child(
                                div()
                                    .w(relative(part))
                                    .h_full()
                                    .rounded_full()
                                    .bg(rgb(theme.primary())),
                            ),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.seek_chat_video(&pressed, at(bar.get(), event.position.x), cx);
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                        if event.pressed_button == Some(MouseButton::Left) {
                            cx.stop_propagation();
                            this.seek_chat_video(&card, at(moved.get(), event.position.x), cx);
                        }
                    })),
            )
    }

    /// What else can be done with the file, which is on this computer.
    fn chat_video_actions(&self, link: FileLink, own: bool, cx: &mut Context<Self>) -> Div {
        type Act = fn(&mut SheprdWindow, FileLink, &mut Context<SheprdWindow>);
        let open: Act = |this, link, cx| {
            this.chats.videos.stop();
            this.open_file_link(link, false, cx);
        };
        let actions: [(&'static str, &'static str, String, Act); 4] = [
            (
                "chat-file-external",
                "icons/external.svg",
                fl!("chat-file-outside"),
                open,
            ),
            (
                "chat-file-reveal",
                "icons/eye.svg",
                super::files::reveal_label(),
                Self::reveal_file_link,
            ),
            (
                "chat-file-download",
                "icons/download.svg",
                fl!("chat-file-download"),
                Self::download_file_link,
            ),
            (
                "chat-file-copy",
                "icons/copy.svg",
                fl!("chat-file-copy"),
                Self::copy_file_link,
            ),
        ];
        div().flex_none().flex().gap(px(2.)).children(
            actions
                .into_iter()
                // A fetched copy's folder is the library's own.
                .filter(|(id, ..)| own || *id != "chat-file-reveal")
                .map(|(id, icon, label, act)| {
                    let link = link.clone();
                    self.inline_visual_action(id, id, icon, label.clone())
                        .tooltip(self.chat_hint(label))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            act(this, link.clone(), cx);
                        }))
                }),
        )
    }
}
