//! Provider management. The private pipe belongs to the chat host.
//! Neither login challenges nor draft credentials go through the config writer.
use super::{SettingsWindow, ui};
use crate::{i18n::fl, notifications::safe_text, settings_window::Section};
use gpui::{prelude::*, *};
use sheprd_client::providers::{self, Error, Event, Operation, Request, Snapshot};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use zeroize::Zeroize;

// keep-sorted start
mod account;
mod auxiliary;
mod catalog;
mod connect;
mod inventory;
mod local;
mod manual;
mod remote;
mod render;
#[cfg(test)]
mod tests;
mod tuning;
// keep-sorted end

const PROFILE: &str = "sheprd";

#[derive(Default)]
pub(in crate::settings_window) struct Page {
    #[cfg(test)]
    helper: Option<std::path::PathBuf>,
    saved: Option<Snapshot>,
    blocked: std::collections::HashSet<String>,
    provider_offset: usize,
    warning: Option<String>,
    inventory_revision: u64,
    grant: Option<remote::Grant>,
    _remote_owner: Option<Subscription>,
    auxiliary: Option<auxiliary::Editor>,
    local: Option<local::Panel>,
    form: Option<connect::Form>,
    tuning: Option<tuning::Editor>,
    adding: bool,
    pending: Option<Pending>,
    running: Option<Running>,
    notice: Option<String>,
    expanded: Option<String>,
    offset: usize,
    returning: bool,
}

// These guards also cover denied operations, failed thread creation, and
// queued login events discarded when the page closes.
struct PrivateRequest(Request);

impl Drop for PrivateRequest {
    fn drop(&mut self) {
        if let Operation::Test { draft, .. }
        | Operation::Save { draft, .. }
        | Operation::Oauth { draft, .. }
        | Operation::OauthManual { draft, .. } = &mut self.0.op
        {
            draft.key.zeroize();
        }
    }
}

struct PrivateEvent(Event);

impl Drop for PrivateEvent {
    fn drop(&mut self) {
        if let Event::Login { url, code, .. } = &mut self.0 {
            url.zeroize();
            code.zeroize();
        }
    }
}

struct Pending {
    question: String,
    operation: Operation,
}

struct Running {
    cancel: Arc<AtomicBool>,
    login: Option<Login>,
    refresh_local: bool,
    callback: Option<manual::Callback>,
    message: String,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

struct Login {
    url: String,
    code: Option<String>,
    expires: Instant,
}

impl Drop for Login {
    fn drop(&mut self) {
        self.url.zeroize();
        self.code.zeroize();
    }
}

pub(crate) fn open(
    source: WeakEntity<crate::SheprdWindow>,
    place: crate::settings_window::Place,
    cx: &mut App,
) {
    crate::settings_window::open_place(source, place.clone(), cx);
    crate::settings_window::open::once_open(
        move |view, window, cx| {
            if !view.place().same(&place) {
                return;
            }
            view.select_section(Section::Models, window, cx);
            if view.section == Section::Models {
                view.models.returning = true;
                if view.models.saved.is_some() {
                    view.publish_models(cx);
                }
                cx.notify();
            }
        },
        cx,
    );
}

impl Page {
    fn current(&self, token: &Arc<AtomicBool>) -> bool {
        self.running
            .as_ref()
            .is_some_and(|job| Arc::ptr_eq(token, &job.cancel))
    }

    fn clear_form(&mut self, cx: &mut App) {
        if let Some(form) = self.form.take() {
            form.key
                .update(cx, crate::search_input::SearchInput::clear_secret);
        }
        self.adding = false;
        self.tuning = None;
        self.auxiliary = None;
    }

    fn invalidate(&mut self, cx: &mut App) {
        self.clear_form(cx);
        self.pending = None;
        self.local = None;
        self.saved = None;
        self.blocked.clear();
        self.provider_offset = 0;
        self.expanded = None;
        self.offset = 0;
    }

