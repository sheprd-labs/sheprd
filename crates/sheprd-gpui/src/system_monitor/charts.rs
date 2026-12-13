//! A catalog's graphs filled from a span's columns, ready to paint: each
//! line's values in one shared slice, so drawing a frame copies nothing,
//! the scale each graph draws to, and its legend's latest readings.

use super::{
    catalog::{self, Catalog, Kind, Label, Line, Title},
    columns::Columns,
    format::Unit,
};
use std::sync::Arc;

/// One line, filled.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Shaped {
    pub label: Label,
    pub unit: Unit,
    /// Oldest first; None where there was no reading.
    pub values: Arc<[Option<f32>]>,
    /// The newest reading.
    pub latest: Option<f32>,
    /// The mean of its readings.
    pub mean: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Chart {
    pub title: Title,
    pub unit: Unit,
    pub lines: Vec<Shaped>,
    /// Legend-only readings.
    pub extras: Vec<Shaped>,
    /// What the top of the graph stands for.
    pub ceiling: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Section {
    pub kind: Kind,
    pub charts: Vec<Chart>,
}

/// Every graph of a span, and the span's reach in seconds.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Charts {
    pub sections: Vec<Section>,
    /// Seconds from the oldest point to the newest.
    pub reach: u64,
}

impl Charts {
    pub(crate) fn shape(catalog: &Catalog, columns: &Columns) -> Self {
        let sections = catalog
            .sections
            .iter()
            .map(|section| Section {
                kind: section.kind,
                charts: section
                    .charts
                    .iter()
                    .map(|chart| shape_chart(chart, columns))
                    .collect(),
            })
            .collect();
        let reach = columns
            .newest()
            .zip(columns.oldest())
            .map_or(0, |(newest, oldest)| {
                newest.saturating_sub(oldest).max(0) as u64
            });
        Self { sections, reach }
    }

    pub(crate) fn section(&self, kind: Kind) -> Option<&Section> {
        self.sections.iter().find(|section| section.kind == kind)
    }

    /// The energy the machine used over the span, watt-hours: its whole
    /// power's mean over the time the graphs reach. None where the host
    /// does not measure the whole machine.
    pub(crate) fn energy(&self, catalog: &Catalog) -> Option<f64> {
        let spec = catalog.section(Kind::Power)?.charts.first()?;
        let total = catalog::total_power(spec)?;
        let index = spec.lines.iter().position(|line| line == total)?;
        let mean = self
            .section(Kind::Power)?
            .charts
            .first()?
            .lines
            .get(index)?
            .mean?;
        (self.reach > 0).then(|| f64::from(mean) * self.reach as f64 / 3_600.)
    }
}

fn shape_chart(chart: &catalog::Chart, columns: &Columns) -> Chart {
    let lines: Vec<Shaped> = chart
        .lines
        .iter()
        .map(|line| shape_line(line, columns))
        .collect();
    let peak = lines
        .iter()
        .flat_map(|line| line.values.iter().flatten())
        .fold(0f32, |peak, value| peak.max(*value));
    let ceiling = match chart.unit.ceiling() {
        Some(ceiling) => ceiling.max(peak),
        // Some room over the peak, rounded, and never a zero scale.
        None => super::plot::nice_ceiling(peak),
    };
    Chart {
        title: chart.title.clone(),
        unit: chart.unit,
        extras: chart
            .extras
            .iter()
            .map(|line| shape_line(line, columns))
            .collect(),
        lines,
        ceiling,
    }
}

fn shape_line(line: &Line, columns: &Columns) -> Shaped {
    let values: Arc<[Option<f32>]> = match columns.column(&line.series) {
        Some(column) => match line.of.as_deref().and_then(|of| columns.column(of)) {
            Some(whole) => column
                .iter()
                .zip(whole)
                .map(|(part, whole)| share(*part, *whole))
                .collect(),
            None if line.of.is_some() => vec![None; columns.len()].into(),
            None => column.iter().copied().collect(),
        },
        None => vec![None; columns.len()].into(),
    };
    let latest = values.iter().rev().find_map(|value| *value);
    let (sum, count) = values
        .iter()
        .flatten()
        .fold((0f64, 0u32), |(sum, count), value| {
            (sum + f64::from(*value), count + 1)
        });
    Shaped {
        label: line.label.clone(),
        unit: line.unit,
        values,
        latest,
        mean: (count > 0).then(|| (sum / f64::from(count)) as f32),
    }
}

/// `part` of `whole`, in percent.
fn share(part: Option<f32>, whole: Option<f32>) -> Option<f32> {
    let (part, whole) = (part?, whole?);
    (whole > 0.).then(|| (part / whole * 100.).clamp(0., 100.))
}
