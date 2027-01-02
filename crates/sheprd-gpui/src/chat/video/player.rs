//! AVFoundation playing one movie file: it decodes off this thread and plays
//! the sound; the frames come out as the buffers GPUI draws.
//!
//! `objc2-av-foundation` has no safe binding, hence `unsafe`. The
//! alternatives were bundling a decoder for untrusted files in this process,
//! or a native player view, which would sit over the chat's scrolling and
//! menus. Everything here runs on the main thread: [`Player`] is made only
//! with its marker, and its Objective-C pointers keep it from being sent.
#![allow(unsafe_code)]

use gpui::SurfaceSource;
use objc2::{AnyThread as _, MainThreadMarker, rc::Retained, runtime::AnyObject};
use objc2_av_foundation::{
    AVPlayer, AVPlayerItem, AVPlayerItemStatus, AVPlayerItemVideoOutput,
    AVVideoColorPrimaries_ITU_R_709_2, AVVideoColorPrimariesKey, AVVideoColorPropertiesKey,
    AVVideoTransferFunction_ITU_R_709_2, AVVideoTransferFunctionKey,
    AVVideoYCbCrMatrix_ITU_R_601_4, AVVideoYCbCrMatrixKey,
};
use objc2_core_foundation::CFRetained;
use objc2_core_media::CMTime;
use objc2_core_video::{CVPixelBuffer, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL, ns_string};
use std::path::Path;

/// Time units in a second, for seeking.
const SCALE: i32 = 600;

pub(super) struct Player {
    player: Retained<AVPlayer>,
    item: Retained<AVPlayerItem>,
    output: Retained<AVPlayerItemVideoOutput>,
    frame: Option<CFRetained<CVPixelBuffer>>,
}

impl Drop for Player {
    fn drop(&mut self) {
        // SAFETY: the player lives on this thread, as GPUI's views do.
        unsafe { self.player.pause() };
    }
}

impl Player {
    /// Starts playing `path`.
    pub(super) fn open(path: &Path) -> Option<Self> {
        let main = MainThreadMarker::new()?;
        let url = NSURL::fileURLWithPath(&NSString::from_str(path.to_str()?));
        let settings = settings()?;
        // SAFETY: on the main thread, as `main` shows. The settings are the
        // documented keys with values of their types.
        unsafe {
            let item = AVPlayerItem::playerItemWithURL(&url, main);
            let output = AVPlayerItemVideoOutput::initWithOutputSettings(
                AVPlayerItemVideoOutput::alloc(),
                Some(&settings),
            );
            item.addOutput(&output);
            let player = AVPlayer::playerWithPlayerItem(Some(&item), main);
            player.play();
            Some(Self {
                player,
                item,
                output,
                frame: None,
            })
        }
    }

    /// Takes the frame due now; whether it is another one.
    pub(super) fn advance(&mut self) -> bool {
        // SAFETY: called on the main thread, and a null display time is
        // allowed.
        let frame = unsafe {
            let now = self.item.currentTime();
            if !self.output.hasNewPixelBufferForItemTime(now) {
                return false;
            }
            self.output
                .copyPixelBufferForItemTime_itemTimeForDisplay(now, std::ptr::null_mut())
        };
        let Some(frame) = frame else {
            return false;
        };
        self.frame = Some(frame.into());
        true
    }

    pub(super) fn frame(&self) -> Option<SurfaceSource> {
        self.frame.clone().map(SurfaceSource::Surface)
    }

    pub(super) fn failed(&self) -> bool {
        // SAFETY: a plain read on the main thread.
        unsafe { self.item.status() == AVPlayerItemStatus::Failed }
    }

    pub(super) fn playing(&self) -> bool {
        // SAFETY: a plain read on the main thread.
        unsafe { self.player.rate() != 0. }
    }

    pub(super) fn set_playing(&self, playing: bool) {
        // SAFETY: on the main thread.
        unsafe {
            if playing {
                self.player.play();
            } else {
                self.player.pause();
            }
        }
    }

    /// Seconds played, and of the whole once known.
    pub(super) fn position(&self) -> (f64, Option<f64>) {
        // SAFETY: plain reads on the main thread.
        let (at, whole) = unsafe {
            (
                self.item.currentTime().seconds(),
                self.item.duration().seconds(),
            )
        };
        let known = |seconds: f64| (seconds.is_finite() && seconds >= 0.).then_some(seconds);
        (
            known(at).unwrap_or(0.),
            known(whole).filter(|whole| *whole > 0.),
        )
    }

    pub(super) fn seek(&self, seconds: f64) {
        // SAFETY: on the main thread, with valid times.
        unsafe {
            let near = CMTime::with_seconds(0.05, SCALE);
            self.player.seekToTime_toleranceBefore_toleranceAfter(
                CMTime::with_seconds(seconds, SCALE),
                near,
                near,
            );
        }
    }
}

/// The one pixel format GPUI draws, in the color matrix its shader reads.
fn settings() -> Option<Retained<NSDictionary<NSString, AnyObject>>> {
    // SAFETY: constants of the framework, missing only where it is too old.
    let (properties, colors) = unsafe {
        (
            AVVideoColorPropertiesKey?,
            [
                (
                    AVVideoColorPrimariesKey?,
                    AVVideoColorPrimaries_ITU_R_709_2?,
                ),
                (
                    AVVideoTransferFunctionKey?,
                    AVVideoTransferFunction_ITU_R_709_2?,
                ),
                (AVVideoYCbCrMatrixKey?, AVVideoYCbCrMatrix_ITU_R_601_4?),
            ],
        )
    };
    let colors =
        NSDictionary::from_slices(&colors.map(|(key, _)| key), &colors.map(|(_, value)| value));
    let format = NSNumber::new_u32(kCVPixelFormatType_420YpCbCr8BiPlanarFullRange);
    let metal = NSNumber::new_bool(true);
    let surface = NSDictionary::<NSString, AnyObject>::new();
    let values: [&AnyObject; 4] = [&format, &metal, &surface, &colors];
    Some(NSDictionary::from_slices(
        &[
            ns_string!("PixelFormatType"),     // i18n: data
            ns_string!("MetalCompatibility"),  // i18n: data
            ns_string!("IOSurfaceProperties"), // i18n: data
            properties,
        ],
        &values,
    ))
}