    fn stop(&mut self, cx: &mut App) {
        if let Some(job) = self.running.take()
            && let Some(callback) = &job.callback
        {
            callback
                .input
                .update(cx, crate::search_input::SearchInput::clear_secret);
        }
    }

    fn progress(&mut self, mut event: PrivateEvent, cx: &mut App) {
        let Some(job) = &mut self.running else { return };
        match &mut event.0 {
            Event::Progress { message } => job.message = safe_text(message, 240),
            Event::Login {
                url,
                code,
                expires_in,
            } => {
                let Some(form) = self.form.as_ref() else {
                    return;
                };
                if job.login.is_some()
                    || !connect::trusted_login(&form.preset.kind, url)
                    || *expires_in == 0
                {
                    self.stop(cx);
                    self.notice = Some(fl!("settings-models-bad-login"));
                    return;
                }
                job.login = Some(Login {
                    url: std::mem::take(url),
                    code: (form.preset.kind != "openai-codex"
                        && crate::chat::device_code(code).is_some())
                    .then(|| std::mem::take(code)),
                    expires: Instant::now() + Duration::from_secs((*expires_in).min(960)),
                });
                job.message = fl!("settings-models-wait");
            }
            Event::Result { .. } | Event::Error { .. } => {}
        }
    }
}

// Endpoints and IDs must read exactly as they will be used. Filtering or
// truncating them could make two different consent destinations look alike.
fn safe_identity(text: &str) -> bool {
    !text.chars().any(sheprd_client::text::unsafe_char)
}

fn failure(error: Error) -> String {
    match error {
        Error::Incompatible | Error::Io(_) => fl!("settings-models-incompatible"),
        Error::Operation { message, .. } => safe_text(&message, 360),
        Error::Cancelled => fl!("settings-models-cancelled"),
        Error::Limit => fl!("settings-models-limit"),
        Error::RemoteDenied | Error::RemoteHandshake | Error::Ssh(_) | Error::UntrustedHost => {
            fl!("settings-models-host-lost")
        }
        Error::Timeout => fl!("settings-models-timeout"),
    }
}

impl SettingsWindow {
    pub(in crate::settings_window) fn open_models(&mut self, cx: &mut Context<Self>) {
        if self.host.is_none() && self.models.saved.is_none() {
            self.run_models(Operation::Snapshot, cx);
        }
    }

    pub(in crate::settings_window) fn close_models(&mut self, cx: &mut Context<Self>) {
        self.models.stop(cx);
        self.models.clear_form(cx);
        self.models = Page::default();
    }

