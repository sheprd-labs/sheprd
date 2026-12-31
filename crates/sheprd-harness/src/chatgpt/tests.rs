#![allow(clippy::unwrap_used, clippy::expect_used)]
// The private-file store exists only on Unix.
#![cfg(unix)]

use std::{io::Write, net::TcpStream, thread, time::Duration};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use secrecy::ExposeSecret;
use serde_json::json;
use sheprd_credentials::Store;

use super::{Account, Error, now};
use crate::test_server::serve;

fn account(dir: &tempfile::TempDir, auth: &str) -> Account {
    Account::at(dir.path().to_owned(), Store::File, auth)
}

fn id_token(email: &str) -> String {
    let claims = URL_SAFE_NO_PAD.encode(json!({"email": email}).to_string());
    format!("e30.{claims}.sig")
}

fn seed(account: &Account, access: &str, expires_at: u64, scope: &str) {
    account.seed(access, expires_at, scope).unwrap();
    let mut tokens = account.tokens().unwrap().unwrap();
    tokens.id_token = Some(id_token("me@example.com"));
    account.save_tokens(Some(&tokens)).unwrap();
}

const SCOPE: &str = "openid email offline_access resource.invoke chatgpt.tokens.use.direct";

#[test]
fn signed_out_until_tokens_are_saved() {
    let dir = tempfile::tempdir().unwrap();
    let account = account(&dir, "http://127.0.0.1:9");
    assert!(account.status().unwrap().is_none());
    assert!(matches!(account.bearer(), Err(Error::SignedOut)));
}

#[test]
fn a_current_token_is_used_without_refreshing() {
    let dir = tempfile::tempdir().unwrap();
    let account = account(&dir, "http://127.0.0.1:9");
    seed(&account, "access-1", now() + 3600, SCOPE);
    assert_eq!(account.bearer().unwrap().expose_secret(), "access-1");
    let status = account.status().unwrap().unwrap();
    assert_eq!(status.email.as_deref(), Some("me@example.com"));
    assert!(status.plan_usage);
}

#[test]
fn a_sign_in_without_the_plan_scope_cannot_be_used() {
    let dir = tempfile::tempdir().unwrap();
    let account = account(&dir, "http://127.0.0.1:9");
    seed(&account, "access-1", now() + 3600, "openid email");
    assert!(matches!(account.bearer(), Err(Error::NoPlanUsage)));
}

#[test]
fn an_expiring_token_is_refreshed_and_the_new_refresh_token_kept() {
    let server = serve(|request| {
        assert_eq!(request.path, "/api/accounts/oauth/token");
        assert!(request.body.contains("grant_type=refresh_token"));
        assert!(request.body.contains("client_id=oaiapp_1"));
        assert!(request.body.contains("refresh_token=refresh-1"));
        (
            200,
            "application/json",
            json!({"access_token": "access-2", "refresh_token": "refresh-2", "expires_in": 3600})
                .to_string(),
        )
    });
    let dir = tempfile::tempdir().unwrap();
    let account = account(&dir, &server.base);
    seed(&account, "access-1", now() + 10, SCOPE);
    assert_eq!(account.bearer().unwrap().expose_secret(), "access-2");
    let saved = account.tokens().unwrap().unwrap();
    assert_eq!(saved.refresh.expose_secret(), "refresh-2");
    // The scope and ID token carry over when the refresh leaves them out.
    assert!(saved.allows_plan());
    assert!(saved.id_token.is_some());
}

#[test]
fn a_refresh_token_that_no_longer_works_signs_out() {
    let server = serve(|_| {
        (
            400,
            "application/json",
            json!({"error": "refresh_token_reused"}).to_string(),
        )
    });
    let dir = tempfile::tempdir().unwrap();
    let account = account(&dir, &server.base);
    seed(&account, "access-1", now(), SCOPE);
    assert!(matches!(account.bearer(), Err(Error::Expired)));
    assert!(account.status().unwrap().is_none());
}

#[test]
fn a_failed_refresh_keeps_the_sign_in() {
    let server = serve(|_| (503, "application/json", "{}".to_owned()));
    let dir = tempfile::tempdir().unwrap();
    let account = account(&dir, &server.base);
    seed(&account, "access-1", now(), SCOPE);
    assert!(matches!(
        account.bearer(),
        Err(Error::Status { status: 503, .. })
    ));
    assert!(account.status().unwrap().is_some());
}

/// Opens the callback as the browser would after consent.
fn come_back(redirect: &str, query: &str) -> String {
    let address = redirect
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap()
        .to_owned();
    let mut stream = TcpStream::connect(address).unwrap();
    write!(
        stream,
        "GET /auth/callback?{query} HTTP/1.1\r\nHost: x\r\n\r\n"
    )
    .unwrap();
    let mut page = String::new();
    std::io::Read::read_to_string(&mut stream, &mut page).unwrap();
    page
}

