//! Files named in a draft with `@`: typing it starts a word that lists the
//! files and folders under the agent's own folder, and choosing one writes
//! its path there, relative to that folder, as agents read it.
//!
//! The listing is Git's (tracked files, and untracked ones it does not
//! ignore), read on the chat's host in the background and kept with the
//! chat. Ranking runs in the background too; typing never waits for either.
// i18n: migrated

mod files;

use crate::{
    SheprdWindow,
    chat::{
        Route,
        chats::{ChatInput, ChatPane},
        view::{chat_cwd, sign_in},
    },
    code_search::{Hit, best_paths},
    teleport::Host,
};
use gpui::{prelude::*, *};
use sheprd_client::ConnectTarget;
use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// A listing older than this is read again when a mention starts.
const FRESH: Duration = Duration::from_secs(30);
/// The most rows listed: past these, typing more finds a file sooner.
const MAX_ROWS: usize = 50;
/// The longest query ranked.
const MAX_QUERY: usize = 256;

/// The `@` word being typed: where it is in the draft, `@` included, and
/// what follows the `@`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Mention {
    at: Range<usize>,
    query: String,
}

/// The mention the caret at `cursor` ends. An `@` inside a word, as in an
/// email address, starts none; one inside a path, as in `icon@2x.png`,
/// belongs to the mention before it.
fn mention_at(text: &str, cursor: usize) -> Option<Mention> {
    let (before, after) = text.split_at_checked(cursor)?;
    let in_path = |c: char| c.is_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '@');
    if after.starts_with(in_path) {
        return None;
    }
    let word = before.rfind(char::is_whitespace).map_or(0, |at| {
        at + before[at..].chars().next().map_or(0, char::len_utf8)
    });
    let start = before[word..]
        .match_indices('@')
        .map(|(at, _)| word + at)
        .find(|&at| {
            !before[word..at].ends_with(|c: char| {
                c.is_ascii_alphanumeric()
                    || matches!(c, '.' | '_' | '-' | '+' | '/' | '@' | '`' | '"' | '\'')
            })
        })?;
    let query = &before[start + 1..];
    (query.len() <= MAX_QUERY).then(|| Mention {
        at: start..cursor,
        query: query.to_owned(),
    })
}

/// How a prompt names `path`: quoted when a space would end it early.
fn reference(path: &str) -> String {
    if path.contains(char::is_whitespace) && !path.contains('"') {
        format!("@\"{path}\"")
    } else {
        format!("@{path}")
    }
}

/// `text` with `mention` replaced by `path`, and where the caret goes. With
/// `into` a folder's path is left open, so what is in it lists next.
fn completed(text: &str, mention: &Mention, path: &str, into: bool) -> Option<(String, usize)> {
    let before = text.get(..mention.at.start)?;
    let after = text.get(mention.at.end..)?;
    let named = reference(path);
    let open = into && path.ends_with('/') && !named.ends_with('"');
    let space = if open || after.starts_with(char::is_whitespace) {
        ""
    } else {
        " "
    };
    let cursor = before.len() + named.len() + space.len();
    Some((format!("{before}{named}{space}{after}"), cursor))
}

/// Where a listing was read: the chat's host and folder.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Folder {
    route: Route,
    path: String,
}

#[derive(Clone, Debug, Default)]
enum Listing {
    #[default]
    Reading,
    Ready(Arc<Vec<String>>),
    Failed,
}

/// A chat's `@` list.
#[derive(Default)]
pub(crate) struct Mentions {
    open: Option<Mention>,
    /// The `@` whose list Escape closed.
    dismissed: Option<usize>,
    folder: Option<Folder>,
    listing: Listing,
    /// When `listing` was last read, or its read started.
    read: Option<Instant>,
    /// Stops a read whose chat has gone or moved to another folder.
    cancelled: Arc<AtomicBool>,
    hits: Vec<Hit>,
    /// The listing and query `hits` are of.
    ranked: Option<(Arc<Vec<String>>, String)>,
    ranking: Option<Task<()>>,
    pub(super) selected: usize,
    pub(super) scroll: ScrollHandle,
}

impl Drop for Mentions {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

/// What the list over the composer shows.
pub(super) enum Shown<'a> {
    Reading,
    Unavailable,
    Files {
        files: &'a [String],
        hits: &'a [Hit],
    },
}

impl Mentions {
    /// Takes the draft's mention after an edit. Whether its list just opened.
    fn typed(&mut self, mention: Option<Mention>) -> bool {
        let Some(mention) = mention else {
            self.open = None;
            self.dismissed = None;
            return false;
        };
        if self.dismissed == Some(mention.at.start) {
            return false;
        }
        self.dismissed = None;
        self.open.replace(mention).is_none()
    }

    fn dismiss(&mut self) {
        self.dismissed = self.open.take().map(|mention| mention.at.start);
    }

