//! The real Mac: a helper process holds lid sleep off, one TCP connect says
//! whether the internet answers, and `pmset` reads the battery.

use std::{
    io::{self, Read},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream},
    process::{Child, Stdio},
    time::Duration,
};

/// Cloudflare's resolver over HTTPS, as the network quality probe uses: an
/// address, so no DNS lookup can hang, and a port a sign-in page does not pass.
const TARGET: SocketAddr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(1, 1, 1, 1), 443));
const TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Default)]
pub(super) struct Mac {
    /// Holds lid sleep off for as long as its stdin stays open.
    helper: Option<Child>,
}

impl super::policy::Machine for Mac {
    fn hold(&mut self, held: bool) -> io::Result<()> {
        self.release();
        if !held {
            return Ok(());
        }
        let mut helper = sheprd_client::new_command(std::env::current_exe()?)
            .arg(super::helper::HELPER)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        // The helper answers once it holds, or exits without a word.
        let mut answer = [0];
        let holds = helper
            .stdout
            .take()
            .is_some_and(|mut out| out.read_exact(&mut answer).is_ok());
        self.helper = Some(helper);
        if holds && answer == [super::helper::HOLDS] {
            return Ok(());
        }
        self.release();
        Err(io::Error::other("the lid helper could not stop lid sleep"))
    }

    fn online(&mut self) -> bool {
        TcpStream::connect_timeout(&TARGET, TIMEOUT).is_ok()
    }

    fn battery_low(&mut self) -> bool {
        sheprd_client::new_command("/usr/bin/pmset")
            .args(["-g", "batt"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .is_ok_and(|output| super::battery::low(&String::from_utf8_lossy(&output.stdout)))
    }
}

impl Mac {
    /// Closing the helper's stdin tells it to allow lid sleep and exit.
    fn release(&mut self) {
        if let Some(mut helper) = self.helper.take() {
            drop(helper.stdin.take());
            let _ = helper.wait();
        }
    }
}

impl Drop for Mac {
    fn drop(&mut self) {
        self.release();
    }
}
