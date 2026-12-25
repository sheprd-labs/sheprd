//! A device holding a fleet member's relay keys speaks for that member
//! only through a relay session whose tunnel proved the member's key: the
//! same session's bearer over the network speaks for no one
//! (`fleet::member`).

use super::*;
use crate::control::fleet::Log;

/// Sends `request` (an HTTP/1.1 text) through a fresh relay session as
/// `tunnel_keys` and `dial`, and answers the status line and body.
async fn through_relay(
    quic: SocketAddr,
    pin: sheprd_relay::pin::Pin,
    route: RouteId,
    identity: &Identity,
    (tunnel_keys, dial): (&TunnelKeys, &SigningKey),
    client: rustls::ClientConfig,
    request: &str,
) -> String {
    let connection = client::connect(quic, pin).await.unwrap();
    let (send_half, recv_half) = client::dial(&connection, route, dial).await.unwrap();
    let (initiator, first) = Initiator::session(tunnel_keys, identity, route.as_bytes()).unwrap();
    let tunnel = stream::connect(
        join(recv_half, send_half),
        initiator,
        &first,
        identity.x25519(),
    )
    .await
    .unwrap();
    let mut https = tokio_rustls::TlsConnector::from(Arc::new(client))
        .connect(ServerName::IpAddress(Ipv4Addr::LOCALHOST.into()), tunnel.io)
        .await
        .unwrap();
    https.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    let _ = https.read_to_end(&mut response).await;
    String::from_utf8_lossy(&response).into_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_tunnel_that_proved_a_members_key_speaks_for_it() {
    let (http, quic, pin) = relay().await;
    let dir = tempfile::tempdir().unwrap();
    let mut shared = state(dir.path());
    let endpoint = Endpoint::parse(&format!("http://{http}")).unwrap();
    let relays = Arc::new(Relays::load(dir.path(), vec![endpoint.into()]).unwrap());
    // The fleet lists a computer member whose relay keys this test holds
    // the private halves of.
    let tunnel_keys = TunnelKeys::from_secrets([0x61; 32], [0x62; 64]);
    let dial = SigningKey::from_slice(&[0x63; 32]).unwrap();
    let dial_point: [u8; 33] = public(&dial).as_slice().try_into().unwrap();
    let (log, member) = Log::preferences_test_member(dial_point, tunnel_keys.identity().x25519());
    let fleet = crate::fleet::Fleet::load(dir.path(), crate::web::now_ms()).unwrap();
    fleet.inner().log = Some(log);
    {
        let state = Arc::get_mut(&mut shared).unwrap();
        state.relay = Some(Arc::clone(&relays));
        state.fleet = Some(Arc::new(fleet));
    }
    // A device signed in over the network enrolls exactly those keys.
    let (_device, token) = signed_in(&shared, 9);
    let mut enroll = post(
        "/api/relay",
        serde_json::json!({
            "dial": URL_SAFE_NO_PAD.encode(public(&dial)),
            "tunnel": URL_SAFE_NO_PAD.encode(tunnel_keys.identity().x25519()),
        }),
    );
    enroll.headers_mut().insert(
        header::AUTHORIZATION,
        format!("Bearer {token}").parse().unwrap(),
    );
    assert_eq!(send(&shared, enroll).await.0, StatusCode::OK);

    let body = format!(r#"{{"recipient":"{}"}}"#, member.id());
    // Over the network, the enrolled keys prove nothing.
    let mut direct = post(
        "/api/v2/preferences/sync/pull",
        serde_json::from_str(&body).unwrap(),
    );
    direct.headers_mut().insert(
        header::AUTHORIZATION,
        format!("Bearer {token}").parse().unwrap(),
    );
    assert_eq!(send(&shared, direct).await.0, StatusCode::FORBIDDEN);

    // Through the relay, whose handshake proves the tunnel key, the same
    // bearer opens the member's mailbox.
    let mut request = crate::web::tests::get("/api/relay");
    request.headers_mut().insert(
        header::AUTHORIZATION,
        format!("Bearer {token}").parse().unwrap(),
    );
    let (_, _, info) = send(&shared, request).await;
    let info: serde_json::Value = serde_json::from_str(&info).unwrap();
    let identity = Identity::from_bytes(
        &URL_SAFE_NO_PAD
            .decode(info["identity"].as_str().unwrap())
            .unwrap(),
    )
    .unwrap();
    let route = RouteId::parse(info["route"].as_str().unwrap()).unwrap();
    let (_stop, stopped) = watch::channel(false);
    let (served, client) = served(dir.path(), &shared);
    relays.start(served, stopped);
    listening(&relays).await;
    let request = format!(
        "POST /api/v2/preferences/sync/pull HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let response = through_relay(
        quic,
        pin,
        route,
        &identity,
        (&tunnel_keys, &dial),
        client,
        &request,
    )
    .await;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.contains(r#""envelopes":[]"#), "{response}");
}
