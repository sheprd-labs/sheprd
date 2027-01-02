//! Settings > Configuration > Config file: the overrides file as text. It is
//! checked as it is typed, each problem shown under its line, and saved as a
//! whole. Edits stay when the window closes, until the app quits.
// i18n: migrated
use crate::{
    config::{Config, Outline, Part, Problem},
    i18n::{Localize, fl},
    multiline_input::{Changed, MultilineInput},
    search_input::SearchInput,
    settings_window::{
        Section, SettingsWindow,
        host::{Place, with_files},
    },
};
use gpui::{prelude::*, *};
use std::{ops::Range, time::Duration};

mod render;

/// The largest file shown: every frame lays its lines out.
const MAX_BYTES: usize = 256 * 1024;
/// How long typing pauses before the text is checked.
const CHECK_DELAY: Duration = Duration::from_millis(150);

#[derive(Default)]
pub(in crate::settings_window) struct ConfigFile {
    fields: Option<Fields>,
    /// The file the edits started from, once read.
    saved: Option<String>,
    /// The file as someone else left it since, while there are edits.
    elsewhere: Option<String>,
    /// Display text of why there is no file to show.
    failed: Option<String>,
    /// The text `outline` and `problems` are about.
    seen: String,
    outline: Outline,
    problems: Vec<Problem>,
    /// Waits for a pause in typing, then checks; none once checked.
    checking: Option<Task<()>>,
    reading: Option<Task<()>>,
    /// The text being saved.
    saving: Option<String>,
    /// What another computer's file held before the saves still on their way
    /// there. Until they arrive the edits are kept as if not saved.
    unsent: Option<String>,
    show_secrets: bool,
    /// The line the find field is at, or that it found nothing.
    found: Option<Option<usize>>,
}

struct Fields {
    text: Entity<MultilineInput>,
    find: Entity<SearchInput>,
    _watch: [Subscription; 3],
}

impl ConfigFile {
    /// Whether the text shown is not the file's.
    pub(in crate::settings_window) fn unsaved(&self) -> bool {
        self.saved.as_ref().is_some_and(|saved| *saved != self.seen)
    }
}

/// Edits that outlive their window, by whose file they are of.
#[derive(Default)]
struct Drafts(Vec<(Place, Draft)>);

impl Global for Drafts {}

#[derive(Clone)]
struct Draft {
    text: String,
    saved: String,
}

/// Where two texts differ: the bytes of the first, and how many took their
/// place in the second.
fn edited(before: &str, after: &str) -> (Range<usize>, usize) {
    let (before, after) = (before.as_bytes(), after.as_bytes());
    let same =
        |pairs: &mut dyn Iterator<Item = (&u8, &u8)>| pairs.take_while(|(a, b)| a == b).count();
    let start = same(&mut before.iter().zip(after));
    let end = same(
        &mut before[start..]
            .iter()
            .rev()
            .zip(after[start..].iter().rev()),
    );
    (start..before.len() - end, after.len() - end - start)
}

/// `range` after an edit elsewhere in the text; `None` when it was edited.
fn moved(range: &Range<usize>, edit: &(Range<usize>, usize)) -> Option<Range<usize>> {
    let (replaced, added) = edit;
    if range.end <= replaced.start {
        Some(range.clone())
    } else if range.start >= replaced.end {
        let shift = |at: usize| at - replaced.len() + added;
        Some(shift(range.start)..shift(range.end))
    } else {
        None
    }
}

impl SettingsWindow {
    pub(in crate::settings_window) fn open_config_file(&mut self, cx: &mut Context<Self>) {
        if self.config_file.fields.is_none() {
            let text = cx.new(MultilineInput::new);
            text.update(cx, |input, cx| {
                input.set_placeholder_with(String::new, cx);
                input.set_fill(true, cx);
            });
            let find = cx.new(SearchInput::new);
            find.update(cx, |input, cx| {
                input.set_placeholder_with(|| fl!("config-file-find"), cx)
            });
            let watch = [
                cx.subscribe(&text, |this, _, _: &Changed, cx| {
                    this.config_text_changed(cx)
                }),
                // The caret moved, or the lines did.
                cx.observe(&text, |_, _, cx| cx.notify()),
                cx.subscribe(&find, |this, _, _: &crate::search_input::Changed, cx| {
                    this.find_in_config(false, cx)
                }),
            ];
            self.config_file.fields = Some(Fields {
                text,
                find,
                _watch: watch,
            });
            let place = self.place();
            let draft = cx.try_global::<Drafts>().and_then(|drafts| {
                let (_, draft) = drafts.0.iter().find(|(of, _)| of.same(&place))?;
                Some(draft.clone())
            });
            if let Some(draft) = draft {
                self.config_file.saved = Some(draft.saved.clone());
                self.show_config_text(&draft.text, cx);
            }
        }
        self.read_config_file(cx);
    }

    /// Whether there are edits to save.
    pub(in crate::settings_window) fn config_file_edited(&self, cx: &App) -> bool {
        match (&self.config_file.fields, &self.config_file.saved) {
            (Some(fields), Some(saved)) => fields.text.read(cx).text() != saved,
            _ => {
                let place = self.place();
                cx.try_global::<Drafts>()
                    .is_some_and(|drafts| drafts.0.iter().any(|(of, _)| of.same(&place)))
            }
        }
    }

