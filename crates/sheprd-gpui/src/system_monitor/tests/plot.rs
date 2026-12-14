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

#[test]
fn low_utilization_cpu_gpu_and_memory_stay_proportional_to_100_percent() {
    // Merged CPU/GPU mirrored halves at 10% CPU and 20% GPU against fixed ceiling 100.
    let height = 200.;
    let mid = 100.;
    let cpu = gaps(&[Some(10.), Some(10.)]);
    let gpu = gaps(&[Some(20.), Some(20.)]);
    let cpu_runs = plot::runs_in_band(&cpu, 20., 0., mid, 100., Direction::Up);
    let gpu_runs = plot::runs_in_band(&gpu, 20., mid, height, 100., Direction::Down);
    // 10% of 100px upper half -> 10px above mid (y = 90), NOT at top (y = 0.75).
    assert!((cpu_runs[0][0].1 - 90.).abs() < 0.01, "{cpu_runs:?}");
    // 20% of 100px lower half -> 20px below mid (y = 120), NOT at bottom (y = 199.25).
    assert!((gpu_runs[0][0].1 - 120.).abs() < 0.01, "{gpu_runs:?}");

    // Single-sided CPU at 15% over full 100px height -> y = 85.
    let single = plot::runs(&gaps(&[Some(15.), Some(15.)]), 20., 100., 100.);
    assert!((single[0][0].1 - 85.).abs() < 0.01, "{single:?}");

    // Stacked Memory at 25% total (15% app + 5% wired + 5% cache) fills bottom 25% (y_top = 75).
    let mem_layers = vec![
        gaps(&[Some(15.), Some(15.)]),
        gaps(&[Some(5.), Some(5.)]),
        gaps(&[Some(0.), Some(0.)]),
        gaps(&[Some(5.), Some(5.)]),
    ];
    let mem_bands = plot::stacked_bands(&mem_layers, 20., 100., 100.);
    assert!((mem_bands[3][0][0].1 - 75.).abs() < 0.01, "{mem_bands:?}");
}

#[test]
fn macos_and_linux_power_rails_build_disjoint_stacked_polygons() {
    // macOS power rails: p.cpu + p.gpu + p.ane + p.dram + p.display + Other up to p.sys (ceiling 50 W).
    let mac_layers = vec![
        gaps(&[Some(16.), Some(18.)]),
        gaps(&[Some(1.), Some(2.)]),
        gaps(&[Some(0.), Some(0.)]),
        gaps(&[Some(2.), Some(2.)]),
        gaps(&[Some(5.), Some(5.)]),
        gaps(&[Some(16.), Some(13.)]),
    ];
    let mac_bands = plot::stacked_bands(&mac_layers, 20., 100., 50.);
    assert_eq!(mac_bands.len(), 6);
    // Point 0 sums to 40 / 50 = 80% of 100px -> top sits at y = 20.
    assert!((mac_bands[5][0][0].1 - 20.).abs() < 0.01);
    for idx in 1..6 {
        assert_eq!(mac_bands[idx][0][0].2, mac_bands[idx - 1][0][0].1);
    }

    // Linux power rails: p.pkg + g0.pw (ceiling 400 W).
    let linux_layers = vec![
        gaps(&[Some(80.), Some(90.)]),
        gaps(&[Some(220.), Some(210.)]),
    ];
    let linux_bands = plot::stacked_bands(&linux_layers, 20., 100., 400.);
    assert_eq!(linux_bands.len(), 2);
    // 80 W / 400 W = 20% -> y_top = 80; + 220 W = 300 W / 400 W = 75% -> y_top = 25.
    assert!((linux_bands[0][0][0].1 - 80.).abs() < 0.01);
    assert_eq!(linux_bands[1][0][0].2, linux_bands[0][0][0].1);
    assert!((linux_bands[1][0][0].1 - 25.).abs() < 0.01);
}

