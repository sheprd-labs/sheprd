//! A monitor graph painted on a canvas: the first line as a filled area,
//! the others as lines, each point a quad from the reading before it to
//! its own, so a graph of hundreds of points is one element and painting
//! it copies nothing but the shared slices' handles.

use crate::config::{Theme, mix};
use gpui::*;
use std::sync::Arc;

/// The palette slots lines take, in order: blue, green, yellow, magenta,
/// cyan, red, and the bright ones after.
const COLORS: [usize; 8] = [4, 2, 3, 5, 6, 1, 12, 10];

/// The color of line `index`.
pub(crate) fn color(theme: &Theme, index: usize) -> u32 {
    theme.ink(theme.palette[COLORS[index % COLORS.len()]])
}

/// `lines` drawn to `ceiling` across the canvas; the caller sizes it.
pub(crate) fn graph(
    lines: Vec<(Arc<[Option<f32>]>, u32)>,
    ceiling: f32,
    theme: &Theme,
) -> Canvas<()> {
    let (surface, baseline) = (theme.surface, theme.active);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            window.paint_quad(fill(
                Bounds::new(
                    point(bounds.origin.x, bounds.bottom() - px(1.)),
                    size(bounds.size.width, px(1.)),
                ),
                rgb(baseline),
            ));
            let scale = f32::from(bounds.size.height) / ceiling.max(f32::EPSILON);
            for (index, (values, color)) in lines.iter().enumerate() {
                let count = values.len().max(1);
                let step = f32::from(bounds.size.width) / count as f32;
                let width = px(step.max(1.));
                let height_of = |value: f32| {
                    (value.clamp(0., ceiling) * scale).min(f32::from(bounds.size.height))
                };
                let mut previous: Option<f32> = None;
                for (point_index, value) in values.iter().enumerate() {
                    let Some(value) = *value else {
                        previous = None;
                        continue;
                    };
                    let left = bounds.origin.x + px(point_index as f32 * step);
                    let top = height_of(value);
                    if index == 0 {
                        window.paint_quad(fill(
                            Bounds::new(
                                point(left, bounds.bottom() - px(top)),
                                size(width, px(top)),
                            ),
                            rgb(mix(surface, *color, 35)),
                        ));
                    }
                    let from = previous.map_or(top, height_of);
                    let (low, high) = (from.min(top), from.max(top));
                    let thick = (high - low).max(1.5);
                    window.paint_quad(fill(
                        Bounds::new(
                            point(left, bounds.bottom() - px(high.max(thick))),
                            size(width, px(thick)),
                        ),
                        rgb(*color),
                    ));
                    previous = Some(value);
                }
            }
        },
    )
}
