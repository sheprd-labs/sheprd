//! A catalog's graphs filled from a span's columns, ready to paint: each
//! line's values in one shared slice, so drawing a frame copies nothing,
//! the scale each graph draws to, and its legend's latest readings.

use super::{
    catalog::{self, Catalog, Form, Kind, Label, Line, Title},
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
    pub form: Form,
    pub lines: Vec<Shaped>,
    /// Legend-only readings.
    pub extras: Vec<Shaped>,
    /// Whole-chart total series (e.g. `mem.used` share or `p.sys` / summed watts),
    /// for the corner readout, energy and stacked hover totals.
    pub total: Option<Shaped>,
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
        let _whole = catalog::total_power(spec)?;
        let power = self.section(Kind::Power)?.charts.first()?;
        let mean = power
            .total
            .as_ref()
            .and_then(|total| total.mean)
            .or_else(|| power.lines.first().and_then(|line| line.mean))?;
        (self.reach > 0).then(|| f64::from(mean) * self.reach as f64 / 3_600.)
    }
}

/// Combines CPU total usage with GPU busy usage into a single mirrored
/// (`Total ▲▼ GPU`) chart, taking the point-wise max across multiple GPUs
/// as bedside's TUI does. Returns `None` when the host has no GPU busy series,
/// so the CPU panel falls back to a full-height CPU chart.
pub(crate) fn merge_cpu_gpu(cpu: &Chart, gpu: Option<&Section>) -> Option<Chart> {
    let cpu_total = cpu.lines.first()?.clone();
    let busy_cards: Vec<(&Chart, &Shaped)> = gpu?
        .charts
        .iter()
        .filter_map(|chart| {
            let busy = chart.lines.iter().find(|line| line.label == Label::Busy)?;
            Some((chart, busy))
        })
        .collect();
    if busy_cards.is_empty() {
        return None;
    }
    let (gpu_line, extras) = if busy_cards.len() == 1 {
        let (card, busy) = busy_cards[0];
        let label = match &card.title {
            Title::Gpu(name) if !name.is_empty() => Label::Named(name.clone()),
            _ => Label::Gpu,
        };
        let mut gpu_line = busy.clone();
        gpu_line.label = label;
        let extras = card
            .lines
            .iter()
            .filter(|line| line.label != Label::Busy)
            .chain(&card.extras)
            .cloned()
            .collect();
        (gpu_line, extras)
    } else {
        let count = busy_cards
            .iter()
            .map(|(_, busy)| busy.values.len())
            .max()
            .unwrap_or(0)
            .max(cpu_total.values.len());
        let values: Arc<[Option<f32>]> = (0..count)
            .map(|index| {
                busy_cards
                    .iter()
                    .filter_map(|(_, busy)| busy.values.get(index).copied().flatten())
                    .reduce(f32::max)
            })
            .collect();
        (shaped_from(Label::Gpu, Unit::Percent, values), Vec::new())
    };
    Some(Chart {
        title: Title::Cpu,
        unit: Unit::Percent,
        form: Form::Mirrored,
        lines: vec![cpu_total, gpu_line],
        extras,
        total: None,
        ceiling: 100.,
    })
}

