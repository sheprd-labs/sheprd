//! The `/resume` picker in a window: opening it over a chat's composer,
//! the rows it lists, and starting the chat a row continues, never a
//! second one for a session a chat in any window runs or is starting.
//! Reopen Closed Tab continues a closed chat tab's session the same way.

use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant},
};

use gpui::{App, Context, Global, Task, Window};
use sheprd_chat_protocol::{Agent, restore};
use sheprd_client::herdr::convert::convertible;
use sheprd_traces::StoreReadPool;

use super::{Resumable, Resume, Scope, asked, lookup, runs};
use crate::{
    SheprdWindow,
    chat::{
        StartError,
        chats::{ChatPane, Menu},
    },
    window::main_window::MainWindow,
};

/// How long a session stays claimed by the chat started for it, until that
/// chat shows: past a start's own deadline and its program's start.
const CLAIM: Duration = Duration::from_secs(30);

/// Sessions a chat was started for in any window, and when, so a second
/// start waits until that chat shows rather than writing the same session.
#[derive(Default)]
struct Claims(HashMap<String, Instant>);

impl Global for Claims {}

/// What a chat's picker read of its project's sessions.
#[derive(Default)]
pub(crate) struct Picker {
    /// The sessions once read, or why they could not be; `None` while the
    /// lookup runs.
    listed: Option<Result<Vec<Resumable>, String>>,
    /// The lookup in flight; replacing it drops the old one.
    task: Option<Task<()>>,
}

