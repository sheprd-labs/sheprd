//! What the section knows of GitHub webhooks beyond a host's status: which
//! repositories have one of their own (`hooks github status`) and where every
//! webhook of a repository sends (`hooks github list`), read only while the
//! Webhooks section is shown. A repository several hosts have is listed by the
//! first that answers, since GitHub tells each the same.

mod copy;
mod deliveries;
mod section;
#[cfg(test)]
mod tests;

pub(super) use copy::{Copying, What};
pub(super) use deliveries::{Delivered, kind};
pub(crate) use section::ago;

use super::{Action, Error, HostState, Machine, clean, fetch};
use crate::{SheprdWindow, sidebar::ActivityPanel};
use gpui::{prelude::*, *};
use sheprd_automation::report::{RepoConnections, RepoWebhooks};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
    time::{Duration, Instant},
};

/// How often the section's reads are made again while it is shown. Each asks
/// GitHub once per repository.
const EVERY: Duration = Duration::from_secs(60);
/// The most repositories one host is asked to list.
const MAX_REPOSITORIES: usize = 40;
/// How long a command that asks GitHub may stay quiet: two calls of `gh`,
/// each allowed a minute by the daemon's command.
pub(super) const GITHUB_IDLE: Duration = Duration::from_secs(130);

/// A repository's webhooks as one host lists them.
pub(super) struct Listing {
    /// The host that lists it, which "this computer" in it means.
    pub(super) machine: Machine,
    /// `None` until the first answer.
    pub(super) found: Option<Result<Arc<RepoWebhooks>, Arc<Error>>>,
    /// When the host was last asked, so the ones that waited longest go first.
    asked: Option<Instant>,
}

/// What a host said of its repositories' own webhooks.
#[derive(Default)]
struct HostRead {
    at: Option<Instant>,
    task: Option<Task<()>>,
    found: Option<Result<Arc<RepoConnections>, Arc<Error>>>,
}

#[derive(Default)]
pub(crate) struct Webhooks {
    hosts: HashMap<Machine, HostRead>,
    /// By `owner/name`, lowercase.
    pub(super) lists: BTreeMap<String, Listing>,
    /// What the last click asked and the next one confirms.
    pub(super) asking: Option<(Machine, Action)>,
    pub(super) copying: Option<Copying>,
    scroll: ScrollHandle,
    /// The delivery whose details are open: its webhook's script and
    /// trigger, and its place in the list told by when it came.
    pub(super) open_delivery: Option<(String, String, i64, usize)>,
}

/// One repository of the section: what the hosts' reports say of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Repository {
    /// `owner/name`, lowercase.
    pub(super) slug: String,
    /// The host that would connect it: this computer when it has it.
    pub(super) machine: Machine,
    /// What `machine` has: another host's webhook refreshes nothing on it.
    pub(super) link: Link,
}

/// Whether pull requests of a repository follow a webhook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Link {
    /// Its own webhook delivers; when it last did.
    Live(i64),
    /// It has one that GitHub has sent nothing to yet.
    Waiting,
    /// It has one, but nothing GitHub sends reaches the host now, so it is
    /// read on a timer.
    Stopped,
    /// Read from GitHub on a timer.
    Polled,
}

/// Whether deliveries reach `host` now; `here` is whether this computer is
/// set to receive them, which its report may be a moment behind.
fn receives(host: &HostState, here: bool) -> bool {
    host.status().is_some_and(|status| status.receiving) && (here || !host.machine.is_local())
}

/// What a repository's own webhook does on a host, whether deliveries reach
/// it (`receiving`) and when the last one came.
fn own_link(receiving: bool, last_delivery: Option<i64>) -> Link {
    match last_delivery {
        _ if !receiving => Link::Stopped,
        Some(at) => Link::Live(at),
        None => Link::Waiting,
    }
}

impl Webhooks {
    /// Reads every host again at the next tick.
    pub(super) fn refresh(&mut self) {
        for host in self.hosts.values_mut() {
            host.at = None;
        }
    }

