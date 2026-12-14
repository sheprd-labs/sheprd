//! A monitor graph painted on a canvas: each line a smooth 1.5 px path
//! with a soft fill under it fading toward the baseline, over two or three
//! faint gridlines, broken where readings are missing. The geometry is
//! made once per readings and size ([`super::plot::cached`]); a frame only
//! turns it into paths. A pointer over a graph draws a thin crosshair at
//! its reading and sets [`Hover`], which the panel reads for its readout.

use super::plot::{self, BandRun, Direction, Runs, Timeline, Values};
use crate::config::{Theme, mix};
use gpui::*;
use std::{cell::RefCell, rc::Rc};

/// The palette slots lines take, in order: blue, green, yellow, magenta,
/// cyan, red, and the bright ones after.
const COLORS: [usize; 8] = [4, 2, 3, 5, 6, 1, 12, 10];

/// The color of line `index`.
pub(crate) fn color(theme: &Theme, index: usize) -> u32 {
    theme.ink(theme.palette[COLORS[index % COLORS.len()]])
}

/// The graph the pointer is over, and where across it (0 to 1).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Hovered {
    pub key: SharedString,
    pub at: f32,
}

/// Which graph is hovered, shared by a page's graphs.
pub(crate) type Hover = Rc<RefCell<Option<Hovered>>>;

/// How a graph's series are laid out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Independent lines from the bottom baseline upward.
    #[default]
    Lines,
    /// Disjoint filled bands stacked monotonically from the bottom upward.
    Stacked,
    /// First series growing upward from the center baseline, second mirrored downward.
    Mirrored,
}

/// How a graph is drawn.
pub(crate) struct Style {
    /// Faint gridlines at a quarter, half and three quarters.
    pub grid: bool,
    /// Line, stacked layer-cake, or mirrored split layout.
    pub mode: Mode,
    /// Lower bound of the y axis (0 for nonnegative series; negative for signed).
    pub floor: f32,
    /// Optional timestamps for horizontal placement, gap breaking, and hover lookup.
    pub timeline: Option<Timeline>,
    /// Its name for [`Hover`]; None: it does not answer the pointer.
    pub hover: Option<(Hover, SharedString)>,
}

/// The reading index `at` (0 to 1) falls on in `count` readings.
#[cfg(test)]
pub(crate) fn index_at(at: f32, count: usize) -> usize {
    if count <= 1 {
        return 0;
    }
    ((at.clamp(0., 1.) * (count - 1) as f32).round() as usize).min(count - 1)
}

fn hover_index(timeline: Option<&Timeline>, at: f32, count: usize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    match timeline {
        Some(timeline) => timeline.index_at(at, count),
        None if count == 1 => Some(0),
        None => Some(((at.clamp(0., 1.) * (count - 1) as f32).round() as usize).min(count - 1)),
    }
}