/// What the picker shows.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Listed<'a> {
    /// The project's folders and its sessions are still being read.
    Loading,
    /// The traces index could not be read; why.
    Failed(&'a str),
    Rows(&'a [Resumable]),
}

/// Where a session already runs.
pub(crate) struct Running {
    /// The other window showing its chat; `None` for this one.
    pub(crate) window: Option<MainWindow>,
    pub(crate) pane_id: String,
}

/// The index the app keeps of this computer's sessions, to read from any
/// thread.
pub(crate) fn traces_pool(cx: &App) -> Option<StoreReadPool> {
    cx.try_global::<crate::traces::service::Service>()?
        .read_pool()
}

impl SheprdWindow {
    /// Whether this window can continue a session as a chat: it can start
    /// one, on this computer, whose traces index lists the sessions.
    pub(crate) fn can_resume_chat(&self) -> bool {
        self.can_start_chat() && self.chat_route() == Some(crate::chat::Route::Local)
    }

    /// The folder the pane `pane_id` works in: its chat's session's, else
    /// the herdr-core terminal's on this computer, else the pane's own as
    /// Herdr reports it.
    pub(crate) fn pane_folder(&self, pane_id: &str) -> Option<PathBuf> {
        let session = self
            .chats
            .pane(pane_id)
            .and_then(|pane| pane.session.transcript().session.as_ref())
            .and_then(|info| info.cwd.as_deref())
            .map(PathBuf::from);
        if session.is_some() {
            return session;
        }
        if let Some(terminal) = crate::chat::core_pane::terminal_of(pane_id) {
            return self
                .core_terminals
                .reported(&crate::core_terminals::Host::Local, &terminal)
                .and_then(|info| info.cwd.clone());
        }
        let snapshot = self.live.snapshot.as_ref()?;
        let pane = snapshot.panes.iter().find(|pane| pane.pane_id == pane_id)?;
        pane.foreground_cwd
            .clone()
            .or_else(|| pane.cwd.clone())
            .map(PathBuf::from)
    }

    /// The name of the agent in `pane_id`, in its chat or its terminal.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) fn pane_agent(&self, pane_id: &str) -> Option<String> {
        if let Some(pane) = self.chats.pane(pane_id) {
            let agent = pane.session.agent();
            if !agent.is_empty() {
                return Some(agent.to_owned());
            }
        }
        let snapshot = self.live.snapshot.as_ref()?;
        snapshot
            .agents
            .iter()
            .find(|agent| agent.pane_id == pane_id)
            .map(|agent| crate::sidebar::agent_name(agent).to_owned())
    }

    /// Opens the picker over the chat on `pane_id`, taking a typed
    /// `/resume` out of its composer, and reads the project's sessions off
    /// the UI thread.
    pub(in crate::chat) fn open_chat_resume(
        &mut self,
        pane_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pane) = self.chats.pane_mut(pane_id) else {
            return;
        };
        pane.completion = 0;
        if let Some(input) = pane.composer.clone()
            && (asked(input.read(cx).text()) || super::offered(input.read(cx).text()))
        {
            input.update(cx, |input, cx| input.clear(cx));
        }
        if pane.menu != Some(Menu::Resume) {
            self.toggle_chat_menu(pane_id, Menu::Resume, window, cx);
        }
        let folder = self.pane_folder(pane_id);
        let pool = traces_pool(cx);
        let Some(pane) = self.chats.pane_mut(pane_id) else {
            return;
        };
        pane.resume.task = None;
        let (Some(folder), Some(pool)) = (folder, pool) else {
            pane.resume.listed = Some(Ok(Vec::new()));
            return;
        };
        pane.resume.listed = None;
        let found = cx
            .background_executor()
            .spawn(async move { lookup(&pool, &Scope::Project(folder)) });
        let key = pane_id.to_owned();
        pane.resume.task = Some(cx.spawn(async move |this, cx| {
            let listed = found.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(pane) = this.chats.pane_mut(&key) {
                    pane.resume.listed = Some(listed);
                    pane.resume.task = None;
                    cx.notify();
                }
            });
        }));
    }

    /// The sessions the picker over `pane` lists, before its search.
    pub(in crate::chat) fn chat_resumable<'a>(&self, pane: &'a ChatPane) -> Listed<'a> {
        match &pane.resume.listed {
            None => Listed::Loading,
            Some(Err(why)) => Listed::Failed(why),
            Some(Ok(rows)) => Listed::Rows(rows),
        }
    }

    /// The chat of this window running `session`, by its pane's key.
    pub(crate) fn chat_running(&self, session: &str) -> Option<String> {
        self.chats
            .panes()
            .find(|pane| runs(pane.session.transcript(), session))
            .map(|pane| pane.target.pane_id.clone())
    }

    /// The chat running `session` in this window, else in another.
    pub(crate) fn chat_running_anywhere(
        &self,
        session: &str,
        window: &Window,
        cx: &App,
    ) -> Option<Running> {
        if let Some(pane_id) = self.chat_running(session) {
            return Some(Running {
                window: None,
                pane_id,
            });
        }
        let here = window.window_handle().window_id();
        MainWindow::all(cx)
            .into_iter()
            .filter(|other| other.window_id() != here)
            .find_map(|other| {
                let pane_id = other.read(cx).ok()?.chat_running(session)?;
                Some(Running {
                    window: Some(other),
                    pane_id,
                })
            })
    }

    /// Takes `row` from the picker over `pane_id`: shows the chat already
    /// running it, else starts one beside this chat.
    pub(in crate::chat) fn pick_chat_resume(
        &mut self,
        pane_id: &str,
        row: Resumable,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .chats
            .pane(pane_id)
            .is_some_and(|pane| pane.menu == Some(Menu::Resume))
        {
            self.toggle_chat_menu(pane_id, Menu::Resume, window, cx);
        }
        match self.chat_running_anywhere(&row.session, window, cx) {
            Some(running) => {
                if running.window.is_some() || running.pane_id != pane_id {
                    self.show_running_chat(running, window, cx);
                }
            }
            None => {
                let resume = Resume {
                    session: row.session,
                    cwd: PathBuf::from(row.cwd),
                };
                if let Err(error) =
                    self.start_resumed_chat(row.agent, Some(pane_id), resume, true, cx)
                {
                    self.flash_chat_error(&error, cx);
                }
            }
        }
        cx.notify();
    }

    /// Shows the chat that runs a session, in this window or another.
    /// False when this window has nothing to show it in.
    fn show_running_chat(
        &mut self,
        running: Running,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Running {
            window: other,
            pane_id,
        } = running;
        let Some(other) = other else {
            return self.reveal_chat_pane(&pane_id, window, cx);
        };
        cx.defer(move |cx| {
            let _ = other.update(cx, |view, window, cx| {
                window.activate_window();
                view.reveal_chat_pane(&pane_id, window, cx);
            });
        });
        true
    }

    /// Shows the chat on pane `pane_id`: a herdr-core chat's tab in its
    /// workspace, which Herdr 1 knows nothing of, else Herdr 1's pane.
    /// Whether anything showed.
    fn reveal_chat_pane(
        &mut self,
        pane_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use crate::core_terminals::Host;
        match crate::chat::core_pane::parse_key(pane_id) {
            Some((Host::Local, terminal)) => self.show_local_core_terminal(&terminal, window, cx),
            Some((Host::Remote(scope), terminal)) => (self.endpoints.iter())
                .position(|endpoint| crate::browser::scope(endpoint) == scope)
                .is_some_and(|index| self.show_core_terminal_on(index, &terminal, window, cx)),
            None => self.navigate(crate::NavigationTarget::Pane(pane_id), cx),
        }
    }

    /// What Reopen Closed Tab needs of the chat on pane `key`, in workspace
    /// `workspace`: its agent, its folder (else `folder`, its terminal's),
    /// and its session when the agent can load it, which needs this
    /// computer and a prompt sent. None for a chat that runs a custom
    /// command.
    pub(crate) fn closed_chat_tab(
        &self,
        key: &str,
        workspace: &str,
        local: bool,
        folder: Option<PathBuf>,
    ) -> Option<crate::browser::ClosedChatTab> {
        let (agent, _) = self.like_chat(key)?;
        let transcript = self.chats.pane(key)?.session.transcript();
        let info = transcript.session.as_ref();
        let session = info
            .map(|info| info.id.clone())
            .filter(|id| local && convertible(agent) && restore::session_id_is_plain(id))
            .filter(|_| !transcript.entries.is_empty());
        Some(crate::browser::ClosedChatTab {
            workspace_id: workspace.to_owned(),
            agent,
            cwd: (info.and_then(|info| info.cwd.as_deref()).map(PathBuf::from)).or(folder),
            session,
        })
    }

    /// Opens closed chat tab `closed` again, in a new herdr-core tab of its
    /// workspace on `scope`: shows the chat already running its session, else
    /// starts one that continues it, or a fresh chat in its folder when the
    /// agent cannot load it. Says why in a flash and returns false when no
    /// chat could start.
    pub(crate) fn reopen_closed_chat(
        &mut self,
        scope: &crate::browser::Scope,
        closed: &crate::browser::ClosedChatTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(running) = (closed.session.as_deref())
            .and_then(|session| self.chat_running_anywhere(session, window, cx))
        {
            return self.show_running_chat(running, window, cx);
        }
        let purpose = crate::core_terminals::Purpose::Tab {
            focus: true,
            group: None,
            scope: scope.clone(),
            workspace: closed.workspace_id.clone(),
        };
        let (agent, cwd) = (closed.agent, closed.cwd.clone());
        let started = match (&closed.session, &cwd) {
            (Some(session), Some(folder)) => {
                let resume = Resume {
                    session: session.clone(),
                    cwd: folder.clone(),
                };
                self.with_resume(resume, cx, |this, cx| {
                    this.start_core_chat_tab(agent, purpose, None, None, cx)
                })
            }
            _ => self.start_core_chat_tab(agent, purpose, cwd, None, cx),
        };
        if let Err(error) = &started {
            self.flash_chat_error(error, cx);
        }
        cx.notify();
        started.is_ok()
    }

    /// Starts a chat with `agent` that continues `resume`, in a new tab
    /// beside the pane `beside`, else the focused one; shown at once when
    /// `focus`, else left in the background, as `sheprd chat new` does.
    /// Refused while a chat started for the same session has not shown yet,
    /// in any window; callers check first that none runs it.
    pub(crate) fn start_resumed_chat(
        &mut self,
        agent: Agent,
        beside: Option<&str>,
        resume: Resume,
        focus: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), StartError> {
        let core_key = beside.filter(|key| key.starts_with("core:") || key.starts_with("core@"));
        self.with_resume(resume, cx, |this, cx| {
            if let Some(key) = core_key.filter(|_| !focus) {
                this.start_core_chat_beside(agent, key, None, cx)
            } else if let Some(tab) = this.core_chat_group_tab(None, cx) {
                if focus {
                    this.start_core_chat_in_tab(agent, tab, None, cx)
                } else {
                    this.start_core_chat(agent, tab, None, cx)
                }
            } else if this.kept_in_front().is_some() {
                this.start_kept_core_chat(agent, None, None, focus, cx)
            } else {
                let beside = beside.filter(|_| core_key.is_none());
                this.start_chat_with_focus(agent, beside, None, focus)
            }
        })
    }

    /// Runs `start` with `resume` as the chat it starts continues, and
    /// claims the session once it started. Refused while a chat started for
    /// the same session has not shown yet, in any window.
    fn with_resume(
        &mut self,
        resume: Resume,
        cx: &mut Context<Self>,
        start: impl FnOnce(&mut Self, &mut Context<Self>) -> Result<(), StartError>,
    ) -> Result<(), StartError> {
        let now = Instant::now();
        let claims = cx.default_global::<Claims>();
        claims.0.retain(|_, at| now.duration_since(*at) < CLAIM);
        if claims.0.contains_key(&resume.session) {
            return Err(StartError::ResumeStarting);
        }
        let session = resume.session.clone();
        self.chats.resume = Some(resume);
        let started = start(self, cx);
        self.chats.resume = None;
        if started.is_ok() {
            cx.default_global::<Claims>().0.insert(session, now);
        }
        started
    }
}

