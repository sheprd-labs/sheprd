//! Settings > Agents & chat > Skills. The local catalog is the source.
//! Scanning is read-only. A reviewed change pins both digests and the SSH target.
//! Sheprd's own skills are listed on every computer, installed or not: their
//! text names each computer's commands, so they are installed, never copied.
use crate::{
    agent_skill::{AgentSkill, Choice, NAMES as SHEPRD_SKILLS},
    config::{FontConfig, Theme},
    i18n::fl,
    search_input::SearchInput,
    settings_window::SettingsWindow,
};
use gpui::{App, AppContext, Context, Entity, Subscription};
use sheprd_client::ConnectTarget;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use sync::{Change, Inventory, Source};

mod render;
mod sync;

#[derive(Default)]
pub(in crate::settings_window) struct Page {
    hosts: Vec<Computer>,
    names: BTreeSet<String>,
    counts: BTreeMap<String, Counts>,
    host_issues: Vec<usize>,
    by_host: bool,
    attention: bool,
    skill: String,
    host: usize,
    search: Option<Filters>,
    progress: Option<(usize, usize)>,
    jobs: BTreeMap<usize, Job>,
    review: Vec<Change>,
    detail: Option<Pair>,
    errors: Vec<String>,
    applied: usize,
}

// The page owns cancellation even if the foreground task is waiting for SSH.
struct Job {
    cancelled: Arc<AtomicBool>,
    _deadline: gpui::Task<()>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

struct Filters {
    left: Entity<SearchInput>,
    right: Entity<SearchInput>,
    _watch: [Subscription; 2],
}

struct Computer {
    label: String,
    target: Option<String>,
    scan: Option<Result<Inventory, sync::Error>>,
}

impl Computer {
    fn inventory(&self) -> Option<&Inventory> {
        self.scan.as_ref()?.as_ref().ok()
    }

    fn description(&self) -> String {
        match &self.scan {
            None => fl!("settings-skills-checking"),
            Some(Err(_)) => fl!("settings-skills-unavailable"),
            Some(Ok(inv)) => {
                let os = if inv.is_mac() { "macOS" } else { &inv.system };
                format!("{os} · {}", inv.arch)
            }
        }
    }
}

#[derive(Clone)]
struct Pair {
    host: usize,
    name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Status {
    Setup,
    Different,
    Missing,
    Blocked,
    RemoteOnly,
    Unavailable,
    Ready,
}

fn placeholder(hosts: bool) -> String {
    if hosts {
        fl!("settings-skills-find-host")
    } else {
        fl!("settings-skills-find-skill")
    }
}

#[derive(Default)]
struct Counts {
    installed: usize,
    issues: usize,
}

impl Page {
    fn finish_scan(
        &mut self,
        index: usize,
        result: Result<Inventory, sync::Error>,
    ) -> Option<usize> {
        self.jobs.remove(&index)?;
        let (done, total) = self.progress?;
        if let Ok(inv) = &result {
            self.names.extend(inv.skills.keys().cloned());
        }
        self.names.extend(SHEPRD_SKILLS.map(String::from));
        self.hosts.get_mut(index)?.scan = Some(result);
        if !self.names.contains(&self.skill) {
            self.skill = self.names.first().cloned().unwrap_or_default();
        }
        let completed = done + 1;
        self.progress = (completed < total).then_some((completed, total));
        if completed == total {
            self.summarize();
            return None;
        }
        // Completed plus still running is the first unstarted host.
        let next = completed + self.jobs.len();
        (next < total).then_some(next)
    }

    fn summarize(&mut self) {
        let mut counts = BTreeMap::<String, Counts>::new();
        let mut host_issues = Vec::with_capacity(self.hosts.len());
        for (index, host) in self.hosts.iter().enumerate() {
            let mut issues = 0;
            for name in self.names.iter().filter(|name| self.relevant(index, name)) {
                let count = counts.entry(name.clone()).or_default();
                if host
                    .inventory()
                    .and_then(|i| i.skills.get(name))
                    .is_some_and(|skill| !skill.partial)
                {
                    count.installed += 1;
                }
                if self.status(index, name) != Status::Ready {
                    count.issues += 1;
                    issues += 1;
                }
            }
            host_issues.push(issues);
        }
        self.counts = counts;
        self.host_issues = host_issues;
    }