    /// The repositories to show, by name, from what `hosts` report and what
    /// each said of those not connected.
    /// `here` is whether this computer is set to receive webhooks.
    pub(super) fn repositories(&self, hosts: &[HostState], here: bool) -> Vec<Repository> {
        let mut found: BTreeMap<String, Repository> = BTreeMap::new();
        for host in hosts {
            for (slug, link) in self.links(host, here) {
                let entry = found.entry(slug.clone()).or_insert_with(|| Repository {
                    slug,
                    machine: host.machine.clone(),
                    link,
                });
                if entry.machine == host.machine {
                    entry.link = entry.link.better(link);
                } else if host.machine.is_local() {
                    entry.machine = host.machine.clone();
                    entry.link = link;
                }
            }
        }
        found.into_values().collect()
    }

    /// `host`'s repositories: those with a webhook, and those without.
    fn links(&self, host: &HostState, here: bool) -> Vec<(String, Link)> {
        let mut links = Vec::new();
        let receiving = receives(host, here);
        for hook in host.status().map_or(&[][..], |status| &status.webhooks) {
            if let Some(repo) = &hook.repo {
                let link = match &hook.script {
                    // A trigger's own does not refresh pull requests alone.
                    Some(_) => Link::Polled,
                    None => own_link(receiving && !hook.out_of_date, hook.last_delivery),
                };
                links.push((repo.to_ascii_lowercase(), link));
            }
        }
        if let Some(Ok(said)) = self
            .hosts
            .get(&host.machine)
            .and_then(|read| read.found.as_ref())
        {
            links.extend(
                said.not_connected
                    .iter()
                    .map(|slug| (slug.to_ascii_lowercase(), Link::Polled)),
            );
        }
        links
    }

    /// Why `machine` could not say which repositories it has.
    pub(super) fn host_error(&self, machine: &Machine) -> Option<&Error> {
        match self.hosts.get(machine)?.found.as_ref()? {
            Err(error) => Some(error),
            Ok(_) => None,
        }
    }

    /// Whether any host is still being asked.
    pub(super) fn reading(&self) -> bool {
        self.hosts.values().any(|read| read.task.is_some())
    }

    /// The repositories `machine` lists this time: its own that no other
    /// host lists already, those asked about longest ago first.
    fn claim(&mut self, machine: &Machine, slugs: BTreeSet<String>) -> Vec<String> {
        let mut claimed = Vec::new();
        let mut slugs: Vec<_> = slugs.into_iter().collect();
        slugs.sort_by_key(|slug| self.lists.get(slug).and_then(|list| list.asked));
        for slug in slugs {
            let taken = self.lists.get(&slug).is_some_and(|list| {
                list.machine != *machine && !matches!(list.found, Some(Err(_)))
            });
            if taken || claimed.len() >= MAX_REPOSITORIES {
                continue;
            }
            // What was listed stays shown while it is read again.
            let list = self.lists.entry(slug.clone()).or_insert_with(|| Listing {
                machine: machine.clone(),
                found: None,
                asked: None,
            });
            if list.machine != *machine {
                *list = Listing {
                    machine: machine.clone(),
                    found: None,
                    asked: None,
                };
            }
            claimed.push(slug);
        }
        claimed
    }

    /// Drops what hosts no longer reached said.
    fn keep(&mut self, hosts: &[Machine]) {
        self.hosts.retain(|machine, _| hosts.contains(machine));
        self.lists.retain(|_, list| hosts.contains(&list.machine));
    }
}

impl Link {
    /// The better of what one host's webhooks for a repository say: a
    /// script's own beside the one that refreshes pull requests.
    fn better(self, other: Self) -> Self {
        match (self, other) {
            (Self::Live(a), Self::Live(b)) => Self::Live(a.max(b)),
            (live @ Self::Live(_), _) | (_, live @ Self::Live(_)) => live,
            (Self::Waiting, _) | (_, Self::Waiting) => Self::Waiting,
            (Self::Stopped, _) | (_, Self::Stopped) => Self::Stopped,
            (Self::Polled, Self::Polled) => Self::Polled,
        }
    }
}

