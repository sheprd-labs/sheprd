//! What is kept of one main window: its place, whether it fills its screen,
//! and the device and the workspace it is on.
use super::workspace::{MAX_JSON_BYTES, MAX_JSON_TEXT_BYTES, Workspace, fits};
use gpui::{App, Bounds, Pixels, Size, Window, WindowBounds, point, px, size};
use serde::{Deserialize, Serialize};
#[cfg(feature = "moonframe")]
use std::path::Path;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Geometry {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) width: f32,
    pub(super) height: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) display: Option<Uuid>,
}

impl Geometry {
    pub(super) fn valid(self) -> bool {
        [self.x, self.y, self.width, self.height]
            .into_iter()
            .all(f32::is_finite)
            && self.width > 0.
            && self.height > 0.
    }

    pub(super) fn bounds(self) -> Bounds<Pixels> {
        Bounds::new(
            point(px(self.x), px(self.y)),
            size(px(self.width), px(self.height)),
        )
    }

    pub(super) fn from_bounds(bounds: Bounds<Pixels>) -> Self {
        Self {
            x: bounds.origin.x.into(),
            y: bounds.origin.y.into(),
            width: bounds.size.width.into(),
            height: bounds.size.height.into(),
            display: None,
        }
    }
}

/// Whether a window fills its screen, in the words Moonframe also uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum State {
    #[default]
    Windowed,
    Maximized,
    Fullscreen,
}

impl State {
    pub(super) fn is_windowed(&self) -> bool {
        *self == Self::Windowed
    }

    /// The state of `window`, on a screen with room for `visible`. Some Linux
    /// compositors call a tiled or floating window maximized: one that does
    /// not fill its screen is not, and must not come back covering it.
    fn of(window: &Window, visible: Option<Size<Pixels>>) -> Self {
        if window.is_fullscreen() {
            Self::Fullscreen
        } else if matches!(window.window_bounds(), WindowBounds::Maximized(_))
            && visible.is_none_or(|visible| fills(window.bounds().size, visible))
        {
            Self::Maximized
        } else {
            Self::Windowed
        }
    }
}

/// Whether a window of size `live` covers a screen with room for `visible`;
/// compositor gaps leave a maximized one a little short.
pub(super) fn fills(live: Size<Pixels>, visible: Size<Pixels>) -> bool {
    live.width >= visible.width * 0.9 && live.height >= visible.height * 0.9
}

/// The most bytes of JSON one [`Record`] takes: for each kind of launch a
/// device and a workspace, and 512 for the place, the state and the keys.
pub(super) const MAX_RECORD_BYTES: usize = 2 * (MAX_JSON_TEXT_BYTES + MAX_JSON_BYTES) + 512;

/// What is kept of one main window, one entry of the file.
///
/// The first entry is the main window's, also when a host's window is the main
/// one (see [`super::WindowState::host_main`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Record {
    /// Where the window is, or goes back to when it is not `Windowed`.
    #[serde(flatten)]
    pub(super) place: Geometry,
    #[serde(default, skip_serializing_if = "State::is_windowed")]
    pub(super) state: State,
    #[serde(flatten)]
    pub(super) devices: Devices,
}

/// The endpoint ID of the device a window was last put on, `local` for this
/// computer. `None` until the window has one, as in a file of an older
/// version: it then starts where a new window does. With it the workspace the
/// window showed there, which goes when the device changes.
///
/// A `--dev` launch opens the same windows but has its own saved devices, so
/// each kind of launch keeps its own and never moves the windows of the other.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Devices {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    device: Option<String>,
    /// The one of `--dev` launches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dev_device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    workspace: Option<Workspace>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dev_workspace: Option<Workspace>,
}

impl Devices {
    pub(crate) fn get(&self, development: bool) -> Option<&str> {
        if development {
            self.dev_device.as_deref()
        } else {
            self.device.as_deref()
        }
    }

    /// A record that only normal launches put on a device.
    #[cfg(test)]
    pub(crate) fn normal(device: Option<&str>) -> Self {
        Self {
            device: device.map(str::to_owned),
            ..Self::default()
        }
    }

    /// The workspace on the device that [`Self::get`] names.
    pub(crate) fn workspace(&self, development: bool) -> Option<&Workspace> {
        if development {
            self.dev_workspace.as_ref()
        } else {
            self.workspace.as_ref()
        }
    }

    /// Without what is too long to keep, as in a file written otherwise. A
    /// workspace goes with its device.
    pub(super) fn bounded(mut self) -> Self {
        for development in [false, true] {
            let (device, workspace) = self.of_launch(development);
            device.take_if(|device| !fits(device));
            let kept = workspace.take().filter(|_| device.is_some());
            *workspace = kept.and_then(Workspace::bounded);
        }
        self
    }

