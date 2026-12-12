//! The process that stops the sleep a closing lid starts. It holds for as
//! long as its stdin stays open, so lid sleep comes back when the app lets
//! go, quits, or crashes: the kernel keeps this setting after the process
//! that made it exits, and a Mac that stays awake in a bag must not depend on
//! a clean quit.
//!
//! The setting is `IOPMrootDomain`'s clamshell sleep state, the one `powerd`
//! sets for its own lid-closed assertions. Unlike `pmset disablesleep` it
//! needs no root. It has no public header, so the selector is spelled out.
#![allow(unsafe_code)]

use std::{
    ffi::{OsString, c_char, c_void},
    io::{Read, Write},
    process::ExitCode,
};

/// The app's first argument for this process.
pub(crate) const HELPER: &str = "__hold-lid-awake";
/// What the helper writes once lid sleep is off.
pub(crate) const HOLDS: u8 = b'1';

/// `kPMSetClamshellSleepState` in xnu's `RootDomainUserClient.h`: one scalar,
/// nonzero to stop lid sleep.
const SET_CLAMSHELL_SLEEP_STATE: u32 = 12;
const KERN_SUCCESS: i32 = 0;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> *const c_void;
    fn IOServiceGetMatchingService(main_port: u32, matching: *const c_void) -> u32;
    fn IOServiceOpen(service: u32, owning_task: u32, kind: u32, connection: *mut u32) -> i32;
    fn IOServiceClose(connection: u32) -> i32;
    fn IOObjectRelease(object: u32) -> i32;
    fn IOConnectCallScalarMethod(
        connection: u32,
        selector: u32,
        input: *const u64,
        input_count: u32,
        output: *mut u64,
        output_count: *mut u32,
    ) -> i32;
}

unsafe extern "C" {
    static mach_task_self_: u32;
}

/// A connection to the power management root domain.
struct RootDomain(u32);

impl RootDomain {
    fn open() -> Option<Self> {
        let mut connection = 0;
        // SAFETY: the name is a NUL-terminated literal. The matching
        // dictionary is consumed by `IOServiceGetMatchingService`, whose
        // service is released here once the connection holds its own
        // reference. `connection` is written only on success.
        let opened = unsafe {
            let service =
                IOServiceGetMatchingService(0, IOServiceMatching(c"IOPMrootDomain".as_ptr()));
            if service == 0 {
                return None;
            }
            let opened = IOServiceOpen(service, mach_task_self_, 0, &raw mut connection);
            IOObjectRelease(service);
            opened
        };
        (opened == KERN_SUCCESS).then_some(Self(connection))
    }

    fn stop_lid_sleep(&self, stop: bool) -> bool {
        let input = u64::from(stop);
        // SAFETY: the connection is open, and the method reads one scalar
        // and writes none.
        let result = unsafe {
            IOConnectCallScalarMethod(
                self.0,
                SET_CLAMSHELL_SLEEP_STATE,
                &raw const input,
                1,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        result == KERN_SUCCESS
    }
}

impl Drop for RootDomain {
    fn drop(&mut self) {
        // SAFETY: the connection is open and closed exactly once.
        unsafe {
            IOServiceClose(self.0);
        }
    }
}

/// Runs the helper when the arguments ask for it.
pub(crate) fn run_helper(args: &[OsString]) -> Option<ExitCode> {
    if args.first().is_none_or(|arg| arg != HELPER) {
        return None;
    }
    let Some(domain) = RootDomain::open() else {
        return Some(ExitCode::FAILURE);
    };
    if !domain.stop_lid_sleep(true) {
        return Some(ExitCode::FAILURE);
    }
    let mut out = std::io::stdout().lock();
    if out.write_all(&[HOLDS]).and_then(|()| out.flush()).is_ok() {
        // Blocks until the app closes the pipe or is gone.
        let _ = std::io::stdin().lock().read_to_end(&mut Vec::new());
    }
    Some(if domain.stop_lid_sleep(false) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