#[test]
fn real_linux_and_macos_disjoint_memory_bands_leave_free_headroom_at_100_ceiling() {
    // Disjoint lin-big-omarchy bands (after mem_parts cache cap) at 100px height, ceiling = 100%:
    // sample 0: app 30.04% + wired 1.25% + zram 1.39% + cache 62.99% = 95.67% (4.33% free -> y_top = 4.33px)
    // sample 1: app 14.55% + wired 1.14% + zram 1.39% + cache 66.04% = 83.12% (16.88% free -> y_top = 16.88px)
    let linux_layers = vec![
        gaps(&[Some(30.04), Some(14.55)]),
        gaps(&[Some(1.25), Some(1.14)]),
        gaps(&[Some(1.39), Some(1.39)]),
        gaps(&[Some(62.99), Some(66.04)]),
    ];
    let bands = plot::stacked_bands(&linux_layers, 40., 100., 100.);
    // Top of Cache band sits strictly below ceiling (y=0), matching exact free RAM %.
    assert!(
        (bands[3][0][0].1 - 4.33).abs() < 0.05,
        "{:?}",
        bands[3][0][0]
    );
    assert!(
        (bands[3][0][1].1 - 16.88).abs() < 0.05,
        "{:?}",
        bands[3][0][1]
    );
    // Used + Kernel + Zram top sits at 100 - 32.68 = 67.32px (sample 0) and 82.92px (sample 1).
    assert!((bands[2][0][0].1 - 67.32).abs() < 0.05);
    assert!((bands[2][0][1].1 - 82.92).abs() < 0.05);

    // Real MacBookPro sample: 36.17% app + 10.97% wired + 19.93% comp + 23.27% cache = 90.34% -> y_top = 9.66px.
    let mac_layers = vec![
        gaps(&[Some(36.17), Some(36.17)]),
        gaps(&[Some(10.97), Some(10.97)]),
        gaps(&[Some(19.93), Some(19.93)]),
        gaps(&[Some(23.27), Some(23.27)]),
    ];
    let mac_bands = plot::stacked_bands(&mac_layers, 40., 100., 100.);
    assert!(
        (mac_bands[3][0][0].1 - 9.66).abs() < 0.05,
        "{:?}",
        mac_bands[3][0][0]
    );
}

#[test]
fn downsampling_never_bridges_a_missing_reading_gap() {
    // 300 samples with a single missing reading in the middle, drawn at 96px width.
    let mut raw: Vec<Option<f32>> = vec![Some(50.); 300];
    raw[150] = None;
    let runs = plot::runs(&gaps(&raw), 96., 100., 100.);
    assert_eq!(
        runs.len(),
        2,
        "a single missing sample must split into two runs even when downsampled"
    );
    assert!(runs[0].last().unwrap().0 < runs[1].first().unwrap().0);

    // Same for stacked bands.
    let bands = plot::stacked_bands(&[gaps(&raw)], 96., 100., 100.);
    assert_eq!(bands[0].len(), 2);
}

#[test]
fn signed_range_plots_discharging_battery_below_zero_instead_of_clamping() {
    let values = gaps(&[Some(-20.), Some(-10.), Some(0.), Some(15.)]);
    let (floor, ceiling) = plot::signed_bounds(-20., 15.);
    assert!(floor <= -20. && ceiling >= 15., "({floor}, {ceiling})");
    let runs = plot::runs_in_band_with(&values, None, 40., 0., 100., floor, ceiling, Direction::Up);
    assert_eq!(runs.len(), 1);
    let ys: Vec<f32> = runs[0].iter().map(|(_, y)| *y).collect();
    // -20 W is lower on screen (larger y) than -10 W, which is lower than 0 W, which is lower than +15 W.
    assert!(
        ys[0] > ys[1] && ys[1] > ys[2] && ys[2] > ys[3],
        "negative values are ordered below zero, not clamped: {ys:?}"
    );
}

#[test]
fn timeline_places_points_by_timestamp_and_breaks_across_interruptions() {
    // Samples at t=0, 1, 2, then an interruption until t=100, 101.
    let values = gaps(&[Some(20.), Some(30.), Some(40.), Some(60.), Some(70.)]);
    let timeline = plot::Timeline::new(Arc::from([0, 1, 2, 100, 101]), None);
    let runs = plot::runs_in_band_with(
        &values,
        Some(&timeline),
        101.,
        0.,
        100.,
        0.,
        100.,
        Direction::Up,
    );
    assert_eq!(runs.len(), 2, "interruption splits into two runs: {runs:?}");
    // First run sits near x=0..2; second run sits near x=100..101.
    assert!(runs[0].last().unwrap().0 < 5., "{:?}", runs[0]);
    assert!(runs[1].first().unwrap().0 > 95., "{:?}", runs[1]);
    // Hovering inside the gap returns None; hovering on the end returns the newest timestamp.
    assert_eq!(timeline.index_at(0.5, 5), None);
    assert_eq!(timeline.index_at(1.0, 5), Some(4));
    // Cached history bucket age is relative to current clock, not always 'now'.
    let week_timeline = plot::Timeline::new(Arc::from([1_000, 6_040]), Some(5_040));
    // Bucket [6040, 11080): 30 minutes after it ended, time_at is 11_080 so age is 1_800s.
    assert_eq!(week_timeline.time_at(1.0, Some(5_040)), Some(11_080));
}