    fn status(&self, host: usize, name: &str) -> Status {
        let Some(destination) = self.hosts.get(host).and_then(Computer::inventory) else {
            return Status::Unavailable;
        };
        let Some(origin) = self.hosts.first().and_then(Computer::inventory) else {
            return Status::Unavailable;
        };
        let here = origin.skills.get(name);
        let there = destination.skills.get(name);
        if self.is_sheprds(name) {
            return match there {
                None => Status::Missing,
                // An agent there that reads its own directory lacks it.
                Some(copy) if copy.partial => Status::Missing,
                Some(copy) if copy.managed => Status::Ready,
                // The person's own, or a folder that cannot be read.
                Some(_) => Status::Blocked,
            };
        }
        if here.is_some_and(|s| s.digest.is_none()) || there.is_some_and(|s| s.digest.is_none()) {
            return Status::Blocked;
        }
        let Some(source) = here else {
            return Status::RemoteOnly;
        };
        let Some(copy) = there else {
            return Status::Missing;
        };
        if copy.digest != source.digest {
            return Status::Different;
        }
        if name == "bloodshot-short" && (!destination.is_mac() || !destination.missing.is_empty()) {
            return Status::Setup;
        }
        Status::Ready
    }

    /// Whether `name` is a skill Sheprd installs itself. One the person
    /// wrote on this computer under that name is theirs to copy.
    fn is_sheprds(&self, name: &str) -> bool {
        SHEPRD_SKILLS.contains(&name)
            && self
                .hosts
                .first()
                .and_then(Computer::inventory)
                .and_then(|inv| inv.skills.get(name))
                .is_none_or(|skill| skill.managed)
    }

    fn change(&self, pair: &Pair) -> Option<Change> {
        let status = self.status(pair.host, &pair.name);
        let selected = match status {
            Status::Missing => true,
            Status::Different => false,
            Status::Ready
            | Status::Setup
            | Status::Unavailable
            | Status::RemoteOnly
            | Status::Blocked => return None,
        };
        let host = self.hosts.get(pair.host)?;
        let source = if self.is_sheprds(&pair.name) {
            Source::Sheprd
        } else {
            // Copies go out from this computer, never onto it.
            host.target.as_ref()?;
            Source::Copy {
                digest: self
                    .hosts
                    .first()?
                    .inventory()?
                    .skills
                    .get(&pair.name)?
                    .digest
                    .clone()?,
                before: host
                    .inventory()?
                    .skills
                    .get(&pair.name)
                    .and_then(|s| s.digest.clone()),
            }
        };
        Some(Change {
            target: host.target.clone(),
            label: host.target.clone().unwrap_or_else(|| host.label.clone()),
            name: pair.name.clone(),
            source,
            selected,
        })
    }

    fn pairs(&self) -> Vec<Pair> {
        if self.by_host {
            return self
                .names
                .iter()
                .filter(|name| self.relevant(self.host, name))
                .map(|name| Pair {
                    host: self.host,
                    name: name.clone(),
                })
                .collect();
        }
        if self.skill.is_empty() {
            return Vec::new();
        }
        (0..self.hosts.len())
            .filter(|&host| self.relevant(host, &self.skill))
            .map(|host| Pair {
                host,
                name: self.skill.clone(),
            })
            .collect()
    }

    // A skill found only on another host is informational, never a proposed deletion.
    fn relevant(&self, host: usize, name: &str) -> bool {
        if self.is_sheprds(name) {
            return true;
        }
        [0, host].into_iter().any(|index| {
            self.hosts
                .get(index)
                .and_then(Computer::inventory)
                .is_some_and(|inv| inv.skills.contains_key(name))
        })
    }

