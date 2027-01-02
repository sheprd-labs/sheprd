//! Stop controls belong to one chat and transcript, even across asynchronous rail updates.
use super::ChatPane;
use sheprd_chat_protocol::{Activity, Status};

/// A pane ID can be reused. A new chat gets a fresh instance even if it
/// attaches to the same transcript. No route or transcript data enters Luau.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ActivityBinding {
    instance: uuid::Uuid,
    epoch: uuid::Uuid,
}

impl ChatPane {
    /// On cursor resume the greeting arrives before missed changes. A job
    /// that finished while disconnected may still look live until catch-up.
    pub(crate) fn activity_binding(&self) -> Option<ActivityBinding> {
        if !self.attached() || !self.session.catch_up.current() {
            return None;
        }
        self.session.since().map(|cursor| ActivityBinding {
            instance: self.instance,
            epoch: cursor.epoch,
        })
    }

    /// A cached row may outlive its worker. Never queue a new stop from
    /// a reconnecting or exited chat, even if it used to be stoppable.
    pub(crate) fn can_stop_activity(&self, activity: &Activity) -> bool {
        let transcript = self.session.transcript();
        self.activity_binding().is_some()
            && !transcript.read_only
            && matches!(transcript.status, Status::Idle | Status::Working)
            && activity.is_running()
            && activity.stoppable
            && !self.session.stopping(&activity.call_id)
    }
}
