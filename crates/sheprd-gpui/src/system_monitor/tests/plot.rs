//! A graph's geometry: gaps break the line, long lines come down to a
//! point per pixel, and readings scale to the ceiling.
use crate::system_monitor::{
    graph,
    plot::{self, Values},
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