impl SheprdWindow {
    /// Enter in the picker's search: the first session it lists.
    pub(in crate::chat) fn pick_first_chat_resume(
        &mut self,
        pane_id: &str,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let row = self
            .chats
            .pane(pane_id)
            .and_then(|pane| match self.chat_resumable(pane) {
                Listed::Rows(rows) => super::matching(rows, query).next().cloned(),
                Listed::Loading | Listed::Failed(_) => None,
            });
        if let Some(row) = row {
            self.pick_chat_resume(pane_id, row, window, cx);
        }
    }

    /// The palette's Resume a Chat: the picker over the focused chat, else
    /// a hint that it lists that chat's project.
    pub(crate) fn resume_chat_or_flash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self
            .focused_core_key(window, cx)
            .or_else(|| self.live.snapshot.as_ref()?.focused_pane_id.clone())
            .filter(|key| self.chats.pane(key).is_some());
        match focused {
            Some(pane_id) if self.can_resume_chat() => self.open_chat_resume(&pane_id, window, cx),
            Some(_) => self.show_flash(
                crate::window::Flash::hint(crate::i18n::fl!("chat-resume-unavailable")),
                cx,
            ),
            None => self.show_flash(
                crate::window::Flash::hint(crate::i18n::fl!("chat-resume-needs-chat")),
                cx,
            ),
        }
        cx.notify();
    }
}
