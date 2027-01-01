//! AppKit's word that a window finished entering full screen. GPUI passes on
//! only the resize, which comes as the animation starts, and macOS can still
//! throw the window out during the animation.
// Observing a notification needs a block AppKit calls back, and reaching the
// `NSWindow` behind GPUI's handle means dereferencing the raw view pointer.
#![allow(unsafe_code)]

use async_channel::Sender;
use block2::RcBlock;
use gpui::Window;
use objc2::{
    MainThreadMarker,
    rc::Retained,
    runtime::{NSObjectProtocol, ProtocolObject},
};
use objc2_app_kit::{NSView, NSWindow, NSWindowDidEnterFullScreenNotification};
use objc2_foundation::{NSNotification, NSNotificationCenter};
use std::ptr::NonNull;
use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// Sends `true` each time one window has entered full screen, until dropped.
pub(crate) struct Entered(Retained<ProtocolObject<dyn NSObjectProtocol>>);

impl Entered {
    /// Watches `window`. `None` when it has no native window, as in tests.
    pub(crate) fn watch(window: &Window, entered: Sender<bool>) -> Option<Self> {
        let native = native_window(window)?;
        let block = RcBlock::new(move |_: NonNull<NSNotification>| {
            // Full or closed when the wait has already ended.
            let _ = entered.try_send(true);
        });
        // SAFETY: the object is a live window, which the center only compares
        // with the poster. AppKit posts on the main thread, where the block
        // then runs; the channel's sender may be used from any thread. The
        // center keeps a copy of the block.
        Some(Self(unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(NSWindowDidEnterFullScreenNotification),
                Some(&native),
                None,
                &block,
            )
        }))
    }
}

impl Drop for Entered {
    fn drop(&mut self) {
        // SAFETY: the token is the one the center returned for this observer.
        unsafe { NSNotificationCenter::defaultCenter().removeObserver((*self.0).as_ref()) };
    }
}

/// The `NSWindow` behind `window`.
fn native_window(window: &Window) -> Option<Retained<NSWindow>> {
    // Window has an inherent `window_handle` of its own.
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return None;
    };
    MainThreadMarker::new()?;
    // SAFETY: the handle borrows `window`, whose GPUI view is an `NSView`
    // alive for as long as that borrow, and this is the main thread.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    view.window()
}