/// `lines` drawn across `[style.floor, ceiling]` on the canvas; the caller sizes it.
pub(crate) fn graph(
    lines: Vec<(Values, u32)>,
    ceiling: f32,
    theme: &Theme,
    style: Style,
) -> Canvas<()> {
    let grid_color = mix(theme.surface, theme.foreground, 9);
    let center_color = mix(theme.surface, theme.foreground, 26);
    let cross_color = mix(theme.surface, theme.foreground, 45);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let mirrored = style.mode == Mode::Mirrored && lines.len() >= 2;
            let mid = (height * 0.5).round();
            let floor = style.floor;
            let span = (ceiling - floor).max(f32::EPSILON);
            let zero_y = (height - ((0. - floor) / span).clamp(0., 1.) * height).clamp(0., height);
            let timeline = style.timeline.as_ref();
            if style.grid {
                let shares: &[f32] = if mirrored {
                    &[0.25, 0.75]
                } else {
                    &[0.25, 0.5, 0.75]
                };
                for &share in shares {
                    window.paint_quad(fill(
                        Bounds::new(
                            point(
                                bounds.origin.x,
                                bounds.origin.y + px((height * share).round()),
                            ),
                            size(bounds.size.width, px(1.)),
                        ),
                        rgb(grid_color),
                    ));
                }
            }
            if mirrored {
                window.paint_quad(fill(
                    Bounds::new(
                        point(bounds.origin.x, bounds.origin.y + px(mid)),
                        size(bounds.size.width, px(1.)),
                    ),
                    rgb(center_color),
                ));
            } else if floor < 0. && ceiling > 0. {
                window.paint_quad(fill(
                    Bounds::new(
                        point(bounds.origin.x, bounds.origin.y + px(zero_y.round())),
                        size(bounds.size.width, px(1.)),
                    ),
                    rgb(center_color),
                ));
            }
            match style.mode {
                Mode::Lines => {
                    for (values, color) in &lines {
                        let runs = plot::cached_band_with(
                            values,
                            timeline,
                            width,
                            0.,
                            height,
                            floor,
                            ceiling,
                            Direction::Up,
                        );
                        paint_line_runs(
                            window,
                            bounds,
                            &runs,
                            zero_y,
                            Direction::Up,
                            *color,
                            (0.25, 0.),
                        );
                    }
                }
                Mode::Mirrored if mirrored => {
                    let (upper_values, upper_color) = &lines[0];
                    let upper_runs = plot::cached_band_with(
                        upper_values,
                        timeline,
                        width,
                        0.,
                        mid,
                        0.,
                        ceiling,
                        Direction::Up,
                    );
                    paint_line_runs(
                        window,
                        bounds,
                        &upper_runs,
                        mid,
                        Direction::Up,
                        *upper_color,
                        (0.32, 0.05),
                    );
                    let (lower_values, lower_color) = &lines[1];
                    let lower_runs = plot::cached_band_with(
                        lower_values,
                        timeline,
                        width,
                        mid,
                        height,
                        0.,
                        ceiling,
                        Direction::Down,
                    );
                    paint_line_runs(
                        window,
                        bounds,
                        &lower_runs,
                        mid,
                        Direction::Down,
                        *lower_color,
                        (0.32, 0.05),
                    );
                }
                Mode::Mirrored => {
                    for (values, color) in &lines {
                        let runs = plot::cached_band_with(
                            values,
                            timeline,
                            width,
                            0.,
                            height,
                            floor,
                            ceiling,
                            Direction::Up,
                        );
                        paint_line_runs(
                            window,
                            bounds,
                            &runs,
                            zero_y,
                            Direction::Up,
                            *color,
                            (0.25, 0.),
                        );
                    }
                }
                Mode::Stacked => {
                    let layer_values: Vec<Values> =
                        lines.iter().map(|(values, _)| values.clone()).collect();
                    let bands =
                        plot::cached_stacked_with(&layer_values, timeline, width, height, ceiling);
                    for ((_, color), layer_runs) in lines.iter().zip(bands.iter()) {
                        for run in layer_runs {
                            paint_stacked_band(window, bounds, run, *color);
                        }
                    }
                }
            }
            let Some((hover, key)) = style.hover.as_ref() else {
                return;
            };
            let hovered = hover
                .borrow()
                .as_ref()
                .filter(|hovered| hovered.key == *key)
                .map(|hovered| hovered.at);
            if let Some(share) = hovered {
                let at = |x: f32, y: f32| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
                let x = (share * width).round();
                window.paint_quad(fill(
                    Bounds::new(at(x, 0.), size(px(1.), bounds.size.height)),
                    rgb(cross_color),
                ));
                let scale = ceiling.max(f32::EPSILON);
                match style.mode {
                    Mode::Stacked => {
                        let mut acc = 0f32;
                        for (values, color) in &lines {
                            if let Some(index) = hover_index(timeline, share, values.len())
                                && let Some(value) = values.get(index).filter(|value| *value > 0.)
                            {
                                acc = (acc + value).min(ceiling);
                                let y = height - (acc / scale).clamp(0., 1.) * height;
                                paint_dot(window, at(x, y), *color);
                            }
                        }
                    }
                    Mode::Mirrored if mirrored => {
                        let (upper_values, upper_color) = &lines[0];
                        if let Some(index) = hover_index(timeline, share, upper_values.len())
                            && let Some(value) = upper_values.get(index)
                        {
                            let y = mid - (value / scale).clamp(0., 1.) * mid;
                            paint_dot(window, at(x, y), *upper_color);
                        }
                        let (lower_values, lower_color) = &lines[1];
                        if let Some(index) = hover_index(timeline, share, lower_values.len())
                            && let Some(value) = lower_values.get(index)
                        {
                            let y = mid + (value / scale).clamp(0., 1.) * (height - mid);
                            paint_dot(window, at(x, y), *lower_color);
                        }
                    }
                    Mode::Lines | Mode::Mirrored => {
                        for (values, color) in &lines {
                            if let Some(index) = hover_index(timeline, share, values.len())
                                && let Some(value) = values.get(index)
                            {
                                let y = height - ((value - floor) / span).clamp(0., 1.) * height;
                                paint_dot(window, at(x, y), *color);
                            }
                        }
                    }
                }
            }
            let (hover, key) = (hover.clone(), key.clone());
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let inside = bounds.contains(&event.position);
                let mut current = hover.borrow_mut();
                let ours = current.as_ref().is_some_and(|hovered| hovered.key == key);
                if inside {
                    let at = f32::from(event.position.x - bounds.origin.x) / width.max(1.);
                    let next = Hovered {
                        key: key.clone(),
                        at: at.clamp(0., 1.),
                    };
                    if current.as_ref() != Some(&next) {
                        *current = Some(next);
                        window.refresh();
                    }
                } else if ours {
                    *current = None;
                    window.refresh();
                }
            });
        },
    )
}

