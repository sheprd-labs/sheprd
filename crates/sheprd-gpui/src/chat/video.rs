//! Videos agents link in a chat. One on another computer is read through
//! the Library, a small one as its card comes on screen, a larger one when
//! the person plays it. One video plays at a time in a window: in the chat
//! on macOS, in the system's player elsewhere or for a file AVFoundation
//! does not play.
// i18n: migrated

use crate::{
    SheprdWindow,
    chat::{
        Chats, Route, Target,
        audio::Owner,
        chats::ChatPane,
        prepared::{Body, Part},
        visual::VisualId,
    },
    i18n::fl,
    library::{
        self,
        video::{Found, Sent},
    },
    terminal::{PaneLink, RowLink, RowTarget, file_target},
    window::{FileLink, Flash},
};
use gpui::{Context, Task};
use sheprd_chat_protocol::EntryId;
#[cfg(target_os = "macos")]
use std::{cell::Cell, time::Duration};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub(crate) mod movie;
#[cfg(target_os = "macos")]
mod player;

pub(crate) use super::visual::thumbnail::video as supported;

/// Fetched unasked, for its frame and to play at once.
const UNASKED: u64 = 8 * 1024 * 1024;
/// Files fetched at once by a window.
const FETCHES: usize = 2;
/// Between looks for a new frame while one plays, and while none does.
#[cfg(target_os = "macos")]
const FRAME: Duration = Duration::from_millis(16);
#[cfg(target_os = "macos")]
const PAUSED: Duration = Duration::from_millis(80);

/// One video in one message of a chat.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct Card {
    target: Target,
    entry: EntryId,
    destination: String,
}

impl Card {
    /// `None` unless `destination` names a video file.
    pub(crate) fn new(chat: &ChatPane, entry: EntryId, destination: &str) -> Option<Self> {
        let path = path(destination)?;
        supported(Path::new(&path)).then(|| Self {
            target: chat.target.clone(),
            entry,
            destination: destination.to_owned(),
        })
    }

    /// The preview that the card of `item`, sent in `chat`, draws. A message
    /// may write the path as a URL or from a folder, unlike the Library.
    pub(crate) fn preview(chat: &ChatPane, item: &sheprd_library::Item) -> Option<VisualId> {
        let at = item.path.as_deref()?;
        let body = chat.prepared.body(EntryId(item.source.entry))?;
        let Body::Message(parts) = body.as_ref() else {
            return None;
        };
        parts.iter().find_map(|part| match part {
            Part::File {
                id, destination, ..
            } if library::video::names(&path(destination)?, at) => Some(*id),
            _ => None,
        })
    }

    pub(crate) fn is_local(&self) -> bool {
        self.target.is_local()
    }
}

fn path(destination: &str) -> Option<String> {
    match file_target(destination)? {
        RowTarget::Path {
            path, line: None, ..
        } => Some(path),
        _ => None,
    }
}

/// How far a card on another computer's chat is.
#[derive(Clone, Debug)]
pub(crate) enum Remote {
    Fetching,
    Here(PathBuf),
    /// Waits for the person to ask, with its size.
    Large(u64),
    /// Its computer has not said what it is, as of this library sequence.
    Unknown(i64),
    Failed(String),
}

struct Held {
    remote: Remote,
    cancelled: Arc<AtomicBool>,
    fetch: Option<Task<()>>,
}

impl Drop for Held {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

#[cfg(target_os = "macos")]
struct Playing {
    owner: Owner,
    card: Card,
    player: player::Player,
    /// Whether the card was drawn since the last frame: none is asked for
    /// while it is scrolled away.
    drawn: Cell<bool>,
    was_playing: bool,
    /// Brings the frames; dropped, they stop.
    _frames: Task<()>,
}

/// What the card of the video being played shows.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) struct Progress {
    pub(crate) at: f64,
    pub(crate) frame: Option<gpui::SurfaceSource>,
    pub(crate) playing: bool,
    pub(crate) whole: Option<f64>,
}