impl SheprdWindow {
    /// The Webhooks section was picked: reads what is due at once.
    pub(crate) fn webhooks_section_opened(&mut self, cx: &mut Context<Self>) {
        self.automations.webhooks.asking = None;
        self.read_automation_webhooks(cx);
    }

    /// How many repositories have a webhook to this computer; `None` until
    /// it was read.
    pub(crate) fn connected_repositories(&self) -> Option<usize> {
        let status = self.automations.host(&Machine::Local)?.status()?;
        let slugs: BTreeSet<_> = status
            .webhooks
            .iter()
            .filter_map(|hook| hook.repo.as_ref())
            .map(|repo| repo.to_ascii_lowercase())
            .collect();
        Some(slugs.len())
    }

    /// What `owner/name`'s own webhook to this computer does for its pull
    /// requests.
    pub(crate) fn repository_link(&self, slug: &str) -> Option<Link> {
        let host = self.automations.host(&Machine::Local)?;
        let status = host.status()?;
        let receiving = self.host_receives(host);
        status
            .webhooks
            .iter()
            .find(|hook| {
                hook.script.is_none()
                    && hook
                        .repo
                        .as_ref()
                        .is_some_and(|repo| repo.eq_ignore_ascii_case(slug))
            })
            .map(|hook| own_link(receiving && !hook.out_of_date, hook.last_delivery))
    }

    /// Whether what GitHub sends reaches `host` now.
    pub(super) fn host_receives(&self, host: &HostState) -> bool {
        receives(host, self.receives_webhooks())
    }

    /// Whether this computer is set to receive webhooks. The demo's samples
    /// come without the setting.
    pub(super) fn receives_webhooks(&self) -> bool {
        self.config.remote.webhooks || crate::demo::active()
    }

    /// Opens Settings where webhooks are turned on.
    fn open_webhook_settings(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        crate::settings_window::open_remote(cx.entity().downgrade(), cx);
    }

    /// Asks each host that is due, when the section is shown.
    pub(super) fn read_automation_webhooks(&mut self, cx: &mut Context<Self>) {
        if self.activity_section() != Some(ActivityPanel::Webhooks) {
            return;
        }
        let now = Instant::now();
        let machines: Vec<Machine> = self
            .automations
            .hosts
            .iter()
            .map(|host| host.machine.clone())
            .collect();
        self.automations.webhooks.keep(&machines);
        let due: Vec<_> = self
            .automations
            .hosts
            .iter()
            .filter(|host| host.status().is_some())
            .filter(
                |host| match self.automations.webhooks.hosts.get(&host.machine) {
                    Some(read) => {
                        read.task.is_none()
                            && read.at.is_none_or(|at| {
                                now.saturating_duration_since(at)
                                    >= crate::stagger::period(&host.machine, EVERY)
                            })
                    }
                    None => true,
                },
            )
            .map(|host| (host.machine.clone(), host.host.clone()))
            .collect();
        for (machine, host) in due {
            let cancelled = self.automations.cancelled();
            let key = machine.clone();
            let task = cx.spawn(async move |this, cx| {
                let (asked, stop) = (host.clone(), cancelled.clone());
                let found = cx
                    .background_executor()
                    .spawn(async move { fetch::repo_connections(&asked, &stop) })
                    .await;
                let Ok(claimed) = this.update(cx, |this, cx| {
                    cx.notify();
                    this.install_repo_connections(&machine, found)
                }) else {
                    return;
                };
                // One at a time: each is a call of `gh` on that host.
                let mut left = false;
                for slug in claimed {
                    // Nobody reads on for a section that was left.
                    match this.update(cx, |this, _| this.ask_webhooks_of(&slug, &machine)) {
                        Ok(true) => {}
                        Ok(false) => {
                            left = true;
                            break;
                        }
                        Err(_) => return,
                    }
                    let (asked, stop) = (host.clone(), cancelled.clone());
                    let repo = slug.clone();
                    let found = cx
                        .background_executor()
                        .spawn(async move { fetch::repo_webhooks(&asked, &repo, &stop) })
                        .await;
                    let shown = this.update(cx, |this, cx| {
                        if let Some(list) = this
                            .automations
                            .webhooks
                            .lists
                            .get_mut(&slug)
                            .filter(|list| list.machine == machine)
                        {
                            list.found = Some(found.map(Arc::new).map_err(Arc::new));
                        }
                        cx.notify();
                    });
                    if shown.is_err() {
                        return;
                    }
                }
                let _ = this.update(cx, |this, cx| {
                    if let Some(read) = this.automations.webhooks.hosts.get_mut(&machine) {
                        read.task = None;
                        if left {
                            // The rest is read as soon as it is shown again.
                            read.at = None;
                        }
                    }
                    cx.notify();
                });
            });
            let read = self.automations.webhooks.hosts.entry(key).or_default();
            read.at = Some(now);
            read.task = Some(task);
        }
    }

