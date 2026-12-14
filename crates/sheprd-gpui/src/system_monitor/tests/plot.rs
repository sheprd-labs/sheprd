//! A graph's geometry: gaps break the line, long lines come down to a
//! point per pixel, and readings scale to the ceiling.
use crate::system_monitor::{
    graph,
    plot::{self, Direction, Values},
};
use std::sync::Arc;

fn gaps(values: &[Option<f32>]) -> Values {
    Values::Gaps(Arc::from(values))
}

#[test]
fn a_missing_reading_breaks_the_line_instead_of_dropping_to_zero() {
    let runs = plot::runs(
        &gaps(&[Some(50.), Some(50.), None, Some(100.)]),
        30.,
        100.,
        100.,
    );
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!(runs[0].len(), 2);
    assert_eq!(runs[1].len(), 1, "a lone reading after the gap");
    // No point at the floor where the reading was missing.
    assert!(runs.iter().flatten().all(|(_, y)| *y < 99.));
}

#[test]
fn readings_scale_to_the_ceiling_inside_the_line_width() {
    let runs = plot::runs(
        &gaps(&[Some(0.), Some(50.), Some(100.), Some(400.)]),
        4.,
        100.,
        100.,
    );
    let ys: Vec<f32> = runs[0].iter().map(|(_, y)| *y).collect();
    assert_eq!(ys, [99.25, 50., 0.75, 0.75], "half, top, and clipped");
    let xs: Vec<f32> = runs[0].iter().map(|(x, _)| *x).collect();
    assert_eq!((xs[0], xs[3]), (0., 4.), "edge to edge");
}

#[test]
fn a_long_line_comes_down_to_a_point_per_pixel() {
    let values: Vec<f32> = (0..1000).map(|index| (index % 2) as f32 * 100.).collect();
    let runs = plot::runs(&Values::Full(values.into()), 100., 50., 100.);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].len(), 100);
    // Each point the mean of the ten readings it covers.
    assert!(runs[0].iter().all(|(_, y)| (*y - 25.).abs() < 0.01));
}

#[test]
fn the_geometry_is_made_once_per_readings_and_size() {
    let values = gaps(&[Some(1.), Some(2.)]);
    let first = plot::cached(&values, 40., 10., 2.);
    let again = plot::cached(&values, 40., 10., 2.);
    assert!(std::rc::Rc::ptr_eq(&first, &again));
    let resized = plot::cached(&values, 80., 10., 2.);
    assert!(!std::rc::Rc::ptr_eq(&first, &resized));
}

#[test]
fn scales_end_on_round_numbers_over_the_peak() {
    assert_eq!(plot::nice_ceiling(0.), 1.);
    assert_eq!(plot::nice_ceiling(9.), 10.);
    assert_eq!(plot::nice_ceiling(10.), 20.);
    assert_eq!(plot::nice_ceiling(2.1), 2.5);
    assert_eq!(plot::nice_ceiling(420.), 500.);
    assert_eq!(plot::nice_ceiling(1300.), 2000.);
}

#[test]
fn the_pointer_falls_on_the_nearest_reading() {
    assert_eq!(graph::index_at(0., 10), 0);
    assert_eq!(graph::index_at(1., 10), 9);
    assert_eq!(graph::index_at(0.5, 3), 1);
    assert_eq!(graph::index_at(0.7, 1), 0);
}

#[test]
fn mirrored_halves_reflect_symmetrically_around_center_baseline() {
    let values = gaps(&[Some(0.), Some(50.), Some(100.)]);
    let height = 100.;
    let mid = 50.;
    let up = plot::runs_in_band(&values, 20., 0., mid, 100., Direction::Up);
    let down = plot::runs_in_band(&values, 20., mid, height, 100., Direction::Down);
    assert_eq!(up.len(), 1);
    assert_eq!(down.len(), 1);
    let up_ys: Vec<f32> = up[0].iter().map(|(_, y)| *y).collect();
    let down_ys: Vec<f32> = down[0].iter().map(|(_, y)| *y).collect();
    // Upper half stays above mid, lower half stays below mid.
    assert!(up_ys.iter().all(|y| *y <= mid), "{up_ys:?}");
    assert!(down_ys.iter().all(|y| *y >= mid), "{down_ys:?}");
    // Higher values move up in the upper half and down in the lower half.
    assert!(up_ys[0] > up_ys[1] && up_ys[1] > up_ys[2], "{up_ys:?}");
    assert!(
        down_ys[0] < down_ys[1] && down_ys[1] < down_ys[2],
        "{down_ys:?}"
    );
    // Exact mirror symmetry around mid.
    for (u, d) in up_ys.iter().zip(&down_ys) {
        assert!(((u + d) - height).abs() < 0.01, "up={u} down={d}");
    }
    // Cached separately by direction.
    let cached_up = plot::cached_band(&values, 20., 0., mid, 100., Direction::Up);
    let cached_down = plot::cached_band(&values, 20., mid, height, 100., Direction::Down);
    assert!(!std::rc::Rc::ptr_eq(&cached_up, &cached_down));
}

#[test]
fn stacked_bands_stack_monotonically_without_overlap() {
    let layers = vec![
        gaps(&[Some(20.), Some(30.), None, Some(50.)]),
        gaps(&[Some(10.), Some(25.), None, Some(40.)]),
        gaps(&[Some(30.), Some(15.), None, Some(40.)]), // last point sums to 130 -> clamps at 100
    ];
    let bands = plot::stacked_bands(&layers, 40., 100., 100.);
    assert_eq!(bands.len(), 3);
    // Gap at index 2 breaks every layer into two runs.
    for layer in &bands {
        assert_eq!(layer.len(), 2);
        assert_eq!(layer[0].len(), 2);
        assert_eq!(layer[1].len(), 1);
    }
    // At every sample: bottom layer sits on y=100, each layer has y_top <= y_bottom,
    // and each upper layer's y_bottom equals the layer below's y_top.
    for run_idx in 0..2 {
        let len = bands[0][run_idx].len();
        for pt in 0..len {
            let (x0, top0, bot0) = bands[0][run_idx][pt];
            let (x1, top1, bot1) = bands[1][run_idx][pt];
            let (x2, top2, bot2) = bands[2][run_idx][pt];
            assert_eq!(x0, x1);
            assert_eq!(x1, x2);
            assert_eq!(bot0, 100.);
            assert!(top0 <= bot0);
            assert_eq!(bot1, top0, "layer 1 sits flush on layer 0");
            assert!(top1 <= bot1);
            assert_eq!(bot2, top1, "layer 2 sits flush on layer 1");
            assert!(top2 <= bot2);
            assert!(top2 >= 0.);
        }
    }
    // Check exact pixel heights at point 0: 20 + 10 + 30 = 60% -> y_tops = 80, 70, 40.
    assert!((bands[0][0][0].1 - 80.).abs() < 0.01);
    assert!((bands[1][0][0].1 - 70.).abs() < 0.01);
    assert!((bands[2][0][0].1 - 40.).abs() < 0.01);
    // Overflow at point 3 (50 + 40 + 40 = 130%) clamps top layer at 0.
    assert!((bands[0][1][0].1 - 50.).abs() < 0.01);
    assert!((bands[1][1][0].1 - 10.).abs() < 0.01);
    assert!((bands[2][1][0].1 - 0.).abs() < 0.01);
    // Cached stacked geometry reuses Rc on repeat calls.
    let first = plot::cached_stacked(&layers, 40., 100., 100.);
    let again = plot::cached_stacked(&layers, 40., 100., 100.);
    assert!(std::rc::Rc::ptr_eq(&first, &again));
}
