//! A monitor graph painted on a canvas: each line a smooth 1.5 px path
//! with a soft fill under it fading toward the baseline, over two or three
//! faint gridlines, broken where readings are missing. The geometry is
//! made once per readings and size ([`super::plot::cached`]); a frame only
//! turns it into paths. A pointer over a graph draws a thin crosshair at
//! its reading and sets [`Hover`], which the panel reads for its readout.

use super::plot::{self, Values};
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

/// How a graph is drawn.
pub(crate) struct Style {
    /// Faint gridlines at a quarter, half and three quarters.
    pub grid: bool,
    /// Its name for [`Hover`]; None: it does not answer the pointer.
    pub hover: Option<(Hover, SharedString)>,
}

/// The reading index `at` (0 to 1) falls on in `count` readings.
pub(crate) fn index_at(at: f32, count: usize) -> usize {
    if count <= 1 {
        return 0;
    }
    ((at.clamp(0., 1.) * (count - 1) as f32).round() as usize).min(count - 1)
}

/// `lines` drawn to `ceiling` across the canvas; the caller sizes it.
pub(crate) fn graph(
    lines: Vec<(Values, u32)>,
    ceiling: f32,
    theme: &Theme,
    style: Style,
) -> Canvas<()> {
    let grid_color = mix(theme.surface, theme.foreground, 9);
    let cross_color = mix(theme.surface, theme.foreground, 45);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            if style.grid {
                for share in [0.25, 0.5, 0.75] {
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
            let at = |x: f32, y: f32| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
            for (values, color) in &lines {
                let runs = plot::cached(values, width, height, ceiling);
                let line = Hsla::from(rgb(*color));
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
                    area.move_to(at(first.0, height));
                    for (x, y) in run {
                        area.line_to(at(*x, *y));
                    }
                    area.line_to(at(last.0, height));
                    area.close();
                    if let Ok(area) = area.build() {
                        window.paint_path(
                            area,
                            linear_gradient(
                                180.,
                                linear_color_stop(line.opacity(0.25), 0.),
                                linear_color_stop(line.opacity(0.), 1.),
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
            let Some((hover, key)) = style.hover.as_ref() else {
                return;
            };
            let hovered = hover
                .borrow()
                .as_ref()
                .filter(|hovered| hovered.key == *key)
                .map(|hovered| hovered.at);
            if let Some(share) = hovered {
                let x = (share * width).round();
                window.paint_quad(fill(
                    Bounds::new(at(x, 0.), size(px(1.), bounds.size.height)),
                    rgb(cross_color),
                ));
                for (values, color) in &lines {
                    let index = index_at(share, values.len());
                    if let Some(value) = values.get(index) {
                        let y = height - (value / ceiling.max(f32::EPSILON)).clamp(0., 1.) * height;
                        window.paint_quad(
                            fill(
                                Bounds::new(at(x - 2.5, y - 2.5), size(px(5.), px(5.))),
                                rgb(*color),
                            )
                            .corner_radii(px(2.5)),
                        );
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
