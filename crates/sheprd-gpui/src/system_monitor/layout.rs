//! Where a monitor tab's panels go, decided from the tab's size alone, as
//! bedside's btop view decides (`src/tui/btop/layout.rs` there): values
//! never move a panel, and a panel the host does not report gives its
//! room to the others.
//!
//! - Wide (a grid): CPU (with GPU mirrored below it) across the top of the
//!   left part, memory, disks and network in the band below it, power and
//!   sensors in the band under that, and the processes on the right at the
//!   body's full height. The grid fills the tab; a tab shorter than the
//!   grid's least height scrolls rather than squeezing it.
//! - Medium: CPU across the top, then the other panels two by two, then
//!   the processes across the bottom.
//! - Narrow: one column. CPU, memory and network keep their graphs; disks,
//!   power and sensors fold to one line each, as bedside's narrow boxes
//!   keep only their top rule; then the processes without their user and
//!   pid columns.

use super::catalog::Kind;

/// From this width the panels form the grid.
pub(crate) const GRID_WIDTH: f32 = 960.;
/// From this width (and under [`GRID_WIDTH`]) the panels go two by two.
pub(crate) const PAIRS_WIDTH: f32 = 620.;
/// The least height of the grid's body; a shorter tab scrolls.
pub(crate) const GRID_HEIGHT: f32 = 440.;
/// The height of the header line above the panels.
pub(crate) const HEADER_HEIGHT: f32 = 30.;
/// A panel's height outside the grid.
pub(crate) const PANEL_HEIGHT: f32 = 150.;
/// The processes' height outside the grid.
pub(crate) const LIST_HEIGHT: f32 = 340.;

/// The share of the grid's height each band takes: the CPU, the memory,
/// disks and network band, and the GPU, power and sensors band.
pub(crate) const BAND_WEIGHTS: [f32; 3] = [33., 33., 34.];
/// The share of the grid's width the left part takes; the processes get
/// the rest.
pub(crate) const LEFT_SHARE: f32 = 0.6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Grid,
    Pairs,
    Column,
}

/// The layout for a tab `width` wide.
pub(crate) fn mode(width: f32) -> Mode {
    if width >= GRID_WIDTH {
        Mode::Grid
    } else if width >= PAIRS_WIDTH {
        Mode::Pairs
    } else {
        Mode::Column
    }
}

/// The grid's middle band.
pub(crate) const MIDDLE: [Kind; 3] = [Kind::Memory, Kind::Disks, Kind::Network];
/// The grid's bottom band. Power holds the battery too; GPU lives in the CPU panel.
pub(crate) const BOTTOM: [Kind; 2] = [Kind::Power, Kind::Sensors];
/// Every panel after the CPU, by priority: the order outside the grid.
pub(crate) const PRIORITY: [Kind; 5] = [
    Kind::Memory,
    Kind::Network,
    Kind::Disks,
    Kind::Power,
    Kind::Sensors,
];

/// Whether `kind` keeps its graphs in `mode`, rather than folding to one
/// line.
pub(crate) fn unfolded(kind: Kind, mode: Mode) -> bool {
    mode != Mode::Column || matches!(kind, Kind::Cpu | Kind::Memory | Kind::Network)
}

/// The height the grid's body gets in a tab `height` high.
pub(crate) fn grid_height(height: f32) -> f32 {
    (height - HEADER_HEIGHT).max(GRID_HEIGHT)
}

/// Rows and columns for `cores` per-core meters in a box `height` high and
/// `max_width` wide, plus whether the grid overflows vertically and needs a
/// scroll container. Caps columns to what fits inside `max_width` so high
/// core counts never crush or clip the adjacent CPU graph.
pub(crate) fn core_grid_in(
    cores: usize,
    height: f32,
    max_width: f32,
    row: f32,
    col_width: f32,
    col_gap: f32,
) -> (usize, usize, bool) {
    if cores == 0 {
        return (0, 0, false);
    }
    let fit_rows = ((height / row.max(1.)).floor() as usize).clamp(1, cores);
    let needed_cols = cores.div_ceil(fit_rows);
    let stride = (col_width + col_gap).max(1.);
    let max_cols = (((max_width + col_gap) / stride).floor() as usize).max(1);
    if needed_cols <= max_cols {
        (fit_rows, needed_cols, false)
    } else {
        let rows = cores.div_ceil(max_cols);
        (rows, max_cols, true)
    }
}

/// Rows and columns for `cores` per-core meters in a box `height` high,
/// each row `row` high: as many rows as fit, at least one, then as many
/// columns as the cores need.
#[cfg(test)]
pub(crate) fn core_grid(cores: usize, height: f32, row: f32) -> (usize, usize) {
    if cores == 0 {
        return (0, 0);
    }
    let rows = ((height / row.max(1.)).floor() as usize).clamp(1, cores);
    (rows, cores.div_ceil(rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_width_alone_picks_the_layout() {
        assert_eq!(mode(1400.), Mode::Grid);
        assert_eq!(mode(GRID_WIDTH), Mode::Grid);
        assert_eq!(mode(800.), Mode::Pairs);
        assert_eq!(mode(480.), Mode::Column);
    }

    #[test]
    fn a_narrow_tab_folds_the_lower_panels() {
        for kind in [Kind::Cpu, Kind::Memory, Kind::Network] {
            assert!(unfolded(kind, Mode::Column), "{kind:?}");
        }
        for kind in [Kind::Disks, Kind::Power, Kind::Gpu, Kind::Sensors] {
            assert!(!unfolded(kind, Mode::Column), "{kind:?}");
            assert!(unfolded(kind, Mode::Pairs), "{kind:?}");
        }
    }

    #[test]
    fn a_short_tab_keeps_the_grid_tall_enough() {
        assert_eq!(grid_height(1000.), 1000. - HEADER_HEIGHT);
        assert_eq!(grid_height(300.), GRID_HEIGHT);
    }

    #[test]
    fn cores_fill_rows_then_columns() {
        assert_eq!(core_grid(10, 160., 16.), (10, 1));
        assert_eq!(core_grid(10, 80., 16.), (5, 2));
        assert_eq!(core_grid(64, 128., 16.), (8, 8));
        assert_eq!(core_grid(4, 5., 16.), (1, 4));
        assert_eq!(core_grid(0, 100., 16.), (0, 0));
    }

    #[test]
    fn core_grid_caps_columns_to_available_width_and_enables_scroll() {
        // 64 cores in 120px height (8 rows fit), 320px budget (2 columns of 148px + 12px gap fit):
        // caps to 2 columns × 32 rows with scrolling enabled instead of 8 columns (>1180px).
        assert_eq!(core_grid_in(64, 120., 320., 15., 148., 12.), (32, 2, true));
        // 8 cores in 120px height fits in 1 column without scrolling.
        assert_eq!(core_grid_in(8, 120., 320., 15., 148., 12.), (8, 1, false));
        // Very narrow budget still caps at 1 column and scrolls.
        assert_eq!(core_grid_in(16, 60., 100., 15., 148., 12.), (16, 1, true));
    }
}