fn paint_dot(window: &mut Window, center: Point<Pixels>, color: u32) {
    window.paint_quad(
        fill(
            Bounds::new(
                point(center.x - px(2.5), center.y - px(2.5)),
                size(px(5.), px(5.)),
            ),
            rgb(color),
        )
        .corner_radii(px(2.5)),
    );
}

fn paint_line_runs(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    runs: &Runs,
    baseline_y: f32,
    direction: Direction,
    color: u32,
    (edge_alpha, base_alpha): (f32, f32),
) {
    let at = |x: f32, y: f32| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
    let line = Hsla::from(rgb(color));
    for run in runs.iter() {
        let (Some(first), Some(last)) = (run.first(), run.last()) else {
            continue;
        };
        if run.len() == 1 {
            window.paint_quad(fill(
                Bounds::new(at(first.0 - 1., first.1 - 1.), size(px(2.), px(2.))),
                line,
            ));
            continue;
        }
        let mut area = PathBuilder::fill();
        area.move_to(at(first.0, baseline_y));
        for (x, y) in run {
            area.line_to(at(*x, *y));
        }
        area.line_to(at(last.0, baseline_y));
        area.close();
        if let Ok(area) = area.build() {
            let (top_stop, bottom_stop) = match direction {
                Direction::Up => (edge_alpha, base_alpha),
                Direction::Down => (base_alpha, edge_alpha),
            };
            window.paint_path(
                area,
                linear_gradient(
                    180.,
                    linear_color_stop(line.opacity(top_stop), 0.),
                    linear_color_stop(line.opacity(bottom_stop), 1.),
                ),
            );
        }
        let mut stroke = PathBuilder::stroke(px(1.5));
        stroke.move_to(at(first.0, first.1));
        for (x, y) in run.iter().skip(1) {
            stroke.line_to(at(*x, *y));
        }
        if let Ok(stroke) = stroke.build() {
            window.paint_path(stroke, line);
        }
    }
}

fn paint_stacked_band(window: &mut Window, bounds: Bounds<Pixels>, run: &BandRun, color: u32) {
    if !run
        .iter()
        .any(|&(_, y_top, y_bottom)| y_bottom - y_top > 0.05)
    {
        return;
    }
    let at = |x: f32, y: f32| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
    let line = Hsla::from(rgb(color));
    if run.len() == 1 {
        let (x, y_top, y_bottom) = run[0];
        let bar_h = (y_bottom - y_top).max(2.);
        window.paint_quad(fill(
            Bounds::new(at(x - 1., y_top), size(px(2.), px(bar_h))),
            line.opacity(0.6),
        ));
        return;
    }
    let mut area = PathBuilder::fill();
    area.move_to(at(run[0].0, run[0].1));
    for &(x, y_top, _) in run.iter().skip(1) {
        area.line_to(at(x, y_top));
    }
    for &(x, _, y_bottom) in run.iter().rev() {
        area.line_to(at(x, y_bottom));
    }
    area.close();
    if let Ok(area) = area.build() {
        window.paint_path(
            area,
            linear_gradient(
                180.,
                linear_color_stop(line.opacity(0.62), 0.),
                linear_color_stop(line.opacity(0.42), 1.),
            ),
        );
    }
    // Stroke only segments where this layer has positive thickness so zero-height
    // or hairline bands never overwrite the layer directly beneath them.
    let mut index = 0;
    while index < run.len() {
        if run[index].2 - run[index].1 <= 0.75 {
            index += 1;
            continue;
        }
        let start = index.saturating_sub(1);
        while index < run.len() && run[index].2 - run[index].1 > 0.75 {
            index += 1;
        }
        let end = (index + 1).min(run.len());
        let segment = &run[start..end];
        if segment.len() >= 2 {
            let mut stroke = PathBuilder::stroke(px(1.25));
            stroke.move_to(at(segment[0].0, segment[0].1));
            for &(x, y_top, _) in segment.iter().skip(1) {
                stroke.line_to(at(x, y_top));
            }
            if let Ok(stroke) = stroke.build() {
                window.paint_path(stroke, line);
            }
        }
    }
}
