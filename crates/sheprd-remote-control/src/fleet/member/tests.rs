//! The member a device speaks for needs the tunnel's proof, and the
//! proof, the device's own keys, and one member's bundle must agree.

use super::*;
use crate::{
    auth::devices::RelayKeys,
    control::fleet::{Bundle, Log, sync::text},
    web::tests::{signed_in, state},
};
use std::sync::Arc;

fn fleet_state(dir: &std::path::Path) -> (Shared, [Bundle; 3]) {
    let mut state = state(dir);
    let fleet = crate::fleet::Fleet::load(dir, crate::web::now_ms()).unwrap();
    let (log, members) = Log::preferences_test_fleet();
    fleet.inner().log = Some(log);
    Arc::get_mut(&mut state).unwrap().fleet = Some(Arc::new(fleet));
    (state, members)
}

/// A signed-in device holding `dial`'s dial key and `tunnel`'s tunnel key.
fn device(state: &Shared, seed: u8, dial: &Bundle, tunnel: &Bundle) -> DeviceId {
    let (device, _) = signed_in(state, seed);
    let keys = RelayKeys {
        dial: text(&dial.dial),
        tunnel: text(&tunnel.tunnel),
    };
    assert!(
        state
            .auth()
            .devices_mut()
            .set_relay(&device, keys, crate::web::now_ms())
            .unwrap()
    );
    device
}

#[test]
fn a_device_speaks_for_a_member_only_through_a_tunnel_that_proved_its_key() {
    let dir = tempfile::tempdir().unwrap();
    let (state, [a, b, _]) = fleet_state(dir.path());
    let device = device(&state, 6, &a, &a);
    let proof = |bundle: &Bundle| Some(ProvenTunnel(bundle.tunnel));
    assert_eq!(caller_member(&state, &device, proof(&a)), Some(a.id()));
    // Over the network, its enrolled keys prove nothing.
    assert_eq!(caller_member(&state, &device, None), None);
    // Nor through a tunnel that proved someone else's key.
    assert_eq!(caller_member(&state, &device, proof(&b)), None);
}

#[test]
fn the_proof_and_both_stored_keys_must_be_one_members() {
    let dir = tempfile::tempdir().unwrap();
    let (state, [a, b, removed]) = fleet_state(dir.path());
    // a's dial key with b's tunnel key: the tunnel proves b's, but the
    // device is neither member.
    let mixed = device(&state, 6, &a, &b);
    assert_eq!(
        caller_member(&state, &mixed, Some(ProvenTunnel(b.tunnel))),
        None
    );
    // A removed member's keys, proven or not, are no member's.
    let former = device(&state, 7, &removed, &removed);
    assert_eq!(
        caller_member(&state, &former, Some(ProvenTunnel(removed.tunnel))),
        None
    );
}

#[test]
fn without_a_fleet_no_device_speaks_for_a_member() {
    let dir = tempfile::tempdir().unwrap();
    let (state, [a, _, _]) = fleet_state(dir.path());
    let live = device(&state, 6, &a, &a);
    state.fleet.as_ref().unwrap().inner().log = None;
    assert_eq!(
        caller_member(&state, &live, Some(ProvenTunnel(a.tunnel))),
        None
    );
}