    fn run_models(&mut self, op: Operation, cx: &mut Context<Self>) {
        let request = PrivateRequest(Request::new(PROFILE, op));
        let op = &request.0.op;
        if self.section != Section::Models
            || self.models.running.is_some()
            || self.quitting
            || self.closing.is_some()
        {
            return;
        }
        if !self.permits_models(op, cx) {
            return;
        }
        let remote = self.models.grant.as_ref().map(|grant| grant.client.clone());
        let importing = matches!(op, Operation::Import { .. });
        let manual = matches!(op, Operation::OauthManual { .. });
        let oauth = manual || matches!(op, Operation::Oauth { .. });
        let (callback, receiver) = if manual {
            let (callback, receiver) = self.callback(cx);
            (Some(callback), Some(receiver))
        } else {
            (None, None)
        };
        let preview = matches!(op, Operation::Test { .. });
        let search = matches!(
            op,
            Operation::Local {
                action: providers::LocalAction::Search { .. },
                ..
            }
        );
        let local_status = matches!(
            op,
            Operation::Local {
                action: providers::LocalAction::Status,
                ..
            }
        );
        let refresh_local = matches!(op, Operation::Local { .. }) && !local_status;
        let snapshot_request = matches!(op, Operation::Snapshot);
        if snapshot_request && let Some(source) = self.source.upgrade() {
            self.models.inventory_revision = source.read(cx).chats.agents.revision();
        }
        let loading = snapshot_request || local_status || search;
        let message = match op {
            Operation::Local { action, .. } => local::message(action),
            Operation::Import { .. } => fl!("settings-models-importing"),
            Operation::Snapshot => fl!("settings-models-loading"),
            Operation::Test { .. } | Operation::Save { .. } => fl!("settings-models-validating"),
            Operation::Detect { .. } => fl!("settings-models-detecting"),
            Operation::Oauth { .. } | Operation::OauthManual { .. } => {
                fl!("settings-models-start-login")
            }
            Operation::Refresh { .. }
            | Operation::Enable { .. }
            | Operation::SignOut { .. }
            | Operation::Remove { .. }
            | Operation::Select { .. }
            | Operation::Tune { .. }
            | Operation::Model { .. }
            | Operation::Auxiliary { .. } => fl!("settings-models-updating"),
        };
        let token = Arc::new(AtomicBool::new(false));
        self.models.running = Some(Running {
            cancel: token.clone(),
            message,
            login: None,
            refresh_local,
            callback,
        });
        self.models.pending = None;
        self.models.notice = None;
        self.body_scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();

        let cancel = token.clone();
        let (events, incoming) = async_channel::bounded(2);
        #[cfg(test)]
        let helper = self.models.helper.clone();
        // A browser may be open for minutes. Don't occupy a GPUI executor
        // thread while the private client waits on the user or child pipes.
        let (terminal, result) = async_channel::bounded(1);
        let worker = std::thread::Builder::new()
            .name("models".into())
            .spawn(move || {
                let result = (|| {
                    let progress = |event| {
                        let event = PrivateEvent(event);
                        if importing
                            || (oauth && matches!(event.0, Event::Progress { .. }))
                            || (!oauth && matches!(event.0, Event::Login { .. }))
                        {
                            return;
                        }
                        // Backpressure on the worker, never the UI. Login events
                        // cannot be discarded by a burst of progress updates.
                        let _ = events.send_blocking(event);
                    };
                    if let Some(remote) = remote {
                        if let Some(receiver) = receiver {
                            return remote
                                .run_with_callback(&request.0, &cancel, progress, &receiver);
                        }
                        return remote.run(&request.0, &cancel, progress);
                    }
                    #[cfg(not(test))]
                    let helper = crate::bundled::locate(crate::bundled::SHEPRD_ACP);
                    let path = helper.ok_or(Error::Incompatible)?;
                    if let Some(receiver) = receiver {
                        return providers::run_with_callback(
                            &path, &request.0, &cancel, progress, &receiver,
                        );
                    }
                    providers::run(&path, &request.0, &cancel, progress)
                })();
                drop(request);
                let result = result.and_then(catalog::Catalog::prepare);
                let _ = terminal.send_blocking(result);
            });
        if let Err(err) = worker {
            self.models.stop(cx);
            self.models.notice = Some(failure(Error::Io(err)));
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                #[cfg(not(test))]
                let Ok(event) = incoming.recv().await else {
                    break;
                };
                #[cfg(test)]
                let Some(event) = tests::next_event(&incoming, cx).await else {
                    break;
                };
                let active = this.update(cx, |view, cx| {
                    if !view.current_models_job(&token, cx) {
                        return false;
                    }
                    view.models.progress(event, cx);
                    cx.notify();
                    view.models.current(&token)
                });
                if !matches!(active, Ok(true)) {
                    return;
                }
            }
            let result = result.recv().await.unwrap_or(Err(Error::Incompatible));
            let _ = this.update(cx, |view, cx| {
                if !view.current_models_job(&token, cx) {
                    return;
                }
                view.models.stop(cx);
                match result {
                    Err(Error::Operation { code, .. })
                        if !loading
                            && !preview
                            && matches!(code.as_str(), "cleanup" | "storage") =>
                    {
                        // The helper publishes before syncing and deleting old credentials.
                        // Storage also covers pre-publication errors. Read back once.
                        view.models.invalidate(cx);
                        view.models.warning = Some(if code == "cleanup" {
                            fl!("settings-models-cleanup")
                        } else {
                            fl!("settings-models-storage")
                        });
                        view.run_models(Operation::Snapshot, cx);
                    }
                    Err(Error::Operation { code, .. }) if code == "stale" => {
                        // A sign-out or edit in another helper invalidates
                        // all staged operations, including credential reuse.
                        view.models.invalidate(cx);
                        view.models.notice = Some(fl!("settings-models-stale"));
                    }
                    Err(Error::Operation { .. }) if importing => {
                        view.models.notice = Some(fl!("settings-models-import-error"));
                    }
                    Err(Error::Operation { .. }) if oauth => {
                        view.models.notice = Some(if manual && view.host.is_some() {
                            fl!("settings-models-host-manual-error")
                        } else if manual {
                            fl!("settings-models-manual-error")
                        } else {
                            fl!("settings-models-login-error")
                        });
                    }
                    Err(Error::Operation { .. }) if view.host.is_some() => {
                        view.models.notice = Some(fl!("settings-models-host-error"));
                    }
                    Err(Error::Incompatible | Error::Io(_) | Error::RemoteHandshake) => {
                        // The helper can disappear during any operation. Probe
                        // while we still have the exact remote target.
                        view.refresh_model_agents(false, cx);
                        view.models_unavailable(cx);
                    }
                    Err(_) if view.host.is_some() => view.disconnect_models(cx),
                    Err(err) => view.models.notice = Some(failure(err)),
                    Ok(catalog) if catalog.snapshot.profile != PROFILE => view.close_models(cx),
                    Ok(catalog) if preview => {
                        let snapshot = catalog.snapshot;
                        let preview = view.models.form.as_ref().and_then(|form| {
                            if let Some(id) = &form.id {
                                return snapshot.providers.iter().find(|p| &p.id == id);
                            }
                            snapshot.providers.last()
                        });
                        let names = preview
                            .into_iter()
                            .flat_map(|p| &p.models)
                            .take(5)
                            .map(|m| safe_text(&m.id, 60))
                            .collect::<Vec<_>>();
                        view.models.notice =
                            Some(fl!("settings-models-tested", models = names.join(", ")));
                    }
                    Ok(catalog) => {
                        let snapshot = catalog.snapshot;
                        let empty_search = search
                            && snapshot
                                .local
                                .as_ref()
                                .is_some_and(|state| state.results.is_empty());
                        view.update_local(&snapshot, cx);
                        view.models.accept(snapshot, cx);
                        view.models.blocked = catalog.blocked;
                        if empty_search {
                            view.models.notice = Some(fl!("settings-models-local-none"));
                        }
                        if !search && !local_status {
                            view.publish_models(cx);
                        }
                        if !loading {
                            view.models.notice = Some(fl!("settings-models-saved"));
                            view.refresh_model_agents(false, cx);
                        } else if snapshot_request {
                            view.refresh_model_agents(true, cx);
                        }
                        if catalog.hidden {
                            view.models.notice = Some(fl!("settings-models-hidden"));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn publish_models(&self, cx: &mut Context<Self>) {
        let Some(saved) = self.models.saved.as_ref() else {
            return;
        };
        let ssh = self.models.grant.as_ref().map(|g| g.client.target());
        crate::SheprdWindow::publish_model_choices(ssh, saved, cx);
    }
}

impl Page {
    fn accept(&mut self, mut snapshot: Snapshot, cx: &mut App) {
        if self.grant.is_some() {
            snapshot.imports.clear();
        }
        self.clear_form(cx);
        if !snapshot
            .providers
            .iter()
            .any(|p| Some(&p.id) == self.expanded.as_ref())
        {
            self.expanded = snapshot.providers.first().map(|p| p.id.clone());
            self.offset = 0;
        }
        self.adding = snapshot.providers.iter().all(|p| p.kind == local::KIND);
        self.saved = Some(snapshot);
    }
}
