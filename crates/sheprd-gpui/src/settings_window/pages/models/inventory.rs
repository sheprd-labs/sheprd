//! The chat inventory can observe a host rollback while Models is open.
//! Only a fresh answer for this page's host may invalidate its catalog.
use super::{Error, SettingsWindow, failure};
use crate::SheprdWindow;
use gpui::{Context, Entity};
use sheprd_chat_protocol::Agent;
use sheprd_client::ConnectTarget;

impl SettingsWindow {
    pub(in crate::settings_window) fn sync_models_inventory(
        &mut self,
        source: &Entity<SheprdWindow>,
        cx: &mut Context<Self>,
    ) {
        if self.models.saved.is_none() && self.models.running.is_none() {
            return;
        }
        let window = source.read(cx);
        let agents = &window.chats.agents;
        let since = self.models.inventory_revision;
        if since == agents.revision() {
            return;
        }
        self.models.inventory_revision = agents.revision();
        if window.endpoints.iter().any(|ep| {
            let target = &ep.connection.target;
            self.models_target(target) && agents.lost_moltis_since(&ep.id, target, since)
        }) {
            self.models_unavailable(cx);
        }
    }

    fn models_target(&self, target: &ConnectTarget) -> bool {
        match self.models.grant.as_ref() {
            Some(grant) => {
                matches!(target, ConnectTarget::Ssh { target, .. } if target == grant.client.target())
            }
            None => self.host.is_none() && !target.is_remote(),
        }
    }

    pub(super) fn models_unavailable(&mut self, cx: &mut Context<Self>) {
        if self.host.is_some() {
            return self.disconnect_models(cx);
        }
        self.models.stop(cx);
        self.models.invalidate(cx);
        self.models.notice = Some(failure(Error::Incompatible));
        cx.notify();
    }

    pub(super) fn refresh_model_agents(&self, missing_only: bool, cx: &mut Context<Self>) {
        let Some(source) = self.source.upgrade() else {
            return;
        };
        source.update(cx, |window, cx| {
            let hosts: Vec<_> = window
                .endpoints
                .iter()
                .filter(|ep| self.models_target(&ep.connection.target))
                .filter(|ep| {
                    let agents = &window.chats.agents;
                    !missing_only
                        || agents.is_probing(&ep.id)
                        || agents
                            .inventory_for(&ep.id, &ep.connection.target)
                            .is_some_and(|inventory| inventory.get(Agent::Moltis).is_none())
                })
                .map(|ep| ep.id.clone())
                .collect();
            for id in hosts {
                window.probe_chat_agents_for(&id, true, cx);
            }
        });
    }
}
