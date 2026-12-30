//! AppKit's word that a window finished entering full screen. GPUI passes on
//! only the resize, which comes as the animation starts.
// Observing a notification needs a block AppKit calls back.
#![allow(unsafe_code)]

use async_channel::Sender;
use block2::RcBlock;
use objc2::{
    rc::Retained,
    runtime::{NSObjectProtocol, ProtocolObject},
};
use objc2_app_kit::NSWindowDidEnterFullScreenNotification;
use objc2_foundation::{NSNotification, NSNotificationCenter};
use std::ptr::NonNull;

/// Watches for the next window that has entered full screen, until dropped.
/// Any window will do: they enter it one after the other.
pub(super) struct Entered(Retained<ProtocolObject<dyn NSObjectProtocol>>);

impl Entered {
    pub(super) fn watch(entered: Sender<()>) -> Self {
        let block = RcBlock::new(move |_: NonNull<NSNotification>| {
            // Full or closed when the wait has already ended.
            let _ = entered.try_send(());
        });
        // SAFETY: a nil object matches every window's posts. AppKit posts on
        // the main thread, where the block then runs; the channel's sender may
        // be used from any thread. The center keeps a copy of the block.
        Self(unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(NSWindowDidEnterFullScreenNotification),
                None,
                None,
                &block,
            )
        })
    }
}

impl Drop for Entered {
    fn drop(&mut self) {
        // SAFETY: the token is the one the center returned for this observer.
        unsafe { NSNotificationCenter::defaultCenter().removeObserver((*self.0).as_ref()) };
    }
}