fn shape_chart(chart: &catalog::Chart, columns: &Columns) -> Chart {
    let mut lines: Vec<Shaped> = chart
        .lines
        .iter()
        .map(|line| shape_line(line, columns))
        .collect();
    let mut total = chart.total.as_ref().map(|line| shape_line(line, columns));
    if chart.title == Title::Memory
        && chart.form == Form::Stacked
        && let Some(cache_idx) = lines.iter().position(|line| line.label == Label::Cache)
    {
        // Match bedside's disjoint `mem_parts`: cap `Cache` to what the other
        // memory bands and `mem.free` leave out of 100%, so Linux's
        // `Buffers + Cached + SReclaimable` never double-counts pages already
        // included in `mem.used` (`MemTotal - MemAvailable`) or hides free RAM.
        let free = chart
            .reserve
            .as_ref()
            .map(|(series, of)| shape_share(series, of, columns));
        let count = lines[cache_idx].values.len();
        let capped: Arc<[Option<f32>]> = (0..count)
            .map(|index| {
                let raw_cache = lines[cache_idx].values[index]?;
                let used_sum: f32 = lines
                    .iter()
                    .enumerate()
                    .filter(|&(idx, _)| idx != cache_idx)
                    .filter_map(|(_, line)| line.values.get(index).copied().flatten())
                    .map(|value| value.max(0.))
                    .sum();
                let free_pct = free
                    .as_deref()
                    .and_then(|values| values.get(index).copied().flatten())
                    .unwrap_or(0.)
                    .max(0.);
                let rest = (100. - used_sum - free_pct).max(0.);
                Some(raw_cache.min(rest))
            })
            .collect();
        lines[cache_idx] = shaped_from(Label::Cache, Unit::Percent, capped);
    }
    if chart.fill_remainder
        && let Some(cap) = &total
    {
        if lines.is_empty() {
            lines.push(cap.clone());
        } else {
            let remainder: Arc<[Option<f32>]> = (0..cap.values.len())
                .map(|index| {
                    let cap_v = cap.values[index]?;
                    let parts_sum: f32 = lines
                        .iter()
                        .filter_map(|line| line.values.get(index).copied().flatten())
                        .map(|value| value.max(0.))
                        .sum();
                    Some((cap_v - parts_sum).max(0.))
                })
                .collect();
            if remainder.iter().flatten().any(|&value| value > 0.05) {
                lines.push(shaped_from(Label::PowerOther, chart.unit, remainder));
            }
        }
    }
    let form = if chart.form == Form::Mirrored && lines.len() < 2 {
        Form::Lines
    } else {
        chart.form
    };
    if form == Form::Stacked && total.is_none() && lines.len() > 1 {
        let count = lines
            .iter()
            .map(|line| line.values.len())
            .max()
            .unwrap_or(0);
        let summed: Arc<[Option<f32>]> = (0..count)
            .map(|index| {
                let mut saw = false;
                let mut sum = 0f32;
                for line in &lines {
                    if let Some(value) = line.values.get(index).copied().flatten() {
                        saw = true;
                        sum += value.max(0.);
                    }
                }
                saw.then_some(sum)
            })
            .collect();
        total = Some(shaped_from(Label::Total, chart.unit, summed));
    }
    let peak = match form {
        Form::Stacked => {
            let count = lines
                .iter()
                .map(|line| line.values.len())
                .max()
                .unwrap_or(0);
            let stacked_peak = (0..count).fold(0f32, |peak, index| {
                let sum: f32 = lines
                    .iter()
                    .filter_map(|line| line.values.get(index).copied().flatten())
                    .map(|value| value.max(0.))
                    .sum();
                peak.max(sum)
            });
            let total_peak = total
                .iter()
                .flat_map(|line| line.values.iter().flatten())
                .fold(0f32, |peak, value| peak.max(*value));
            stacked_peak.max(total_peak)
        }
        Form::Lines | Form::Mirrored => lines
            .iter()
            .flat_map(|line| line.values.iter().flatten())
            .fold(0f32, |peak, value| peak.max(*value)),
    };
    let ceiling = match chart.unit.ceiling() {
        Some(ceiling)
            if form == Form::Stacked
                || matches!(
                    chart.title,
                    Title::Cpu | Title::Memory | Title::Gpu(_) | Title::Swap | Title::Battery
                ) =>
        {
            ceiling
        }
        Some(ceiling) => ceiling.max(peak),
        // Some room over the peak, rounded, and never a zero scale.
        None => super::plot::nice_ceiling(peak),
    };
    Chart {
        title: chart.title.clone(),
        unit: chart.unit,
        form,
        extras: chart
            .extras
            .iter()
            .map(|line| shape_line(line, columns))
            .collect(),
        lines,
        total,
        ceiling,
    }
}

fn shape_line(line: &Line, columns: &Columns) -> Shaped {
    let values: Arc<[Option<f32>]> = match &line.of {
        Some(of) => shape_share(&line.series, of, columns),
        None => match columns.column(&line.series) {
            Some(column) => column.iter().copied().collect(),
            None => vec![None; columns.len()].into(),
        },
    };
    shaped_from(line.label.clone(), line.unit, values)
}

fn shape_share(series: &str, of: &str, columns: &Columns) -> Arc<[Option<f32>]> {
    match (columns.column(series), columns.column(of)) {
        (Some(column), Some(whole)) => column
            .iter()
            .zip(whole)
            .map(|(part, whole)| share(*part, *whole))
            .collect(),
        _ => vec![None; columns.len()].into(),
    }
}

fn shaped_from(label: Label, unit: Unit, values: Arc<[Option<f32>]>) -> Shaped {
    let latest = values.iter().rev().find_map(|value| *value);
    let (sum, count) = values
        .iter()
        .flatten()
        .fold((0f64, 0u32), |(sum, count), value| {
            (sum + f64::from(*value), count + 1)
        });
    Shaped {
        label,
        unit,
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