    /// Whether `folder` must be read now, for a list that just `opened` or
    /// one of another folder, which this then forgets.
    fn due(&mut self, folder: &Folder, opened: bool, now: Instant) -> bool {
        if self.folder.as_ref() != Some(folder) {
            self.forget();
            self.folder = Some(folder.clone());
            return true;
        }
        match self.listing {
            Listing::Reading => self.read.is_none(),
            Listing::Failed => opened,
            Listing::Ready(_) => {
                opened
                    && self
                        .read
                        .is_none_or(|read| now.saturating_duration_since(read) >= FRESH)
            }
        }
    }

    fn forget(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        self.cancelled = Arc::default();
        self.folder = None;
        self.listing = Listing::Reading;
        self.read = None;
        self.hits.clear();
        self.ranked = None;
        self.ranking = None;
    }

    fn rank(files: &[String], query: &str) -> Vec<Hit> {
        best_paths(files, query, MAX_ROWS)
    }

    fn ranked(&mut self, files: Arc<Vec<String>>, query: String, hits: Vec<Hit>) {
        // A list read again in the background keeps the row moved to.
        let chosen = self
            .ranked
            .as_ref()
            .filter(|(_, before)| *before == query)
            .and_then(|(files, _)| files.get(self.hits.get(self.selected)?.item))
            .cloned();
        self.selected = chosen
            .and_then(|path| {
                hits.iter()
                    .position(|hit| files.get(hit.item) == Some(&path))
            })
            .unwrap_or(0);
        self.hits = hits;
        self.ranked = Some((files, query));
        self.scroll.scroll_to_item(self.selected);
    }

    /// Ranks at once when the last edit's ranking has not arrived, so Enter
    /// takes what the draft says rather than an older query's row. The
    /// listing and the query are bounded, and this is one pass over them.
    fn settle(&mut self) {
        let (Listing::Ready(files), Some(mention)) = (&self.listing, &self.open) else {
            return;
        };
        if self
            .ranked
            .as_ref()
            .is_some_and(|(of, query)| Arc::ptr_eq(of, files) && *query == mention.query)
        {
            return;
        }
        let (files, query) = (files.clone(), mention.query.clone());
        let hits = Self::rank(&files, &query);
        self.ranking = None;
        self.ranked(files, query, hits);
    }

    fn shown(&self) -> Option<Shown<'_>> {
        let mention = self.open.as_ref()?;
        match &self.listing {
            Listing::Reading => Some(Shown::Reading),
            // Said once, not over every `@name` typed where there are no files.
            Listing::Failed => mention.query.is_empty().then_some(Shown::Unavailable),
            Listing::Ready(_) => {
                let (files, _) = self.ranked.as_ref()?;
                (!self.hits.is_empty()).then_some(Shown::Files {
                    files,
                    hits: &self.hits,
                })
            }
        }
    }
}

impl ChatPane {
    /// The mention the caret is at the end of, where the composer takes one.
    fn typed_mention(&self, cx: &App) -> Option<Mention> {
        let field = self.composer.as_ref()?.read(cx);
        if self.menu.is_some()
            || self.long_form.preview
            || self.input() != ChatInput::Composer
            || field.is_composing()
            || sign_in::wants_code(self)
        {
            return None;
        }
        let selection = field.selection();
        selection
            .is_empty()
            .then(|| mention_at(field.text(), selection.end))?
    }

    /// The `@` list, while the caret is still at the end of its word.
    pub(super) fn shown_mentions(&self, cx: &App) -> Option<Shown<'_>> {
        let open = self.mentions.open.as_ref()?;
        (self.typed_mention(cx).as_ref() == Some(open))
            .then(|| self.mentions.shown())
            .flatten()
    }

    /// The folder the next prompt's paths are relative to.
    fn mention_folder(&self) -> Option<Folder> {
        // A first prompt may start in another project on this computer.
        if let Some(folder) = self.place.as_ref().and_then(|place| place.folder.as_ref()) {
            return Some(Folder {
                route: Route::Local,
                path: folder.path.to_str()?.to_owned(),
            });
        }
        Some(Folder {
            route: self.target.route.clone(),
            path: chat_cwd(self)?.to_owned(),
        })
    }
}

impl SheprdWindow {
    fn mention_host(&self, route: &Route) -> Option<Host> {
        let target = match route {
            Route::Local => &ConnectTarget::Local,
            Route::Remote(target) => target,
            Route::Ssh(host) => self
                .endpoints
                .iter()
                .map(|endpoint| &endpoint.connection.target)
                .find(
                    |target| matches!(target, ConnectTarget::Ssh { target, .. } if target == host),
                )?,
        };
        Host::new(target).ok()
    }

    /// Follows an edit of the composer: opens, narrows, or closes its list.
    pub(super) fn chat_mention_typed(&mut self, pane_id: &str, cx: &mut Context<Self>) {
        let Some(pane) = self.chats.pane_mut(pane_id) else {
            return;
        };
        let mention = pane.typed_mention(cx);
        let opened = pane.mentions.typed(mention);
        if pane.mentions.open.is_none() {
            return;
        }
        let Some(folder) = pane.mention_folder() else {
            pane.mentions.forget();
            pane.mentions.listing = Listing::Failed;
            return;
        };
        if pane.mentions.due(&folder, opened, Instant::now()) {
            self.read_mention_files(pane_id, folder, cx);
        }
        self.rank_chat_mentions(pane_id, cx);
    }

