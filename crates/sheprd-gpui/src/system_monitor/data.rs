//! What one monitor page shows of a bedside host, kept between frames:
//! the catalog of its graphs, the live samples taken while the page is
//! open, each stored span's columns as last read, the graphs shaped for
//! the span shown, and the reader's tables. The tick feeds it the host's
//! newest glance and the reader's updates; drawing only reads it.

use super::{
    catalog::Catalog,
    charts::Charts,
    columns::Columns,
    feed::{Part, Update, Wants},
    span::Span,
};
use crate::system_load::{Glance, bedside::records};
use bedside_client::{Info, Listening, Processes, SortKey, proto::alerts::Alerts};
use std::{collections::HashMap, sync::Arc};

#[derive(Debug, Default)]
pub(crate) struct Data {
    /// The newest glance taken, for the header, filesystems and tooltip.
    pub glance: Option<Arc<Glance>>,
    catalog: Option<Arc<Catalog>>,
    /// The series the catalog reads, shared with the reader so it can
    /// tell when they change.
    series: Arc<[Arc<str>]>,
    /// The info the catalog was made from.
    described: Option<Arc<Info>>,
    /// How many series the samples had when it was.
    width: usize,
    live: Columns,
    stored: HashMap<Span, Columns>,
    /// The span [`Self::charts`] was shaped for, and whether its columns
    /// changed since.
    shaped: Option<Span>,
    stale: bool,
    pub charts: Charts,
    pub processes: Option<Processes>,
    pub listening: Option<Listening>,
    pub agents: Option<Vec<records::Agent>>,
    pub jobs: Option<Vec<records::Job>>,
    pub alerts: Option<Alerts>,
    /// Every sensor reading, in bedside's group order.
    pub sensors: Option<Arc<[super::sensors::Entry]>>,
    /// Why each kind's last answer failed, for display.
    pub errors: HashMap<Part, String>,
    /// The host had no bedside connection at the reader's last look.
    pub unlinked: bool,
}

impl Data {
    pub(crate) fn catalog(&self) -> Option<&Catalog> {
        self.catalog.as_deref()
    }

    /// Takes the host's newest glance: a new catalog when the host's info
    /// or series changed, and its sample as the newest live point. True
    /// when something shown changed.
    pub(crate) fn observe(&mut self, glance: &Arc<Glance>) -> bool {
        if self
            .glance
            .as_ref()
            .is_some_and(|seen| Arc::ptr_eq(seen, glance))
        {
            return false;
        }
        self.glance = Some(glance.clone());
        let width = glance.sample.directory().series.len();
        let described = self
            .described
            .as_ref()
            .is_some_and(|info| Arc::ptr_eq(info, &glance.info));
        if !described || width != self.width {
            let catalog = Catalog::of(&glance.info, glance.sample.iter().map(|(name, _)| name));
            if self.catalog.as_deref() != Some(&catalog) {
                self.series = catalog.series().into();
                self.catalog = Some(Arc::new(catalog));
                self.stale = true;
            }
            self.described = Some(glance.info.clone());
            self.width = width;
        }
        if self.live.push(&glance.sample, &self.series) && self.shaped == Some(Span::Live) {
            self.stale = true;
        }
        true
    }

    /// Takes one of the reader's answers. True when something shown
    /// changed.
    pub(crate) fn apply(&mut self, update: Update) -> bool {
        let part = match &update {
            Update::History(..) => Some(Part::History),
            Update::Processes(_) => Some(Part::Processes),
            Update::Listening(_) => Some(Part::Listening),
            Update::Agents(_) => Some(Part::Agents),
            Update::Jobs(_) => Some(Part::Jobs),
            Update::Alerts(_) => Some(Part::Alerts),
            Update::Sensors(_) => Some(Part::Sensors),
            Update::Failed(..) | Update::Unlinked => None,
        };
        if let Some(part) = part {
            self.errors.remove(&part);
            self.unlinked = false;
        }
        match update {
            Update::History(Span::Live, columns) => {
                // The seed goes before the samples taken meanwhile.
                let mut seeded = columns;
                if let Some(sample) = self.glance.as_ref().map(|glance| &glance.sample) {
                    seeded.push(sample, &self.series);
                }
                if seeded.len() > self.live.len() {
                    self.live = seeded;
                }
                self.stale |= self.shaped == Some(Span::Live);
            }
            Update::History(span, columns) => {
                self.stored.insert(span, columns);
                self.stale |= self.shaped == Some(span);
            }
            Update::Processes(processes) => self.processes = Some(processes),
            Update::Listening(listening) => self.listening = Some(listening),
            Update::Agents(agents) => self.agents = Some(agents),
            Update::Jobs(jobs) => self.jobs = Some(jobs),
            Update::Alerts(alerts) => self.alerts = Some(alerts),
            Update::Sensors(sensors) => self.sensors = Some(sensors),
            Update::Failed(part, error) => {
                // The display boundary: the cause says what went wrong.
                self.errors
                    .insert(part, crate::i18n::errors::with_causes(&error));
            }
            Update::Unlinked => {
                let changed = !self.unlinked;
                self.unlinked = true;
                return changed;
            }
        }
        true
    }

    /// Shapes the graphs for `span` when they are not shaped for it yet,
    /// or its columns changed since.
    pub(crate) fn shape(&mut self, span: Span) {
        if self.shaped == Some(span) && !self.stale {
            return;
        }
        let Some(catalog) = &self.catalog else {
            return;
        };
        let columns = match span {
            Span::Live => Some(&self.live),
            stored => self.stored.get(&stored),
        };
        self.charts =
            columns.map_or_else(Charts::default, |columns| Charts::shape(catalog, columns));
        self.shaped = Some(span);
        self.stale = false;
    }

    /// Whether `span`'s history has been read (always, once live).
    pub(crate) fn has(&self, span: Span) -> bool {
        match span {
            Span::Live => !self.live.is_empty(),
            stored => self.stored.contains_key(&stored),
        }
    }

    /// What the reader should ask for, while `active`.
    pub(crate) fn wants(&self, active: bool, span: Span, sort: SortKey) -> Wants {
        Wants {
            active,
            span,
            sort,
            series: self.series.clone(),
        }
    }
}
