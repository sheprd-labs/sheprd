//! Keeps a MacBook awake with its lid closed while the cup is on, as
//! `keep_awake_lid_closed` says. The cup's own hold stops idle sleep only;
//! the sleep a closing lid starts needs this second hold.
//!
//! One thread decides when to hold. With "online" it holds while the internet
//! answers, so a Mac carried away from its network sleeps instead of running
//! in a bag. Neither policy holds on a low battery. The checks can block for
//! seconds, so they stay on this thread and the cup never waits for them.

use crate::config::status_bar::LidClosed;

#[cfg(any(target_os = "macos", test))]
mod battery;
#[cfg(target_os = "macos")]
pub(crate) mod helper;
#[cfg(all(target_os = "macos", not(test)))]
mod mac;
#[cfg(any(target_os = "macos", test))]
mod policy;

/// Makes the lid thread follow `policy`, starting it for the first policy
/// that holds. `Sleep` ends any hold at once.
#[cfg(all(target_os = "macos", not(test)))]
pub(super) fn follow(policy: LidClosed) {
    use std::sync::{Mutex, PoisonError, mpsc::Sender};

    /// The thread's inbox. The app never drops it; quitting closes the
    /// helper's pipe, which allows lid sleep again.
    static WATCH: Mutex<Option<Sender<LidClosed>>> = Mutex::new(None);

    let mut watch = WATCH.lock().unwrap_or_else(PoisonError::into_inner);
    if watch.is_none() && policy != LidClosed::Sleep {
        let (sender, policies) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("herdr-keepawake-lid".into())
            .spawn(move || policy::run(&policies, policy::Lid::new(mac::Mac::default())));
        match spawned {
            Ok(_) => *watch = Some(sender),
            Err(error) => {
                tracing::warn!(category = "caffeine", %error, "could not start the lid thread");
            }
        }
    }
    // A thread that stopped holds nothing; the next policy starts another.
    if watch
        .as_ref()
        .is_some_and(|watch| watch.send(policy).is_err())
    {
        *watch = None;
    }
}

/// Other systems keep their own lid setting, and tests hold nothing real.
#[cfg(not(all(target_os = "macos", not(test))))]
pub(super) fn follow(_: LidClosed) {}
