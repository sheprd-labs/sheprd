//! Resolve a missing native session only from this thread's active segment.

use std::{io, path::Path};

use sheprd_chat_protocol::{Agent, thread};
use sheprd_daemon::protocol::ChatRecord;

use super::{Error, Result};

/// A reboot can fall between the worker's thread write and the daemon's
/// SQLite update. Never borrow the ID of an earlier agent or another folder.
pub(in crate::daemon) fn recover(record: &mut ChatRecord, dir: Option<&Path>) -> Result<()> {
    if record.agent != Agent::Moltis || record.session_id.is_some() {
        return Ok(());
    }
    let Some(dir) = dir.map(Path::to_owned).or_else(thread::threads_dir) else {
        return Ok(());
    };
    let saved = match thread::Record::read(&thread::record_path(&dir, &record.thread_id)) {
        Ok(saved) => saved,
        Err(thread::Error::Io(e)) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(Error::Handshake(e.to_string())),
    };
    let cwd = Path::new(&record.cwd);
    if saved.thread.id != record.thread_id
        || (saved.cwd != cwd && cwd.canonicalize().as_ref().ok() != Some(&saved.cwd))
    {
        return Err(Error::Handshake(
            "saved Moltis thread does not match this workspace".into(),
        ));
    }
    if let Some(current) = saved.thread.current()
        && current.agent == record.agent
    {
        record.session_id.clone_from(&current.session);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::WorkerTracker;
    use sheprd_chat_protocol::{Agent, Change, Harnesses, SessionInfo, Transcript, thread};

    #[test]
    fn switching_agents_cannot_carry_the_previous_session_id() {
        let mut tracker = WorkerTracker::new(thread::ThreadId::random());
        let mut transcript = Transcript::new("Codex");
        let mut harnesses = Harnesses {
            current: Some(Agent::Codex),
            available: vec![Agent::Codex, Agent::Moltis],
        };
        transcript.harnesses = Some(harnesses.clone());
        transcript.session = Some(SessionInfo {
            id: "codex-session".into(),
            restored_entries: Default::default(),
            can_steer: false,
            continued: None,
            cwd: None,
            title: None,
        });
        let initial = tracker.apply_snapshot(&transcript);
        assert_eq!(initial.agent, Some(Agent::Codex));
        assert_eq!(initial.session_id.as_deref(), Some("codex-session"));
        harnesses.current = Some(Agent::Moltis);
        let Some(switched) = tracker.apply_change(Change::Harnesses {
            harnesses: Some(harnesses),
        }) else {
            panic!("missing harness update");
        };
        assert_eq!(switched.agent, Some(Agent::Moltis));
        assert!(switched.session_id.is_none());
    }
}