#[derive(Default)]
pub(crate) struct Videos {
    held: HashMap<Card, Held>,
    /// The card pressed, until its file is found and plays.
    opening: Option<(Card, Owner)>,
    #[cfg(target_os = "macos")]
    playing: Option<Playing>,
    /// Remote cards drawn since the last poll.
    wanted: RefCell<HashSet<Card>>,
}

impl Videos {
    /// Notes that `card`, of another computer's chat, is on screen.
    pub(crate) fn want(&self, card: &Card) {
        let mut wanted = self.wanted.borrow_mut();
        if !wanted.contains(card) {
            wanted.insert(card.clone());
        }
    }

    pub(crate) fn remote(&self, card: &Card) -> Option<&Remote> {
        self.held.get(card).map(|held| &held.remote)
    }

    pub(crate) fn opening(&self, card: &Card) -> bool {
        self.opening
            .as_ref()
            .is_some_and(|(opening, _)| opening == card)
    }

    pub(crate) fn stop(&mut self) {
        self.opening = None;
        #[cfg(target_os = "macos")]
        {
            self.playing = None;
        }
    }

    /// The card's playback; asking keeps its frames coming.
    #[cfg(target_os = "macos")]
    pub(crate) fn progress(&self, card: &Card) -> Option<Progress> {
        let playing = self.playing.as_ref().filter(|now| now.card == *card)?;
        playing.drawn.set(true);
        let (at, whole) = playing.player.position();
        Some(Progress {
            at,
            frame: playing.player.frame(),
            playing: playing.player.playing(),
            whole,
        })
    }

    #[cfg(not(target_os = "macos"))]
    pub(crate) fn progress(&self, _: &Card) -> Option<Progress> {
        None
    }

    /// Whether the player's or the pressed card's chat is gone or hidden.
    fn left(&self, chats: &Chats, shown: &impl Fn(&str) -> bool) -> bool {
        let gone = |owner: &Owner| !(shown(owner.pane_id()) && owner.current(chats));
        #[cfg(target_os = "macos")]
        if self.playing.as_ref().is_some_and(|now| gone(&now.owner)) {
            return true;
        }
        self.opening.as_ref().is_some_and(|(_, owner)| gone(owner))
    }
}

impl SheprdWindow {
    /// The file of `card` on this computer: its own, or the fetched copy.
    pub(crate) fn chat_video_link(&self, card: &Card) -> Option<FileLink> {
        let pane_id = card.target.pane_id.clone();
        if card.is_local() {
            return self.file_link(PaneLink {
                pane_id,
                link: RowLink {
                    target: file_target(&card.destination)?,
                    row: 0,
                    columns: 0..0,
                    continued: Vec::new(),
                },
            });
        }
        let Some(Remote::Here(path)) = self.chats.videos.remote(card) else {
            return None;
        };
        Some(FileLink {
            path: path.to_str()?.to_owned(),
            line: None,
            pane_id,
            cwd: None,
            explicit: true,
        })
    }

    /// Plays, pauses, or resumes `card`, fetching its file first when it is
    /// on another computer.
    pub(crate) fn toggle_chat_video(&mut self, card: &Card, cx: &mut Context<Self>) {
        cx.notify();
        #[cfg(target_os = "macos")]
        if let Some(now) = self
            .chats
            .videos
            .playing
            .as_ref()
            .filter(|now| now.card == *card)
        {
            let (at, whole) = now.player.position();
            let playing = now.player.playing();
            // At its end, play starts it over.
            if !playing && whole.is_some_and(|whole| at >= whole - 0.1) {
                now.player.seek(0.);
            }
            now.player.set_playing(!playing);
            return;
        }
        if self.chats.videos.opening(card) {
            return;
        }
        let Some(owner) = Owner::of(&self.chats, &card.target.pane_id) else {
            return;
        };
        self.chats.audio = None;
        self.chats.videos.stop();
        self.chats.videos.opening = Some((card.clone(), owner));
        match self.chat_video_link(card) {
            Some(link) => self.open_chat_video(card.clone(), link, cx),
            None if card.is_local() => self.fail_chat_video(cx),
            // A fetch under way plays once it is done.
            None if matches!(self.chats.videos.remote(card), Some(Remote::Fetching)) => {}
            None => self.fetch_chat_video(card.clone(), u64::MAX, cx),
        }
    }

