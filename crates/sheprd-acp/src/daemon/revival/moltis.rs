//! The ACP turn journal restores both in-flight and queued prompts as held
//! rows, with attachments and command IDs. Sending the daemon's text-only
//! copies would bypass review and could repeat a tool or a billable request.

use sheprd_chat_protocol::thread;
use sheprd_daemon::protocol::{ChatRecord, RunState, ShutdownKind};

use super::{INTERRUPTED_APPROVAL_NOTICE, RevivalConfig, SharedDaemon, now_unix_ms};

// An unexpected reboot can roll SQLite back to Idle while the thread's
// atomic journal already contains the interrupted turn. If the worker
// stopped first, the daemon may have persisted Crashed even on clean exit.
fn pending_after_reboot(daemon: &SharedDaemon, record: &ChatRecord) -> bool {
    if record.last_boot_id.as_ref() == Some(&daemon.boot_id) {
        return false;
    }
    match record.run_state {
        RunState::Crashed => {}
        RunState::Idle if daemon.previous_shutdown_kind == ShutdownKind::Unexpected => {}
        _ => return false,
    }
    daemon
        .threads_dir
        .clone()
        .or_else(thread::threads_dir)
        .is_some_and(|dir| {
            crate::session::durable::pending(&dir, record.thread_id).unwrap_or(false)
        })
}

/// Like a manual wake, but never unarchives a chat or creates a replacement
/// conversation. Opening a saved session needs no external network probe.
pub(super) fn restore_locked(
    daemon: &SharedDaemon,
    chat: &ChatRecord,
    config: &RevivalConfig,
) -> bool {
    let id = chat.thread_id;
    let mut record = {
        let state = daemon.lock_state();
        if state.chats.contains_key(&id) {
            return true;
        }
        match state.store.get_chat(&id) {
            Ok(Some(record)) if !record.archived && record.agent == chat.agent => record,
            Ok(_) => return true,
            Err(_) => return false,
        }
    };
    let blocked = record.run_state == RunState::Blocked;
    let interrupted = matches!(record.run_state, RunState::Working | RunState::Resuming)
        || !record.queued_prompts.is_empty();
    let wake = !blocked
        // A previous reboot parks interrupted approvals as Idle.
        && record.blocked_reason.is_none()
        && record.auto_continue
        && config.auto_continue_on_reboot
        && !daemon.is_shutting_down()
        && (interrupted || pending_after_reboot(daemon, &record))
        && crate::daemon::chat::identity::recover(&mut record, daemon.threads_dir.as_deref())
            .is_ok()
        && record.session_id.is_some();
    if wake && daemon.wake_chat_locked(record).is_ok() {
        return true;
    }

    // Keep the original session and queue for a manual retry, including
    // after an upgrade with the worker temporarily disabled.
    daemon.update_revived_chat_if_active(&id, |rec| {
        rec.worker_pid = None;
        rec.last_boot_id = Some(daemon.boot_id.clone());
        rec.updated_at = now_unix_ms();
        rec.run_state = if wake {
            RunState::Crashed
        } else {
            RunState::Idle
        };
        if blocked {
            rec.blocked_reason = Some(INTERRUPTED_APPROVAL_NOTICE.to_owned());
        }
    });
    !wake
}