fn query_of(url: &str, name: &str) -> String {
    url::Url::parse(url)
        .unwrap()
        .query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
        .unwrap()
}

#[test]
fn the_first_sign_in_registers_the_issued_app_id() {
    let server = serve(|request| {
        assert!(request.body.contains("grant_type=authorization_code"));
        assert!(request.body.contains("client_id=oaiapp_new"));
        assert!(request.body.contains("code=the-code"));
        assert!(request.body.contains("code_verifier="));
        (
            200,
            "application/json",
            json!({
                "access_token": "access-1", "refresh_token": "refresh-1",
                "id_token": id_token("me@example.com"), "expires_in": 3600,
                "scope": SCOPE,
            })
            .to_string(),
        )
    });
    let dir = tempfile::tempdir().unwrap();
    let account = account(&dir, &server.base);
    let sign_in = account.sign_in("Sheprd").unwrap();
    let url = sign_in.authorize_url().to_owned();
    assert_eq!(query_of(&url, "client_id"), "dynamic_agent_client");
    assert_eq!(query_of(&url, "agent_name_hint"), "Sheprd");
    assert!(query_of(&url, "ext_agent_host_id").starts_with("urn:uuid:"));
    assert!(query_of(&url, "scope").contains("chatgpt.tokens.use.direct"));
    assert_eq!(query_of(&url, "resource"), "https://api.openai.com/v1");
    let redirect = query_of(&url, "redirect_uri");
    assert!(redirect.starts_with("http://127.0.0.1:"));
    let state = query_of(&url, "state");
    let browser = thread::spawn(move || {
        come_back(
            &redirect,
            &format!("code=the-code&state={state}&client_id=oaiapp_new"),
        )
    });
    let status = sign_in.wait(|| false, Duration::from_secs(10)).unwrap();
    assert!(browser.join().unwrap().contains("Signed in"));
    assert_eq!(status.email.as_deref(), Some("me@example.com"));
    assert!(status.plan_usage);
    assert_eq!(
        account.registration().unwrap().client_id.as_deref(),
        Some("oaiapp_new")
    );
    // The next sign-in uses the issued ID and no longer names the app.
    let again = account.sign_in("Sheprd").unwrap();
    assert_eq!(query_of(again.authorize_url(), "client_id"), "oaiapp_new");
    assert!(!again.authorize_url().contains("agent_name_hint"));
}

#[test]
fn a_callback_from_another_sign_in_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let account = account(&dir, "http://127.0.0.1:9");
    let sign_in = account.sign_in("Sheprd").unwrap();
    let redirect = query_of(sign_in.authorize_url(), "redirect_uri");
    let browser = thread::spawn(move || come_back(&redirect, "code=x&state=wrong&client_id=a"));
    assert!(matches!(
        sign_in.wait(|| false, Duration::from_secs(10)),
        Err(Error::StateMismatch)
    ));
    assert!(browser.join().unwrap().contains("failed"));
}

#[test]
fn a_denied_consent_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let account = account(&dir, "http://127.0.0.1:9");
    let sign_in = account.sign_in("Sheprd").unwrap();
    let redirect = query_of(sign_in.authorize_url(), "redirect_uri");
    let browser = thread::spawn(move || come_back(&redirect, "error=access_denied"));
    assert!(matches!(
        sign_in.wait(|| false, Duration::from_secs(10)),
        Err(Error::Refused(reason)) if reason == "access_denied"
    ));
    browser.join().unwrap();
}

#[test]
fn a_different_issued_app_id_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let account = account(&dir, "http://127.0.0.1:9");
    seed(&account, "access-1", now() + 3600, SCOPE);
    let sign_in = account.sign_in("Sheprd").unwrap();
    let url = sign_in.authorize_url().to_owned();
    let (redirect, state) = (query_of(&url, "redirect_uri"), query_of(&url, "state"));
    let browser = thread::spawn(move || {
        come_back(
            &redirect,
            &format!("code=x&state={state}&client_id=oaiapp_other"),
        )
    });
    assert!(matches!(
        sign_in.wait(|| false, Duration::from_secs(10)),
        Err(Error::ClientMismatch)
    ));
    browser.join().unwrap();
}

#[test]
fn signing_out_forgets_the_tokens_but_keeps_the_registration() {
    let server = serve(|request| match request.path.as_str() {
        "/.well-known/openid-configuration" => (200, "application/json", "{}".to_owned()),
        _ => (404, "text/plain", String::new()),
    });
    let dir = tempfile::tempdir().unwrap();
    let account = account(&dir, &server.base);
    seed(&account, "access-1", now() + 3600, SCOPE);
    assert!(account.sign_out().unwrap());
    assert!(account.status().unwrap().is_none());
    assert!(account.registration().unwrap().client_id.is_some());
    assert!(!account.sign_out().unwrap());
}