    fn choose(&mut self, by_host: bool, pair: Option<&Pair>, cx: &mut App) {
        self.by_host = by_host;
        if let Some(pair) = pair {
            self.skill = pair.name.clone();
            self.host = pair.host;
        }
        self.detail = None;
        self.attention = by_host && pair.is_none();
        if let Some(inputs) = &self.search {
            for (input, hosts) in [(&inputs.left, by_host), (&inputs.right, !by_host)] {
                input.update(cx, |field, cx| {
                    field.clear(cx);
                    field.set_placeholder_with(move || placeholder(hosts), cx);
                });
            }
        }
    }

    pub(in crate::settings_window) fn refresh_appearance(
        &self,
        font: &FontConfig,
        theme: &Theme,
        cx: &mut App,
    ) {
        if let Some(inputs) = &self.search {
            for input in [&inputs.left, &inputs.right] {
                input.update(cx, |field, cx| {
                    field.set_appearance(font.clone(), theme.clone(), cx);
                });
            }
        }
    }
}

fn available_target<'a>(
    source: &crate::SheprdWindow,
    endpoint: &'a crate::endpoint::Endpoint,
) -> Option<&'a str> {
    let ConnectTarget::Ssh { target, .. } = &endpoint.connection.target else {
        return None;
    };
    (endpoint.enabled && !source.device_paused(&endpoint.id)).then_some(target)
}

impl SettingsWindow {
    /// Whether a change may still go to `target`; this computer always may.
    fn skill_target_enabled(&self, target: Option<&str>, cx: &App) -> bool {
        let Some(target) = target else {
            return true;
        };
        self.source.upgrade().is_some_and(|source| {
            let source = source.read(cx);
            source
                .endpoints
                .iter()
                .any(|e| available_target(source, e) == Some(target))
        })
    }