    fn read_mention_files(&mut self, pane_id: &str, folder: Folder, cx: &mut Context<Self>) {
        let host = self.mention_host(&folder.route);
        let Some(pane) = self.chats.pane_mut(pane_id) else {
            return;
        };
        let mentions = &mut pane.mentions;
        mentions.read = Some(Instant::now());
        let Some(host) = host else {
            mentions.listing = Listing::Failed;
            return;
        };
        // A listing already shown stays until this read replaces it.
        if !matches!(mentions.listing, Listing::Ready(_)) {
            mentions.listing = Listing::Reading;
        }
        let cancelled = mentions.cancelled.clone();
        let stop = cancelled.clone();
        let path = folder.path;
        let reading = cx
            .background_executor()
            .spawn(async move { files::read(&host, &path, &stop) });
        let pane_id = pane_id.to_owned();
        cx.spawn(async move |this, cx| {
            let found = reading.await;
            let _ = this.update(cx, |this, cx| {
                let Some(pane) = this.chats.pane_mut(&pane_id) else {
                    return;
                };
                // Another folder's list, or another chat's, took its place.
                if !Arc::ptr_eq(&pane.mentions.cancelled, &cancelled) {
                    return;
                }
                match found {
                    Ok(found) => pane.mentions.listing = Listing::Ready(Arc::new(found)),
                    Err(error) => {
                        tracing::debug!(%error, "Cannot list a chat's files");
                        if !matches!(pane.mentions.listing, Listing::Ready(_)) {
                            pane.mentions.listing = Listing::Failed;
                        }
                    }
                }
                this.rank_chat_mentions(&pane_id, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Ranks the listing against the query in the background. A newer
    /// ranking drops an unfinished one with its task.
    fn rank_chat_mentions(&mut self, pane_id: &str, cx: &mut Context<Self>) {
        let Some(pane) = self.chats.pane_mut(pane_id) else {
            return;
        };
        let mentions = &mut pane.mentions;
        let (Listing::Ready(files), Some(mention)) = (&mentions.listing, &mentions.open) else {
            return;
        };
        let (files, query) = (files.clone(), mention.query.clone());
        let ranking = cx.background_executor().spawn({
            let (files, query) = (files.clone(), query.clone());
            async move { Mentions::rank(&files, &query) }
        });
        let pane_id = pane_id.to_owned();
        mentions.ranking = Some(cx.spawn(async move |this, cx| {
            let hits = ranking.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(pane) = this.chats.pane_mut(&pane_id) {
                    pane.mentions.ranked(files, query, hits);
                    cx.notify();
                }
            });
        }));
    }

    /// A key while the `@` list shows. Whether the list took it.
    pub(super) fn chat_mention_key(
        &mut self,
        pane_id: &str,
        key: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(pane) = self.chats.pane_mut(pane_id) else {
            return false;
        };
        if pane.mentions.open.is_none() || pane.typed_mention(cx) != pane.mentions.open {
            return false;
        }
        if matches!(key, "enter" | "tab") {
            pane.mentions.settle();
        }
        let rows = match pane.mentions.shown() {
            None => return false,
            Some(Shown::Files { hits, .. }) => hits.len(),
            Some(Shown::Reading | Shown::Unavailable) => 0,
        };
        let selected = pane.mentions.selected;
        match key {
            "escape" => pane.mentions.dismiss(),
            "up" | "down" if rows > 0 => {
                pane.mentions.selected = if key == "up" {
                    selected.saturating_sub(1)
                } else {
                    (selected + 1).min(rows - 1)
                };
                pane.mentions.scroll.scroll_to_item(pane.mentions.selected);
            }
            // Enter is a new line in the long-form editor.
            "enter" if rows > 0 && !pane.long_form.open => {
                self.pick_chat_mention(pane_id, selected, false, cx);
            }
            "tab" if rows > 0 => self.pick_chat_mention(pane_id, selected, true, cx),
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Writes row `row`'s path in place of the word typed. With `into`, a
    /// folder stays open and lists what is in it.
    pub(super) fn pick_chat_mention(
        &mut self,
        pane_id: &str,
        row: usize,
        into: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(pane) = self.chats.pane_mut(pane_id) else {
            return;
        };
        let (Some(Shown::Files { files, hits }), Some(mention), Some(input)) = (
            pane.shown_mentions(cx),
            pane.mentions.open.as_ref(),
            pane.composer.as_ref(),
        ) else {
            return;
        };
        let Some((text, cursor)) = hits
            .get(row)
            .and_then(|hit| files.get(hit.item))
            .and_then(|path| completed(input.read(cx).text(), mention, path, into))
        else {
            return;
        };
        let input = input.clone();
        pane.history.stop();
        pane.mentions.open = None;
        // The edit's own event lists an opened folder.
        input.update(cx, |field, cx| field.rewrite(&text, cursor..cursor, cx));
        cx.notify();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