    fn of_launch(&mut self, development: bool) -> (&mut Option<String>, &mut Option<Workspace>) {
        if development {
            (&mut self.dev_device, &mut self.dev_workspace)
        } else {
            (&mut self.device, &mut self.workspace)
        }
    }

    /// Whether that changed the device. Its workspace goes with the old one. An
    /// ID too long to keep leaves none, as in a new window.
    pub(super) fn set(&mut self, development: bool, device: &str) -> bool {
        let (kept, workspace) = self.of_launch(development);
        let device = Some(device).filter(|device| fits(device));
        if kept.as_deref() == device {
            return false;
        }
        *kept = device.map(str::to_owned);
        *workspace = None;
        true
    }

    /// Whether that changed the workspace. One on another device than the
    /// recorded one is not taken, and one whose ID is too long to keep leaves
    /// none.
    pub(super) fn set_workspace(
        &mut self,
        development: bool,
        device: &str,
        shown: Workspace,
    ) -> bool {
        let (kept, workspace) = self.of_launch(development);
        let shown = shown.bounded();
        if kept.as_deref() != Some(device) || *workspace == shown {
            return false;
        }
        *workspace = shown;
        true
    }
}

impl From<Geometry> for Record {
    fn from(place: Geometry) -> Self {
        Self {
            place,
            state: State::Windowed,
            devices: Devices::default(),
        }
    }
}

impl Record {
    pub(super) fn from_window(window: &Window, cx: &App) -> Self {
        let display = window.display(cx);
        // In full screen GPUI supplies the normal restore rectangle. macOS has
        // no maximized state: a zoomed window is one as large as its screen,
        // and its rectangle alone brings it back.
        Self {
            place: Geometry {
                display: display.as_ref().and_then(|display| display.uuid().ok()),
                ..Geometry::from_bounds(window.window_bounds().get_bounds())
            },
            state: State::of(window, display.map(|display| display.visible_bounds().size)),
            devices: Devices::default(),
        }
    }

    pub(crate) fn devices(&self) -> Devices {
        self.devices.clone()
    }

    /// How the window opens on `display`, whose bounds are as in [`fit`].
    pub(super) fn window_bounds(&self, display: Option<Bounds<Pixels>>) -> WindowBounds {
        let bounds = fit(self.place, display).bounds();
        match self.state {
            State::Windowed => WindowBounds::Windowed(bounds),
            State::Maximized => WindowBounds::Maximized(bounds),
            State::Fullscreen => WindowBounds::Fullscreen(bounds),
        }
    }
}

/// A main window's place as Moonframe writes it (`moonframe::placement`), in
/// the same coordinates.
#[cfg(feature = "moonframe")]
#[derive(Serialize)]
pub(super) struct Hosted {
    state: State,
    frame: Frame,
    #[serde(skip_serializing_if = "Option::is_none")]
    display: Option<Uuid>,
}

#[cfg(feature = "moonframe")]
#[derive(Serialize)]
struct Frame {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

#[cfg(feature = "moonframe")]
impl From<&Record> for Hosted {
    fn from(record: &Record) -> Self {
        let place = record.place;
        Self {
            state: record.state,
            frame: Frame {
                x: place.x,
                y: place.y,
                width: place.width,
                height: place.height,
            },
            display: place.display,
        }
    }
}

/// Whether Moonframe's `file` says that its window opens in full screen. Not
/// when there is none or it cannot be read, which Moonframe itself reports.
#[cfg(feature = "moonframe")]
pub(crate) fn hosted_full_screen(file: &Path) -> bool {
    #[derive(Deserialize)]
    struct Saved {
        state: State,
    }
    crate::state_file::read(file, 64 * 1024)
        .ok()
        .flatten()
        .and_then(|bytes| serde_json::from_slice::<Saved>(&bytes).ok())
        .is_some_and(|saved| saved.state == State::Fullscreen)
}

/// Index of the saved display among the connected ones, if it is still present.
pub(super) fn saved_display(saved: Option<Uuid>, connected: &[Option<Uuid>]) -> Option<usize> {
    let saved = saved?;
    connected.iter().position(|uuid| *uuid == Some(saved))
}

/// Keeps a window on `display`, whose bounds share the window's coordinate
/// space: display-relative on macOS, global on other platforms.
pub(super) fn fit(mut geometry: Geometry, display: Option<Bounds<Pixels>>) -> Geometry {
    geometry.width = geometry.width.max(640.);
    geometry.height = geometry.height.max(400.);
    if let Some(display) = display {
        let display = Geometry::from_bounds(display);
        geometry.width = geometry.width.min(display.width.max(640.));
        geometry.height = geometry.height.min(display.height.max(400.));
        geometry.x = geometry.x.clamp(
            display.x,
            display.x + (display.width - geometry.width).max(0.),
        );
        geometry.y = geometry.y.clamp(
            display.y,
            display.y + (display.height - geometry.height).max(0.),
        );
    }
    geometry
}
