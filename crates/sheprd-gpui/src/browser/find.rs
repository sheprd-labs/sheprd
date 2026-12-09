//! Mac browser Find uses WebKit's page search and the app's shared find bar.

use super::TabId;
use crate::{
    SheprdWindow,
    controls::Command,
    find::{Step, bar},
    i18n::fl,
    search_input::{Changed, SearchInput},
};
use block2::RcBlock;
use gpui::{prelude::*, *};
use objc2::MainThreadMarker;
use objc2_foundation::NSString;
use objc2_web_kit::{WKFindConfiguration, WKFindResult};
use std::{cell::Cell, ptr::NonNull, rc::Rc};
use wry::WebViewExtMacOS as _;

pub(super) struct PageFind {
    pub(super) tab: TabId,
    input: Entity<SearchInput>,
    found: Option<bool>,
    pending: Option<Rc<Cell<Option<bool>>>>,
    _changed: Subscription,
}

impl SheprdWindow {
    pub(crate) fn browser_find_command(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !matches!(
            command,
            Command::Find | Command::FindNext | Command::FindPrevious
        ) {
            return false;
        }
        let typing_in_find = self.browser.find.as_ref().filter(|find| {
            find.input.read(cx).focus.is_focused(window)
                && self.browser.pages.keyboard_page().is_none()
        });
        let Some(tab) = typing_in_find.map(|find| find.tab).or_else(|| {
            self.zoomed_tab(cx)
                .filter(|tab| !tab.place.is_editor())
                .map(|tab| tab.id)
        }) else {
            return false;
        };
        if let Some(find) = self.browser.find.as_ref().filter(|find| find.tab == tab) {
            match command {
                Command::Find => {
                    self.browser.pages.blur(tab);
                    focus_query(&find.input, window, cx);
                }
                Command::FindNext => self.search_browser_page(false, cx),
                Command::FindPrevious => self.search_browser_page(true, cx),
                _ => {}
            }
        } else {
            let input = cx.new(SearchInput::new);
            input.update(cx, |input, cx| {
                input.set_placeholder_with(|| fl!("window-find-placeholder"), cx);
                input.set_appearance(self.config.ui.clone(), self.theme.clone(), cx);
            });
            let changed = cx.subscribe(&input, |this, _, _: &Changed, cx| {
                this.search_browser_page(false, cx);
            });
            self.browser.pages.blur(tab);
            focus_query(&input, window, cx);
            self.browser.find = Some(PageFind {
                tab,
                input,
                found: None,
                pending: None,
                _changed: changed,
            });
            cx.notify();
        }
        true
    }

    pub(super) fn refresh_browser_find(&mut self, tab: TabId, cx: &mut Context<Self>) {
        if self
            .browser
            .find
            .as_ref()
            .is_some_and(|find| find.tab == tab)
        {
            self.search_browser_page(false, cx);
        }
    }

    fn search_browser_page(&mut self, backwards: bool, cx: &mut Context<Self>) {
        let Some(find) = &mut self.browser.find else {
            return;
        };
        let query = find.input.read(cx).text();
        find.found = None;
        find.pending = self
            .browser
            .pages
            .page(find.tab)
            .and_then(|page| page.web())
            .and_then(|web| find_in_webkit(web, query, backwards))
            .filter(|_| !query.is_empty());
        cx.notify();
    }

    pub(super) fn poll_browser_find(&mut self, cx: &mut Context<Self>) {
        if let Some(find) = &mut self.browser.find
            && let Some(found) = find.pending.as_ref().and_then(|pending| pending.take())
        {
            find.pending = None;
            find.found = Some(found);
            cx.notify();
        }
    }

    fn browser_find_action(
        &mut self,
        action: bar::Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            bar::Action::Close => {
                if let Some(find) = self.browser.find.take() {
                    if let Some(web) = self
                        .browser
                        .pages
                        .page(find.tab)
                        .and_then(|page| page.web())
                    {
                        let _ = find_in_webkit(web, "", false);
                    }
                    if find.input.read(cx).focus.is_focused(window) {
                        window.focus(&self.focus, cx);
                        self.browser.pages.focus(find.tab);
                    }
                    cx.notify();
                }
            }
            bar::Action::Step(step) => self.search_browser_page(step == Step::Older, cx),
        }
    }

    pub(super) fn render_browser_find(&self, tab: TabId, cx: &mut Context<Self>) -> Option<Div> {
        let find = self.browser.find.as_ref().filter(|find| find.tab == tab)?;
        let act = Rc::new(cx.listener(|this, action: &bar::Action, window, cx| {
            this.browser_find_action(*action, window, cx);
        }));
        let input = find.input.clone();
        let key = act.clone();
        Some(
            div()
                .flex()
                .flex_none()
                .min_w_0()
                .justify_end()
                .p(px(4.))
                .child(bar::render(
                    bar::Bar {
                        input: &find.input,
                        label: if find.found == Some(false) {
                            fl!("window-find-no-results")
                        } else {
                            String::new()
                        },
                        failed: false,
                        has_matches: find.found == Some(true),
                        theme: &self.theme,
                        text_size: self.config.ui.size,
                    },
                    move |event, window, cx| {
                        if let Some(action) = bar::key_action(event, input.read(cx)) {
                            // The shared field starts with older terminal output.
                            // In a page Enter and Cmd-G go forward by default.
                            let action = match (event.keystroke.key.as_str(), action) {
                                ("enter" | "g", bar::Action::Step(Step::Older)) => {
                                    bar::Action::Step(Step::Newer)
                                }
                                ("enter" | "g", bar::Action::Step(Step::Newer)) => {
                                    bar::Action::Step(Step::Older)
                                }
                                _ => action,
                            };
                            key(&action, window, cx);
                            cx.stop_propagation();
                            window.prevent_default();
                        }
                    },
                    move |action, window, cx| act(&action, window, cx),
                )),
        )
    }
}

fn focus_query(input: &Entity<SearchInput>, window: &mut Window, cx: &mut App) {
    input.update(cx, |input, cx| {
        let text = input.text().to_owned();
        input.set_text_selected(&text, cx);
        window.focus(&input.focus, cx);
    });
}

#[allow(unsafe_code)]
fn find_in_webkit(
    web: &wry::WebView,
    query: &str,
    backwards: bool,
) -> Option<Rc<Cell<Option<bool>>>> {
    let mtm = MainThreadMarker::new()?;
    let result = Rc::new(Cell::new(None));
    let received = result.clone();
    let completion = RcBlock::new(move |answer: NonNull<WKFindResult>| {
        // SAFETY: WebKit calls the completion on the main thread and supplies
        // a result that is valid for the duration of the callback.
        let found = unsafe { answer.as_ref().matchFound() };
        received.set(Some(found));
    });
    let text = NSString::from_str(query);
    // SAFETY: The UI thread owns the view. WebKit copies the completion block
    // and retains any objects it needs after the call. macOS 14.2 has this API.
    unsafe {
        let configuration = WKFindConfiguration::new(mtm);
        configuration.setBackwards(backwards);
        configuration.setWraps(true);
        web.webview()
            .findString_withConfiguration_completionHandler(
                &text,
                Some(&configuration),
                &completion,
            );
    }
    Some(result)
}
