//! App-owned record of each main window: its place and whether it is maximized
//! or in full screen. Disk work is serialized off the UI thread;
//! shutdown freezes the complete set before GPUI releases its window entities.
//!
//! On macOS GPUI reports window bounds relative to the window's own screen and
//! every display at origin (0, 0), so a position is only meaningful together
//! with its display. Each window records its display's persistent UUID and is
//! reopened on that display, falling back to the primary one when it is gone.
use crate::{app::Placement, state_file};
use gpui::{
    App, Bounds, Context, Global, Pixels, Size, Window, WindowBounds, WindowId, point, px, size,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const MAX_WINDOWS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Geometry {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    display: Option<Uuid>,
}

impl Geometry {
    fn valid(self) -> bool {
        [self.x, self.y, self.width, self.height]
            .into_iter()
            .all(f32::is_finite)
            && self.width > 0.
            && self.height > 0.
    }

    fn bounds(self) -> Bounds<Pixels> {
        Bounds::new(
            point(px(self.x), px(self.y)),
            size(px(self.width), px(self.height)),
        )
    }

    fn from_bounds(bounds: Bounds<Pixels>) -> Self {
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
enum State {
    #[default]
    Windowed,
    Maximized,
    Fullscreen,
}

impl State {
    fn is_windowed(&self) -> bool {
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
fn fills(live: Size<Pixels>, visible: Size<Pixels>) -> bool {
    live.width >= visible.width * 0.9 && live.height >= visible.height * 0.9
}

/// What is kept of one main window, one entry of the file.
///
/// The first entry is the main window's, also when a host's window is the main
/// one (see [`WindowState::host_main`]). The window's workspace
/// (<https://github.com/sheprd-labs/sheprd/issues/2926>) belongs here as a further
/// optional field: [`Live::follow`] changes only the place and the state, and
/// [`WindowState::placement`] hands the whole record to the window it opens.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Record {
    /// Where the window is, or goes back to when it is not `Windowed`.
    #[serde(flatten)]
    place: Geometry,
    #[serde(default, skip_serializing_if = "State::is_windowed")]
    state: State,
    #[serde(flatten)]
    devices: Devices,
}

/// The endpoint ID of the device a window was last put on, `local` for this
/// computer. `None` until the window has one, as in a file of an older
/// version: it then starts where a new window does.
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
            dev_device: None,
        }
    }

    fn set(&mut self, development: bool, device: &str) {
        let kept = if development {
            &mut self.dev_device
        } else {
            &mut self.device
        };
        *kept = Some(device.to_owned());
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
    fn from_window(window: &Window, cx: &App) -> Self {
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
    fn window_bounds(&self, display: Option<Bounds<Pixels>>) -> WindowBounds {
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
struct Hosted {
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
    state_file::read(file, 64 * 1024)
        .ok()
        .flatten()
        .and_then(|bytes| serde_json::from_slice::<Saved>(&bytes).ok())
        .is_some_and(|saved| saved.state == State::Fullscreen)
}

/// Index of the saved display among the connected ones, if it is still present.
fn saved_display(saved: Option<Uuid>, connected: &[Option<Uuid>]) -> Option<usize> {
    let saved = saved?;
    connected.iter().position(|uuid| *uuid == Some(saved))
}

/// Keeps a window on `display`, whose bounds share the window's coordinate
/// space: display-relative on macOS, global on other platforms.
fn fit(mut geometry: Geometry, display: Option<Bounds<Pixels>>) -> Geometry {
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

fn read(path: &Path) -> crate::Result<Vec<Record>> {
    let Some(bytes) = state_file::read(path, 64 * 1024)? else {
        return Ok(Vec::new());
    };
    let windows: Vec<Record> = serde_json::from_slice(&bytes)?;
    if windows.len() > MAX_WINDOWS || windows.iter().any(|record| !record.place.valid()) {
        return Err(crate::Error::InvalidWindowState);
    }
    Ok(windows)
}

#[cfg(test)]
fn write(path: &Path, windows: &[Record]) -> crate::Result<()> {
    state_file::write(path, windows)
}

type Writer = state_file::Writer<Vec<Record>>;

/// An open window's record.
struct Live {
    id: WindowId,
    record: Record,
    /// Whether the window has yet to enter the state it was opened in. macOS
    /// enters full screen only after the window is open, and refuses while the
    /// screen is locked. The record keeps the saved state meanwhile, until the
    /// window has [entered](WindowState::entered) it, or its normal rectangle
    /// or its display changes.
    awaited: bool,
    /// The display the window was last seen on, `None` until the system names
    /// one. Not the saved one, which may be gone.
    display: Option<Uuid>,
}

impl Live {
    /// `record` for a window that now is `now`.
    fn open(id: WindowId, record: Record, now: Record) -> Self {
        let mut live = Self {
            id,
            awaited: !record.state.is_windowed(),
            display: now.place.display,
            record: Record {
                place: Geometry {
                    display: record.place.display,
                    ..now.place
                },
                ..record
            },
        };
        live.follow(now);
        live
    }

    /// Takes over what the window now is, or only its display while its state
    /// is awaited. Whether that changed the record.
    fn follow(&mut self, now: Record) -> bool {
        let old = (self.record.place, self.record.state);
        // A rectangle is relative to its display on macOS, so it can stay the
        // same on another one. A locked Mac names no display: that is no move.
        let moved =
            matches!((self.display, now.place.display), (Some(old), Some(now)) if old != now);
        self.display = now.place.display.or(self.display);
        self.awaited &= !moved && now.place.bounds() == self.record.place.bounds();
        if self.awaited {
            self.record.place.display = now.place.display.or(old.0.display);
        } else {
            self.record.place = now.place;
            self.record.state = now.state;
        }
        old != (self.record.place, self.record.state)
    }
}

pub(crate) struct WindowState {
    /// The classic main window's own record, kept first in the file while a
    /// host's window is the main one; see [`Self::host_main`].
    held: Option<Record>,
    /// The host's main window, whose device `held` keeps.
    main: Option<WindowId>,
    /// Records of the last session's windows that are not open again yet.
    restored: VecDeque<Record>,
    live: Vec<Live>,
    /// A host's main window that opened in full screen. The host saves its
    /// place, so this one is only followed and never written.
    hosted: Option<Live>,
    /// Whether a window that fills its screen has entered its state. Not on
    /// macOS, which says so itself; see [`Self::watch_full_screen`].
    by_size: bool,
    writer: Option<Writer>,
    quitting: bool,
}

impl Global for WindowState {}

impl WindowState {
    /// Called before starting GPUI. Fixtures never call this or install the global.
    pub(crate) fn load() -> Self {
        Self::at(crate::preferences::state_dir().map(|dir| dir.join("window-state.json")))
    }

    /// The records in `path`, saved there again as they change.
    fn at(path: Option<PathBuf>) -> Self {
        let restored = path
            .as_ref()
            .map_or_else(Vec::new, |path| match read(path) {
                Ok(windows) => windows,
                Err(error) => {
                    tracing::warn!(%error, "Cannot restore window state");
                    Vec::new()
                }
            });
        let writer = path.and_then(|path| match Writer::start("window-state", path) {
            Ok(writer) => Some(writer),
            Err(error) => {
                tracing::warn!(%error, "Cannot start window-state worker");
                None
            }
        });
        Self {
            held: None,
            main: None,
            restored: restored.into(),
            live: Vec::new(),
            hosted: None,
            by_size: !cfg!(target_os = "macos"),
            writer,
            quitting: false,
        }
    }

    /// Runs on `path` instead of the user's own file.
    #[cfg(all(test, unix))]
    pub(crate) fn install_at(path: &Path, cx: &mut App) {
        cx.set_global(Self::at(Some(path.to_owned())));
    }

    /// Quits: writes what is kept, after which nothing changes it.
    #[cfg(all(test, unix))]
    pub(crate) fn quit_for_test(cx: &mut App) {
        if let Some(writer) = cx.global_mut::<Self>().shutdown() {
            writer.finish();
        }
    }

    /// The device in each record, in the order of the file.
    #[cfg(all(test, unix))]
    pub(crate) fn devices(development: bool, cx: &App) -> Vec<Option<String>> {
        let state = cx.global::<Self>();
        let live = state.live.iter().map(|live| &live.record);
        let records = state.held.iter().chain(live).chain(&state.restored);
        records
            .map(|record| record.devices.get(development).map(str::to_owned))
            .collect()
    }

    pub(crate) fn count(&self) -> usize {
        self.restored.len().max(1)
    }

    pub(crate) fn install(self, cx: &mut App) {
        cx.set_global(self);
        cx.on_app_quit(|cx| {
            let writer = cx.global_mut::<Self>().shutdown();
            cx.background_executor().spawn(async move {
                if let Some(writer) = writer {
                    writer.finish();
                }
            })
        })
        .detach();
    }

    fn shutdown(&mut self) -> Option<Writer> {
        self.quitting = true;
        self.writer.take()
    }

    /// Chooses where the next main window opens, and the record it continues,
    /// for [`Self::observe`]. It is `None` when no state is kept.
    pub(crate) fn placement(default: Bounds<Pixels>, cx: &mut App) -> (Placement, Option<Record>) {
        if !cx.has_global::<Self>() {
            return ((WindowBounds::Windowed(default), None), None);
        }
        let record = cx.global_mut::<Self>().next_record(default);
        let displays = cx.displays();
        let uuids: Vec<_> = displays.iter().map(|display| display.uuid().ok()).collect();
        // A missing display falls back to the primary one, where GPUI opens
        // windows without an explicit display.
        let display = saved_display(record.place.display, &uuids)
            .and_then(|index| displays.get(index).cloned())
            .or_else(|| cx.primary_display());
        let bounds = record.window_bounds(display.as_ref().map(|display| display.bounds()));
        ((bounds, display.map(|display| display.id())), Some(record))
    }

    /// The next saved record, or one for a further window: beside the last
    /// one, and never maximized or in full screen itself.
    fn next_record(&mut self, default: Bounds<Pixels>) -> Record {
        self.restored.pop_front().unwrap_or_else(|| {
            let mut place = match self.live.last() {
                Some(live) => live.record.place,
                None => return Geometry::from_bounds(default).into(),
            };
            place.x += 28.;
            place.y += 28.;
            place.into()
        })
    }

    /// `bounds` on the display `window` is on, kept within it, for a window
    /// opened from that one at a place of its choosing.
    pub(crate) fn beside(bounds: Bounds<Pixels>, window: &Window, cx: &App) -> Placement {
        let display = window.display(cx);
        let geometry = fit(
            Geometry::from_bounds(bounds),
            display.as_ref().map(|display| display.bounds()),
        );
        (
            WindowBounds::Windowed(geometry.bounds()),
            display.map(|display| display.id()),
        )
    }

    /// Writes every record, also those of the windows still to be opened
    /// again: a start cut short must not lose them.
    fn save(&self) {
        if let Some(writer) = &self.writer {
            writer.save(
                self.held
                    .iter()
                    .chain(self.live.iter().map(|live| &live.record))
                    .chain(&self.restored)
                    .take(MAX_WINDOWS)
                    .cloned()
                    .collect(),
            );
        }
    }

    /// Adds the window `id`, opened from `record` and now as `now`.
    fn open(&mut self, id: WindowId, record: Record, now: Record) {
        if self.quitting || !now.place.valid() {
            return;
        }
        self.live.push(Live::open(id, record, now));
        self.save();
    }

    /// The window `id` is in the state it was opened in, or another one that
    /// fills its screen: its record follows it from now on. Reporting the state
    /// is not enough: macOS also reports full screen for a moment as it refuses
    /// it, and from the start of an animation that it can still break off.
    fn entered(&mut self, id: WindowId) {
        let mut windows = self.live.iter_mut().chain(&mut self.hosted);
        if let Some(live) = windows.find(|live| live.id == id) {
            live.awaited = false;
        }
    }

    /// Whether the window `id` has yet to enter the state it was opened in, and
    /// nobody moved or resized it meanwhile. Not for a window unknown here: a
    /// change to it would go unseen.
    #[cfg(target_os = "macos")]
    pub(crate) fn awaits(id: WindowId, cx: &App) -> bool {
        cx.try_global::<Self>()
            .and_then(|state| {
                let mut windows = state.live.iter().chain(&state.hosted);
                windows.find(|live| live.id == id)
            })
            .is_some_and(|live| live.awaited)
    }

    /// Takes over what the window `id` now is, when it differs, and saves it.
    fn update(&mut self, id: WindowId, now: Record) {
        if self.quitting || !now.place.valid() {
            return;
        }
        if let Some(hosted) = self.hosted.as_mut().filter(|live| live.id == id) {
            hosted.follow(now);
        } else if let Some(live) = self.live.iter_mut().find(|live| live.id == id) {
            if live.follow(now) {
                self.save();
            }
        } else {
            self.open(id, now.clone(), now);
        }
    }

    fn closed(&mut self, id: WindowId) {
        if self.quitting {
            return;
        }
        if self.hosted.take_if(|live| live.id == id).is_some() {
            return;
        }
        self.live.retain(|live| live.id != id);
        // Closing the final window quits the app: retain its last saved layout.
        // A host's main window is not among `live`, and is still open.
        if self.held.is_some() || !self.live.is_empty() {
            self.save();
        }
    }

    /// Writes the classic main window's place and state to `file`, where
    /// Moonframe keeps its own window's, so the first launch in the other window opens
    /// where the person had it. Only once: a `file` already there is left
    /// alone. This state's own file is not touched. Whether it wrote.
    #[cfg(feature = "moonframe")]
    pub(crate) fn carry_over(&self, file: &Path) -> crate::Result<bool> {
        let Some(main) = self.restored.front() else {
            return Ok(false);
        };
        if file.try_exists()? {
            return Ok(false);
        }
        state_file::write(file, &Hosted::from(main))?;
        Ok(true)
    }

    /// Makes a host's `window` the main one: the classic main window's record
    /// stays first in the file, as it was, for the next classic launch, and
    /// the windows open beside it follow. Only the device in it is this window's
    /// from now on: a main window has one, whoever shows it. Returns how many of those the last
    /// session had, for the host to open again.
    pub(crate) fn host_main(window: &Window, cx: &mut App) -> usize {
        if !cx.has_global::<Self>() {
            return 0;
        }
        let own = Record::from_window(window, cx);
        let id = window.window_handle().window_id();
        let state = cx.global_mut::<Self>();
        state.main = Some(id);
        state.hold_main(own)
    }

    /// The devices of the main window that a host shows.
    pub(crate) fn main_devices(cx: &App) -> Devices {
        let state = cx.try_global::<Self>();
        let held = state.and_then(|state| state.held.as_ref());
        held.map(Record::devices).unwrap_or_default()
    }

    /// Records that the window `id` was put on `device`, an endpoint ID, by a
    /// `--dev` launch or by another one.
    pub(crate) fn set_device(id: WindowId, development: bool, device: &str, cx: &mut App) {
        if cx.has_global::<Self>() {
            cx.global_mut::<Self>().put_on(id, development, device);
        }
    }

    fn put_on(&mut self, id: WindowId, development: bool, device: &str) {
        if self.quitting {
            return;
        }
        let record = if self.main == Some(id) {
            self.held.as_mut()
        } else {
            let mut live = self.live.iter_mut();
            live.find(|live| live.id == id).map(|live| &mut live.record)
        };
        if let Some(record) = record
            && record.devices.get(development) != Some(device)
        {
            record.devices.set(development, device);
            self.save();
        }
    }

    fn hold_main(&mut self, own: Record) -> usize {
        self.held = Some(self.restored.pop_front().unwrap_or(own));
        self.restored.len()
    }

    /// Keeps `window`'s record from now on, starting from the one it was
    /// opened with, if any; see [`Self::placement`].
    pub(crate) fn observe<T: 'static>(
        opened: Option<Record>,
        window: &mut Window,
        cx: &mut Context<T>,
    ) {
        let id = window.window_handle().window_id();
        if !cx.has_global::<Self>() {
            return;
        }
        let now = Record::from_window(window, cx);
        let record = opened.unwrap_or_else(|| now.clone());
        cx.global_mut::<Self>().open(id, record, now);
        Self::follow(id, window, cx);
    }

    /// Follows a host's main `window`, opened in full screen, without saving
    /// it, so that a second request for full screen does not override what the
    /// person did to it; see [`crate::opening::enter_full_screen`].
    pub(crate) fn observe_hosted<T: 'static>(window: &mut Window, cx: &mut Context<T>) {
        if !cx.has_global::<Self>() {
            return;
        }
        let id = window.window_handle().window_id();
        let now = Record::from_window(window, cx);
        let opened = Record {
            state: State::Fullscreen,
            ..now.clone()
        };
        cx.global_mut::<Self>().hosted = Some(Live::open(id, opened, now));
        Self::follow(id, window, cx);
    }

    /// Passes on each change of the window `id`, until it closes.
    fn follow<T: 'static>(id: WindowId, window: &mut Window, cx: &mut Context<T>) {
        #[cfg(target_os = "macos")]
        let entering = Self::watch_full_screen(id, window, cx);
        // It may be in its state already, and then report no change for that.
        Self::sample(id, window, cx);
        cx.observe_window_bounds(window, move |_, window, cx| Self::sample(id, window, cx))
            .detach();
        cx.on_release(move |_, cx| {
            #[cfg(target_os = "macos")]
            drop(entering);
            cx.global_mut::<Self>().closed(id);
        })
        .detach();
    }

    /// Takes over what the window `id` is right now.
    fn sample(id: WindowId, window: &Window, cx: &mut App) {
        let now = Record::from_window(window, cx);
        let filled = !now.state.is_windowed()
            && window
                .display(cx)
                .is_some_and(|display| fills(window.bounds().size, display.visible_bounds().size));
        let state = cx.global_mut::<Self>();
        if filled && state.by_size {
            state.entered(id);
        }
        state.update(id, now);
    }

    /// Marks the window `id` as [entered](Self::entered) when AppKit says that
    /// it is in full screen, for as long as the result is kept.
    #[cfg(target_os = "macos")]
    fn watch_full_screen(
        id: WindowId,
        window: &Window,
        cx: &App,
    ) -> Option<crate::opening::full_screen::Entered> {
        let (sender, entered) = async_channel::bounded(1);
        let watching = crate::opening::full_screen::Entered::watch(window, sender)?;
        // AppKit may post while the app is borrowed, so a task takes it over.
        cx.spawn(async move |cx| {
            while entered.recv().await.is_ok() {
                cx.update(|cx| cx.global_mut::<Self>().entered(id));
            }
        })
        .detach();
        Some(watching)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::fs;

    mod records;

    fn record(x: f32) -> Record {
        geometry(x).into()
    }

    fn geometry(x: f32) -> Geometry {
        Geometry {
            x,
            y: 50.,
            width: 900.,
            height: 700.,
            display: None,
        }
    }

    #[test]
    fn latest_complete_window_set_is_flushed_on_shutdown() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("windows.json");
        assert!(read(&path).unwrap().is_empty());
        let writer = Writer::start("window-state", path.clone()).unwrap();
        writer.save(vec![record(0.)]);
        let expected = vec![record(-1200.), record(300.)];
        writer.save(expected.clone());
        writer.finish();
        assert_eq!(read(&path).unwrap(), expected);
    }

    #[test]
    fn closing_one_window_removes_it_but_quitting_preserves_the_remaining_set() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("windows.json");
        let mut state = WindowState {
            held: None,
            main: None,
            restored: VecDeque::new(),
            live: Vec::new(),
            hosted: None,
            by_size: !cfg!(target_os = "macos"),
            writer: Some(Writer::start("window-state", path.clone()).unwrap()),
            quitting: false,
        };
        let ids = [WindowId::from(1), WindowId::from(2), WindowId::from(3)];
        state.update(ids[0], record(0.));
        state.update(ids[1], record(-1200.));
        state.update(ids[2], record(300.));
        state.closed(ids[0]);
        state.update(ids[1], record(-1100.));
        let writer = state.shutdown().unwrap();
        // GPUI releases windows after calling the quit observer.
        state.closed(ids[1]);
        state.closed(ids[2]);
        writer.finish();
        assert_eq!(read(&path).unwrap(), vec![record(-1100.), record(300.)]);
    }

    #[test]
    fn closing_the_final_window_keeps_its_record() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("windows.json");
        let mut state = WindowState {
            held: None,
            main: None,
            restored: VecDeque::new(),
            live: Vec::new(),
            hosted: None,
            by_size: !cfg!(target_os = "macos"),
            writer: Some(Writer::start("window-state", path.clone()).unwrap()),
            quitting: false,
        };
        let id = WindowId::from(1);
        state.update(id, record(50.));
        state.closed(id);
        state.shutdown().unwrap().finish();
        assert_eq!(read(&path).unwrap(), vec![record(50.)]);
    }

    #[test]
    fn invalid_or_excessive_state_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("windows.json");
        fs::write(&path, b"broken").unwrap();
        assert!(read(&path).is_err());
        let mut invalid = record(0.);
        invalid.place.width = -1.;
        write(&path, &[invalid]).unwrap();
        assert!(matches!(read(&path), Err(crate::Error::InvalidWindowState)));
        write(&path, &vec![record(0.); MAX_WINDOWS + 1]).unwrap();
        assert!(matches!(read(&path), Err(crate::Error::InvalidWindowState)));
        assert!(!geometry(f32::NAN).valid());
    }

    #[test]
    fn display_identity_round_trips_and_older_files_still_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("windows.json");
        let on_external = Record::from(Geometry {
            display: Some(Uuid::from_u128(7)),
            ..geometry(200.)
        });
        write(&path, &[on_external.clone(), record(0.)]).unwrap();
        assert_eq!(read(&path).unwrap(), vec![on_external, record(0.)]);
        fs::write(&path, br#"[{"x":1,"y":2,"width":900,"height":700}]"#).unwrap();
        assert_eq!(read(&path).unwrap()[0].place.display, None);
    }

    #[test]
    fn windows_return_to_their_saved_display_or_the_primary_one() {
        let (main, external) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let connected = [Some(main), None, Some(external)];
        assert_eq!(saved_display(Some(external), &connected), Some(2));
        assert_eq!(saved_display(Some(Uuid::from_u128(3)), &connected), None);
        assert_eq!(saved_display(None, &connected), None);
    }

    #[test]
    fn display_relative_positions_are_kept_on_screen() {
        // macOS reports every display at (0, 0) in window coordinates.
        let external = Bounds::new(point(px(0.), px(0.)), size(px(2560.), px(1440.)));
        let laptop = Bounds::new(point(px(0.), px(0.)), size(px(1512.), px(982.)));
        let saved = Geometry {
            width: 1400.,
            ..geometry(1000.)
        };
        assert_eq!(fit(saved, Some(external)), saved);
        // The external display is gone: shrink and pull onto the laptop.
        let fitted = fit(saved, Some(laptop));
        assert_eq!((fitted.x, fitted.width), (112., 1400.));
        let fitted = fit(geometry(-1200.), Some(laptop));
        assert_eq!((fitted.x, fitted.y), (0., 50.));
        let tall = Geometry {
            height: 1300.,
            ..geometry(0.)
        };
        assert_eq!(fit(tall, Some(laptop)).height, 982.);
    }

    #[test]
    fn global_monitor_coordinates_are_kept_on_their_display() {
        // Other platforms report displays in one global space.
        let left = Bounds::new(point(px(-1600.), px(0.)), size(px(1600.), px(1000.)));
        assert_eq!(fit(geometry(-1200.), Some(left)), geometry(-1200.));
        let small = Geometry {
            width: 20.,
            height: 20.,
            ..geometry(-300.)
        };
        let fitted = fit(small, Some(left));
        assert_eq!((fitted.width, fitted.height), (640., 400.));
        assert_eq!(fit(geometry(5000.), None).x, 5000.);
    }

    fn stored(path: &Path, restored: Vec<Record>) -> WindowState {
        WindowState {
            held: None,
            main: None,
            restored: restored.into(),
            live: Vec::new(),
            hosted: None,
            by_size: !cfg!(target_os = "macos"),
            writer: Some(Writer::start("window-state", path.to_path_buf()).unwrap()),
            quitting: false,
        }
    }

    #[cfg(feature = "moonframe")]
    #[test]
    fn the_main_windows_place_is_carried_over_once() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join("window-state.json");
        let hosted = dir.path().join("sheprd").join("window.json");
        let display = Uuid::from_u128(7);
        let main = Record::from(Geometry {
            display: Some(display),
            ..geometry(40.)
        });
        write(&own, &[main.clone(), record(300.)]).unwrap();

        assert!(!stored(&own, Vec::new()).carry_over(&hosted).unwrap());
        assert!(!hosted.exists());
        assert!(
            stored(&own, vec![main.clone()])
                .carry_over(&hosted)
                .unwrap()
        );
        let read_back = || -> serde_json::Value {
            serde_json::from_slice(&fs::read(&hosted).unwrap()).unwrap()
        };
        // The shape Moonframe reads (`placement::Saved`).
        let expected = serde_json::json!({
            "state": "windowed",
            "frame": { "x": 40.0, "y": 50.0, "width": 900.0, "height": 700.0 },
            "display": display.to_string(),
        });
        assert_eq!(read_back(), expected);
        // Moonframe's window has moved since, or the person's has: neither
        // launch overwrites the other's place again.
        assert!(
            !stored(&own, vec![record(500.)])
                .carry_over(&hosted)
                .unwrap()
        );
        assert_eq!(read_back(), expected);
        assert_eq!(read(&own).unwrap(), vec![main, record(300.)]);
    }

    #[test]
    fn a_hosted_main_window_leaves_the_classic_ones_place_and_keeps_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("windows.json");
        let mut state = stored(&path, vec![record(0.), record(300.), record(600.)]);
        // The host reopens the two beside the main one.
        assert_eq!(state.hold_main(record(-900.)), 2);
        let ids = [WindowId::from(1), WindowId::from(2)];
        for id in ids {
            let opened = state.next_record(Bounds::default());
            state.update(id, opened);
        }
        state.update(ids[0], record(310.));
        state.closed(ids[1]);
        state.shutdown().unwrap().finish();
        assert_eq!(read(&path).unwrap(), vec![record(0.), record(310.)]);

        // Closing the last of them leaves the main one's place alone.
        let mut state = stored(&path, vec![record(0.), record(310.)]);
        state.hold_main(record(-900.));
        let opened = state.next_record(Bounds::default());
        state.update(ids[0], opened);
        state.closed(ids[0]);
        state.shutdown().unwrap().finish();
        assert_eq!(read(&path).unwrap(), vec![record(0.)]);
    }

    #[test]
    fn without_a_classic_place_the_hosted_window_counts_as_the_main_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("windows.json");
        let mut state = stored(&path, Vec::new());
        assert_eq!(state.hold_main(record(20.)), 0);
        state.update(WindowId::from(1), record(48.));
        state.shutdown().unwrap().finish();
        // So the next launch opens a second window again, not only one.
        assert_eq!(read(&path).unwrap(), vec![record(20.), record(48.)]);
    }
}