    /// Whether `machine` should still be asked for `slug`'s webhooks, as the
    /// section is shown; notes when it was.
    fn ask_webhooks_of(&mut self, slug: &str, machine: &Machine) -> bool {
        if self.activity_section() != Some(ActivityPanel::Webhooks) {
            return false;
        }
        if let Some(list) = self
            .automations
            .webhooks
            .lists
            .get_mut(slug)
            .filter(|list| list.machine == *machine)
        {
            list.asked = Some(Instant::now());
        }
        true
    }

    /// Keeps what `machine` said, and the repositories it is to list.
    fn install_repo_connections(
        &mut self,
        machine: &Machine,
        found: Result<RepoConnections, Error>,
    ) -> Vec<String> {
        let webhooks = &mut self.automations.webhooks;
        if let Some(read) = webhooks.hosts.get_mut(machine) {
            read.found = Some(found.map(Arc::new).map_err(Arc::new));
        }
        let Some(host) = self
            .automations
            .hosts
            .iter()
            .find(|h| h.machine == *machine)
        else {
            return Vec::new();
        };
        // Only their names count here.
        let slugs = webhooks.links(host, true).into_iter().map(|(slug, _)| slug);
        let slugs = slugs.collect();
        webhooks.claim(machine, slugs)
    }

    /// A button for something that cannot be undone here: the first click
    /// asks, with `sure` in its place, and the second does it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn automation_sure_button(
        &self,
        id: impl Into<SharedString>,
        icon: &'static str,
        label: String,
        sure: String,
        host: &HostState,
        action: Action,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let asked = self
            .automations
            .webhooks
            .asking
            .as_ref()
            .is_some_and(|(machine, asked)| *machine == host.machine && *asked == action);
        let doing = host.doing(&action);
        let danger = rgb(self.theme.ink(self.theme.palette[1]));
        let machine = host.machine.clone();
        let label = match (doing, asked) {
            (true, _) => action.doing(),
            (false, true) => sure,
            (false, false) => label,
        };
        self.automation_button(id, icon, label)
            .text_color(danger)
            .when(asked && !doing, |button| button.border_color(danger))
            .when(host.busy.is_some() && !doing, |button| button.opacity(0.5))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if asked {
                    this.automations.webhooks.asking = None;
                    this.automation_action(&machine, action.clone(), cx);
                } else {
                    this.automations.webhooks.asking = Some((machine.clone(), action.clone()));
                }
                cx.notify();
            }))
            .into_any_element()
    }
}

/// What GitHub's or another computer's strings are cut to once read.
pub(super) fn cleaned(mut list: RepoWebhooks) -> RepoWebhooks {
    const NAME: usize = 256;
    list.repo = clean::line(&list.repo, NAME);
    for hook in &mut list.hooks {
        hook.host = clean::line(&hook.host, NAME);
        for text in [
            &mut hook.computer,
            &mut hook.trigger,
            &mut hook.last_response,
        ]
        .into_iter()
        .flatten()
        {
            *text = clean::line(text, NAME);
        }
        for name in &mut hook.claimed_by {
            *name = clean::line(name, NAME);
        }
        // Not shown, and for this computer's own it holds the token.
        hook.url = None;
    }
    list
}