    /// Moves the video playing in `card` to `part` of its length.
    pub(crate) fn seek_chat_video(&mut self, card: &Card, part: f64, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        if let Some(now) = self
            .chats
            .videos
            .playing
            .as_ref()
            .filter(|now| now.card == *card)
            && let Some(whole) = now.player.position().1
        {
            now.player.seek(part.clamp(0., 1.) * whole);
            cx.notify();
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (card, part, cx);
    }

    fn fail_chat_video(&mut self, cx: &mut Context<Self>) {
        self.chats.videos.stop();
        self.show_flash(Flash::warning(fl!("chat-video-error")), cx);
        cx.notify();
    }

    /// Checks the file off the UI thread, then plays it.
    fn open_chat_video(&mut self, card: Card, link: FileLink, cx: &mut Context<Self>) {
        let found = cx.background_executor().spawn(async move {
            let path = link
                .regular_file()
                .filter(|path| supported(Path::new(path)))?;
            let inline = plays_inline(&path);
            Some((path, inline))
        });
        cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                if !this.chats.videos.opening(&card) {
                    return;
                }
                let Some((path, inline)) = found else {
                    // A fetched copy may have made room for others.
                    if matches!(this.chats.videos.remote(&card), Some(Remote::Here(_))) {
                        this.fetch_chat_video(card, u64::MAX, cx);
                    } else {
                        this.fail_chat_video(cx);
                    }
                    return;
                };
                let Some((card, owner)) = this.chats.videos.opening.take() else {
                    return;
                };
                if owner.current(&this.chats) {
                    this.play_chat_video(card, owner, path, inline, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn play_chat_video(
        &mut self,
        card: Card,
        owner: Owner,
        path: PathBuf,
        inline: bool,
        cx: &mut Context<Self>,
    ) {
        #[cfg(target_os = "macos")]
        if inline && let Some(player) = player::Player::open(&path) {
            let frames = cx.spawn(async move |this, cx| {
                while let Ok(Some(wait)) = this.update(cx, |this, cx| this.advance_chat_video(cx)) {
                    cx.background_executor().timer(wait).await;
                }
            });
            self.chats.videos.playing = Some(Playing {
                owner,
                card,
                player,
                drawn: Cell::new(true),
                was_playing: true,
                _frames: frames,
            });
            return;
        }
        let _ = (card, owner, inline);
        self.open_in_system_app(path, cx);
    }

    /// Draws the frame due now, and says when to look for the next.
    #[cfg(target_os = "macos")]
    fn advance_chat_video(&mut self, cx: &mut Context<Self>) -> Option<Duration> {
        let now = self.chats.videos.playing.as_mut()?;
        if now.player.failed() {
            self.fail_chat_video(cx);
            return None;
        }
        let playing = now.player.playing();
        let moved = now.player.advance() | (now.was_playing != playing);
        now.was_playing = playing;
        if moved && now.drawn.replace(false) {
            cx.notify();
        }
        Some(if playing { FRAME } else { PAUSED })
    }

    fn fetch_chat_video(&mut self, card: Card, most: u64, cx: &mut Context<Self>) {
        let sequence = library::video::sequence(cx);
        let cancelled = Arc::new(AtomicBool::new(false));
        let fetch = self
            .chats
            .pane(&card.target.pane_id)
            .filter(|chat| chat.target.same_chat(&card.target))
            .and_then(library::thread)
            .zip(path(&card.destination))
            .and_then(|(thread, path)| {
                let sent = Sent {
                    thread,
                    entry: card.entry.0,
                    path,
                };
                library::video::fetch(sent, most, cancelled.clone(), cx)
            });
        let wanted = card.clone();
        let fetch = fetch.map(|fetch| {
            cx.spawn(async move |this, cx| {
                let found = fetch.await;
                let _ = this.update(cx, |this, cx| {
                    this.fetched_chat_video(&wanted, found, sequence, cx)
                });
            })
        });
        let remote = match fetch {
            Some(_) => Remote::Fetching,
            None => Remote::Unknown(sequence),
        };
        if fetch.is_none() && self.chats.videos.opening(&card) {
            self.fail_chat_video(cx);
        }
        self.chats.videos.held.insert(
            card,
            Held {
                remote,
                cancelled,
                fetch,
            },
        );
    }

    fn fetched_chat_video(
        &mut self,
        card: &Card,
        found: Result<Found, library::Error>,
        sequence: i64,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        let remote = match found {
            Ok(Found::Here(path)) => Remote::Here(path),
            Ok(Found::Large(size)) => Remote::Large(size),
            Ok(Found::Unknown) => {
                if let Some(route) = route(&card.target.route) {
                    library::video::hasten(&route, cx);
                }
                Remote::Unknown(sequence)
            }
            Err(error) => {
                tracing::debug!(%error, "a chat's video was not fetched");
                Remote::Failed(error.to_string())
            }
        };
        let Some(held) = self.chats.videos.held.get_mut(card) else {
            return;
        };
        held.remote = remote.clone();
        held.fetch = None;
        if !self.chats.videos.opening(card) {
            return;
        }
        match remote {
            Remote::Here(_) => {
                if let Some(link) = self.chat_video_link(card) {
                    self.open_chat_video(card.clone(), link, cx);
                }
            }
            // Its card says why.
            Remote::Failed(_) => self.chats.videos.stop(),
            Remote::Unknown(_) => {
                self.chats.videos.stop();
                self.show_flash(Flash::warning(fl!("chat-video-unknown")), cx);
            }
            // Pressed while it was only looked for: now it is asked for.
            Remote::Large(_) => self.fetch_chat_video(card.clone(), u64::MAX, cx),
            Remote::Fetching => {}
        }
    }

    /// Stops what left the screen and fetches what came on it.
    pub(super) fn poll_chat_videos(
        &mut self,
        shown: impl Fn(&str) -> bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut changed = false;
        if self.chats.videos.left(&self.chats, &shown) {
            self.chats.videos.stop();
            changed = true;
        }
        if !self.chats.videos.held.is_empty() {
            let chats: Vec<Target> = self.chats.panes().map(|pane| pane.target.clone()).collect();
            self.chats
                .videos
                .held
                .retain(|card, _| chats.iter().any(|chat| chat.same_chat(&card.target)));
        }
        let wanted = self.chats.videos.wanted.take();
        if wanted.is_empty() {
            return changed;
        }
        let sequence = library::video::sequence(cx);
        let held = &self.chats.videos.held;
        let running = held.values().filter(|held| held.fetch.is_some()).count();
        let mut due = wanted.into_iter().filter(|card| {
            held.get(card)
                .is_none_or(|held| matches!(held.remote, Remote::Unknown(at) if at != sequence))
        });
        let start: Vec<Card> = due.by_ref().take(FETCHES.saturating_sub(running)).collect();
        let waiting: HashSet<Card> = due.collect();
        self.chats.videos.wanted.replace(waiting);
        for card in start {
            self.fetch_chat_video(card, UNASKED, cx);
            changed = true;
        }
        changed
    }
}

/// The key the Library pulls a chat's computer under.
fn route(route: &Route) -> Option<String> {
    let target = match route {
        Route::Local => return None,
        Route::Remote(target) => target.clone(),
        Route::Ssh(target) => sheprd_client::ConnectTarget::Ssh {
            target: target.clone(),
            session: String::new(),
        },
    };
    let host = crate::teleport::Host::new(&target).ok()?;
    Some(host.machine_identity())
}

/// Whether the chat can play the file itself. AVFoundation's frames come as
/// they are stored, so one stored turned goes to the system's player.
fn plays_inline(path: &Path) -> bool {
    cfg!(target_os = "macos")
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                ["m4v", "mov", "mp4"]
                    .iter()
                    .any(|plays| ext.eq_ignore_ascii_case(plays))
            })
        && movie::read(path).is_some_and(|movie| !movie.turned)
}

/// `seconds` as a player shows them, such as `0:23` or `1:02:03`.
pub(crate) fn clock(seconds: f64) -> String {
    let whole = seconds.max(0.) as u64;
    let (hours, minutes, seconds) = (whole / 3600, whole / 60 % 60, whole % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}