    /// Reads the file again after anything may have changed it, once the page
    /// has been opened.
    pub(in crate::settings_window) fn refresh_config_file(&mut self, cx: &mut Context<Self>) {
        if self.config_file.fields.is_some() {
            self.read_config_file(cx);
        }
    }

    fn read_config_file(&mut self, cx: &mut Context<Self>) {
        let mirror = self.mirror();
        if self.host.is_some() && mirror.is_none() {
            // Read once the host's files are here.
            return;
        }
        let read = cx
            .background_executor()
            .spawn(async move { with_files(mirror, Config::overrides) });
        self.config_file.reading = Some(cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                this.config_file.reading = None;
                this.config_file_read(read, cx);
            });
        }));
    }

    fn config_file_read(&mut self, read: crate::Result<String>, cx: &mut Context<Self>) {
        cx.notify();
        let file = match read {
            Ok(file) if file.len() > MAX_BYTES => {
                self.config_file.failed = Some(fl!("config-file-too-large"));
                return;
            }
            Ok(file) => file,
            Err(error) => {
                self.config_file.failed =
                    Some(fl!("config-file-unreadable", error = error.localize()));
                return;
            }
        };
        self.config_file.failed = None;
        // A save in progress knows best what it is writing.
        if self.config_file.saving.is_some() || self.config_file.saved.as_ref() == Some(&file) {
            if self.config_file.saving.is_none() {
                self.config_file.elsewhere = None;
            }
            return;
        }
        let Some(fields) = &self.config_file.fields else {
            return;
        };
        let text = fields.text.read(cx);
        if self.config_file.saved.is_none() || !self.config_file_edited(cx) {
            if text.is_composing() {
                return;
            }
            self.config_file.saved = Some(file.clone());
            self.show_config_text(&file, cx);
        } else if text.text() == file {
            self.config_file.saved = Some(file);
            self.config_file.elsewhere = None;
            self.keep_config_draft(cx);
        } else {
            self.config_file.elsewhere = Some(file);
        }
    }

    /// Starts over from `text`, with nothing to undo.
    fn show_config_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(fields) = &self.config_file.fields else {
            return;
        };
        fields.text.update(cx, |input, cx| {
            input.set_text_quiet(text, cx);
            input.reset_history(true);
            input.show_range(0..0, cx);
        });
        self.config_file.elsewhere = None;
        self.config_text_changed(cx);
    }

    fn config_text_changed(&mut self, cx: &mut Context<Self>) {
        let Some(fields) = &self.config_file.fields else {
            return;
        };
        let text = fields.text.read(cx).text().to_owned();
        let page = &mut self.config_file;
        // What was found stays beside its text until the next check.
        let edit = edited(&page.seen, &text);
        page.problems.retain_mut(|problem| {
            let Some(range) = moved(&problem.range, &edit) else {
                return false;
            };
            problem.range = range;
            problem.fix = problem.fix.take().and_then(|fix| {
                let range = moved(&fix.range, &edit)?;
                Some(crate::config::Fix { range, ..fix })
            });
            true
        });
        page.outline = Outline::of(&text);
        page.seen = text.clone();
        page.found = None;
        self.keep_config_draft(cx);
        let mirror = self.mirror();
        self.config_file.checking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CHECK_DELAY).await;
            let problems = cx
                .background_executor()
                .spawn(async move { with_files(mirror, || Config::problems(&text)) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.config_file.checking = None;
                this.config_file.problems = problems;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Keeps the edits for when the page is opened again, or forgets them once
    /// there are none.
    fn keep_config_draft(&self, cx: &mut Context<Self>) {
        let place = self.place();
        let page = &self.config_file;
        let draft = page
            .unsent
            .as_ref()
            .or(page.saved.as_ref())
            .filter(|saved| **saved != self.config_file.seen)
            .map(|saved| Draft {
                text: self.config_file.seen.clone(),
                saved: saved.clone(),
            });
        let drafts = &mut cx.default_global::<Drafts>().0;
        drafts.retain(|(of, _)| !of.same(&place));
        drafts.extend(draft.map(|draft| (place, draft)));
    }

    /// Moves to the next place with what the find field holds, past the
    /// selection when `next`.
    fn find_in_config(&mut self, next: bool, cx: &mut Context<Self>) {
        let Some(fields) = &self.config_file.fields else {
            return;
        };
        let wanted = fields.find.read(cx).text().trim().to_lowercase();
        if wanted.is_empty() {
            self.config_file.found = None;
            cx.notify();
            return;
        }
        // Case is folded in ASCII, which keeps every offset.
        let text = self.config_file.seen.to_ascii_lowercase();
        let wanted = wanted.to_ascii_lowercase();
        let selection = fields.text.read(cx).selection();
        let from = if next { selection.end } else { selection.start };
        let at = text
            .get(from..)
            .and_then(|rest| rest.find(&wanted))
            .map(|at| from + at)
            .or_else(|| text.find(&wanted));
        self.config_file.found = Some(at.map(|at| text[..at].matches('\n').count()));
        if let Some(at) = at {
            fields
                .text
                .update(cx, |input, cx| input.show_range(at..at + wanted.len(), cx));
        }
        cx.notify();
    }

    fn fix_config_problem(&mut self, index: usize, cx: &mut Context<Self>) {
        let (Some(fields), Some(fix)) = (
            &self.config_file.fields,
            self.config_file
                .problems
                .get(index)
                .and_then(|problem| problem.fix.clone()),
        ) else {
            return;
        };
        let mut text = self.config_file.seen.clone();
        if text.get(fix.range.clone()).is_none() {
            return;
        }
        let end = fix.range.start + fix.text.len();
        text.replace_range(fix.range, &fix.text);
        fields
            .text
            .update(cx, |input, cx| input.rewrite(&text, end..end, cx));
    }

    /// The setting the caret is in.
    fn config_setting(&self, cx: &App) -> Option<&str> {
        let fields = self.config_file.fields.as_ref()?;
        let at = fields.text.read(cx).selection().end;
        self.config_file.outline.setting_at(at)
    }

    fn use_config_default(&mut self, cx: &mut Context<Self>) {
        let Some(text) = self
            .config_setting(cx)
            .and_then(|key| Config::text_without(&self.config_file.seen, key))
        else {
            return;
        };
        if let Some(fields) = &self.config_file.fields {
            let at = fields.text.read(cx).selection().start;
            fields
                .text
                .update(cx, |input, cx| input.rewrite(&text, at..at, cx));
        }
    }

    /// Back to the file, which undo can take back.
    fn undo_config_edits(&mut self, cx: &mut Context<Self>) {
        if let (Some(fields), Some(saved)) = (&self.config_file.fields, &self.config_file.saved) {
            let at = fields.text.read(cx).selection().start;
            fields
                .text
                .update(cx, |input, cx| input.rewrite(saved, at..at, cx));
        }
    }

    /// Goes on from the file as it is now: with its text, or with the edits,
    /// which then replace it.
    fn settle_config_change(&mut self, keep: bool, cx: &mut Context<Self>) {
        let Some(file) = self.config_file.elsewhere.take() else {
            return;
        };
        self.config_file.saved = Some(file);
        if !keep {
            self.undo_config_edits(cx);
        }
        self.keep_config_draft(cx);
        cx.notify();
    }

    fn can_save_config(&self, cx: &App) -> bool {
        self.config_file.saving.is_none()
            && self.config_file.elsewhere.is_none()
            && self.config_file_edited(cx)
            && !self.config_file.problems.iter().any(Problem::is_error)
            && !self.busy()
    }

    pub(in crate::settings_window) fn save_config_file(&mut self, cx: &mut Context<Self>) {
        if !self.can_save_config(cx) {
            return;
        }
        let (text, Some(over)) = (
            self.config_file.seen.clone(),
            self.config_file.saved.clone(),
        ) else {
            return;
        };
        self.config_file.saving = Some(text.clone());
        self.save_native(move || Config::replace_overrides(&text, &over), cx);
        if !self.saving {
            self.config_file.saving = None;
        }
    }

    /// The window's save ended, this page's or another's.
    pub(in crate::settings_window) fn finish_config_file_save(
        &mut self,
        saved: bool,
        cx: &mut Context<Self>,
    ) {
        // The reload that follows reads the file again, which shows a change
        // that kept this one from being saved.
        // After a failed send the copy of a host's file goes back to what the
        // host has, without this save.
        if let Some(text) = self.config_file.saving.take()
            && saved
            && !self.push_failed()
        {
            let sends = self.host.is_some();
            let page = &mut self.config_file;
            let before = page.saved.replace(text);
            if sends && page.unsent.is_none() {
                page.unsent = before;
            }
            self.keep_config_draft(cx);
        }
    }

    /// What was saved reached the host, or did not and is unsaved again.
    pub(in crate::settings_window) fn config_file_sent(
        &mut self,
        arrived: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(before) = self.config_file.unsent.take() {
            if !arrived {
                self.config_file.saved = Some(before);
            }
            self.keep_config_draft(cx);
        }
    }

    #[cfg(test)]
    pub(in crate::settings_window) fn config_input(&self) -> Option<Entity<MultilineInput>> {
        Some(self.config_file.fields.as_ref()?.text.clone())
    }

    /// Whether `range` is in the value of a password or token.
    fn config_secret(&self, range: &Range<usize>) -> bool {
        self.config_file
            .outline
            .setting_at(range.start)
            .is_some_and(crate::config::secret_key)
            || self.config_file.outline.parts.iter().any(|(part, kind)| {
                *kind == Part::Secret && part.start < range.end && range.start < part.end
            })
    }

    /// Opens the page's files and hooks when the window comes to it.
    pub(in crate::settings_window) fn config_file_shown(&mut self, cx: &mut Context<Self>) {
        if self.section == Section::ConfigFile {
            self.open_config_file(cx);
        }
    }
}

#[cfg(test)]
mod tests;