    fn start_skill_job(&mut self, index: usize, cx: &mut Context<Self>) -> Arc<AtomicBool> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = cancelled.clone();
        let deadline = cx.background_executor().timer(Duration::from_secs(60));
        let _deadline = cx.spawn(async move |_, _| {
            deadline.await;
            flag.store(true, Ordering::Release);
        });
        self.skills.jobs.insert(
            index,
            Job {
                cancelled: cancelled.clone(),
                _deadline,
            },
        );
        cancelled
    }

    fn skill_hosts(&self, cx: &App) -> Vec<Computer> {
        let mut hosts = vec![Computer {
            label: fl!("settings-skills-here"),
            target: None,
            scan: None,
        }];
        let Some(source) = self.source.upgrade() else {
            return hosts;
        };
        let mut seen = BTreeSet::new();
        let source = source.read(cx);
        for endpoint in &source.endpoints {
            let Some(target) = available_target(source, endpoint) else {
                continue;
            };
            if !seen.insert(target) {
                continue;
            }
            hosts.push(Computer {
                label: endpoint.label.clone(),
                target: Some(target.to_owned()),
                scan: None,
            });
        }
        hosts
    }

    pub(in crate::settings_window) fn open_skills(&mut self, cx: &mut Context<Self>) {
        if self.skills.progress.is_some() {
            return;
        }
        self.init_skill_search(cx);
        self.skills.errors.clear();
        self.skills.applied = 0;
        self.refresh_skills(cx);
    }

    fn init_skill_search(&mut self, cx: &mut Context<Self>) {
        let mut search = |hosts| {
            let font = self.ui_font().clone();
            let theme = self.theme.clone();
            cx.new(|cx| {
                let mut field = SearchInput::new(cx);
                field.set_appearance(font, theme, cx);
                field.set_placeholder_with(move || placeholder(hosts), cx);
                field
            })
        };
        let left = search(self.skills.by_host);
        let right = search(!self.skills.by_host);
        let watch = [
            cx.observe(&left, |_, _, cx| cx.notify()),
            cx.observe(&right, |_, _, cx| cx.notify()),
        ];
        self.skills.search = Some(Filters {
            left,
            right,
            _watch: watch,
        });
    }

    fn refresh_skills(&mut self, cx: &mut Context<Self>) {
        let hosts = self.skill_hosts(cx);
        let page = &mut self.skills;
        let previous = page.hosts.get(page.host).and_then(|h| h.target.as_ref());
        page.host = hosts
            .iter()
            .position(|h| h.target.as_ref() == previous)
            .unwrap_or_default();
        page.hosts = hosts;
        page.names.clear();
        page.counts.clear();
        page.host_issues.clear();
        page.review.clear();
        page.detail = None;
        page.progress = Some((0, page.hosts.len()));
        for index in 0..page.hosts.len().min(4) {
            self.scan_skill_host(index, cx);
        }
        cx.notify();
    }

    fn scan_skill_host(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(host) = self.skills.hosts.get(index) else {
            return;
        };
        let target = host.target.clone();
        let enabled = self.skill_target_enabled(target.as_deref(), cx);
        let cancelled = self.start_skill_job(index, cx);
        let scan = cx.background_executor().spawn(async move {
            if !enabled {
                return Err(sync::Error::Unavailable);
            }
            sync::scan(target.as_deref(), cancelled)
        });
        cx.spawn(async move |this, cx| {
            let result = scan.await;
            let _ = this.update(cx, |view, cx| {
                if let Some(next) = view.skills.finish_scan(index, result) {
                    view.scan_skill_host(next, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_skills(&mut self, cx: &mut Context<Self>) {
        if self.skills.progress.is_some() || self.host.is_some() || self.quitting {
            return;
        }
        if !self.skills.review.iter().any(|c| c.selected) {
            return;
        }
        let mut changes = std::mem::take(&mut self.skills.review);
        changes.retain(|c| c.selected);
        self.skills.errors.clear();
        self.skills.applied = 0;
        let count = changes.len();
        self.skills.progress = Some((0, count));
        cx.notify();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            for (index, change) in changes.into_iter().enumerate() {
                let Ok(job) = this.update(cx, |view, cx| {
                    view.skill_target_enabled(change.target.as_deref(), cx)
                        .then(|| view.start_skill_job(index, cx))
                }) else {
                    return;
                };
                let label = format!("{} · {}", change.label, change.name);
                let sheprd = change.source == Source::Sheprd;
                let result = if let Some(cancelled) = job {
                    let (change, prepared, cancelled) = executor
                        .spawn(async move {
                            let result = sync::prepare(&change, cancelled.clone());
                            (change, result, cancelled)
                        })
                        .await;
                    match prepared {
                        Err(error) => Err(error),
                        Ok(files) => {
                            let Ok(enabled) = this.update(cx, |view, cx| {
                                view.skill_target_enabled(change.target.as_deref(), cx)
                            }) else {
                                return;
                            };
                            if enabled {
                                executor
                                    .spawn(async move { sync::install(&change, files, cancelled) })
                                    .await
                            } else {
                                Err(sync::Error::Unavailable)
                            }
                        }
                    }
                } else {
                    Err(sync::Error::Unavailable)
                };
                if this
                    .update(cx, |view, cx| {
                        let page = &mut view.skills;
                        page.jobs.remove(&index);
                        if let Err(error) = result {
                            page.errors.push(format!(
                                "{label} · {}",
                                crate::notifications::safe_text(&error.to_string(), 180)
                            ));
                        } else {
                            page.applied += 1;
                            // Else an earlier removal would take it off again.
                            if sheprd && AgentSkill::choice(cx) != Some(Choice::Installed) {
                                AgentSkill::choose(Choice::Installed, cx);
                            }
                        }
                        page.progress = Some((index + 1, count));
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update(cx, |view, cx| view.refresh_skills(cx));
        })
        .detach();
    }
}

#[cfg(test)]
mod tests;
