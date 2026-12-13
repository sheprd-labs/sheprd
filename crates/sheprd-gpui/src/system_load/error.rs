//! Why reading a host's CPU and memory failed.

#[derive(Debug, thiserror::Error)]
pub enum Error {
    // keep-sorted start
    /// The host's bedside daemon could not be reached or read.
    #[cfg(feature = "bedside")]
    #[error("Could not read this host's bedside daemon.")]
    Bedside(#[source] bedside_client::ConnError),
    /// A daemon from before events refused to send them; it is read
    /// without.
    #[cfg(feature = "bedside")]
    #[error("This host's bedside does not send events.")]
    BedsideNoEvents,
    /// The daemon's protocol version (its hello's or its info's `proto`), if
    /// it said, when it is not this Sheprd's.
    #[cfg(feature = "bedside")]
    #[error("This host's bedside speaks protocol {0:?}, not this Sheprd's.")]
    BedsideProtocol(Option<u32>),
    /// A kind of host no bedside is asked on (WSL, cloud, demo).
    #[cfg(feature = "bedside")]
    #[error("This host is not read through bedside.")]
    BedsideUnsupported,
    #[error("CPU and memory output was not understood.")]
    Output,
    #[error("Could not read CPU and memory on this host.")]
    Remote(#[source] Box<crate::Error>),
    /// The host's `uname -s`, bounded, so the message names what it is.
    #[error("CPU and memory cannot be read on {0:?} hosts.")]
    Unsupported(String),
    // keep-sorted end
}
