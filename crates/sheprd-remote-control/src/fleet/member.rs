//! Which fleet member a signed-in device speaks for, as the vault sync and
//! preferences sync routes ask before they open a mailbox, take a push, or
//! lend a lease.
//!
//! A device's stored relay keys are public and its own to set
//! (`POST /api/relay` takes any keys no other device holds), so they name
//! a member without proving anything. What proves it is the tunnel: a
//! relay session's handshake shows the dialer holds the private half of
//! the tunnel key it presents, and the session marks its requests with
//! that key ([`ProvenTunnel`]). A device speaks for a member only when
//! that proven key is the member's, and its stored relay keys are both
//! the member's too. A request with no proof — over the network, or a
//! browser through a web share — speaks for no member.

use crate::control::{DeviceId, fleet::MemberId};
use crate::web::Shared;

/// The tunnel static key (X25519) a relay session's handshake proved,
/// marking every request that session carries.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ProvenTunnel(pub(crate) [u8; 32]);

/// The live member `device` speaks for on a request that came through a
/// tunnel proving `tunnel`; `None` without a proof, or when the proof,
/// the device's keys, and one member's bundle do not all agree.
pub(crate) fn caller_member(
    state: &Shared,
    device: &DeviceId,
    tunnel: Option<ProvenTunnel>,
) -> Option<MemberId> {
    tunneled(state, device, tunnel?)
}

/// The live member whose keys `device` holds, on a request whose tunnel
/// proved the same tunnel key.
fn tunneled(state: &Shared, device: &DeviceId, tunnel: ProvenTunnel) -> Option<MemberId> {
    let ProvenTunnel(proven) = tunnel;
    let relay = state.auth().devices().get(device)?.relay.clone()?;
    let dial = relay.dial_key()?;
    if relay.tunnel_key()? != proven {
        return None;
    }
    let inner = state.fleet.as_ref()?.inner();
    let mut holders = inner
        .log
        .as_ref()?
        .state()
        .members
        .iter()
        .filter(|(_, member)| member.bundle.dial == dial && member.bundle.tunnel == proven);
    let (&id, _) = holders.next()?;
    // Two members naming one key say nothing about which one dialed.
    holders.next().is_none().then_some(id)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
