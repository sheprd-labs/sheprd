use super::*;
use crate::providers::Draft;

#[test]
fn before_the_request_require_the_exact_version_profile_nonce_and_capability() {
    let expected = Challenge {
        nonce: "current".into(),
        capability: "manage-providers".into(),
        profile: "sheprd".into(),
        version: VERSION,
    };
    let good = "{\"version\":1,\"capability\":\"manage-providers\",\"profile\":\"sheprd\",\"nonce\":\"current\"}\n";
    assert!(expected.verify(&mut good.as_bytes()).is_ok());
    for bad in [
        good.replace("current", "replayed"),
        good.replace("manage-providers", "chat"),
        good.replace("sheprd", "simple"),
        good.replace(":1", ":2"),
        good.trim_end().to_owned(),
        format!("{}{}", " ".repeat(512), good),
        format!("unrelated shell output\n{good}"),
        good.replace("{", "{\"other\":true,"),
    ] {
        assert!(matches!(
            expected.verify(&mut bad.as_bytes()),
            Err(Error::RemoteHandshake)
        ));
    }
}

fn manual() -> Operation {
    Operation::OauthManual {
        revision: 0,
        draft: Draft {
            kind: "openai-codex".into(),
            ..Draft::default()
        },
    }
}

#[test]
fn reject_unrelated_login_challenges_and_remote_loopback_sign_in() {
    let event = |url: &str| Event::Login {
        url: url.into(),
        code: String::new(),
        expires_in: 180,
    };
    let valid = event("https://auth.openai.com/oauth/authorize?state=sample");
    assert!(check_login(&manual(), &valid).is_ok());
    assert!(check_login(&Operation::Snapshot, &valid).is_err());
    for url in [
        "https://auth.openai.com.other.invalid/oauth/authorize?a",
        "http://auth.openai.com/oauth/authorize?a",
        "https://auth.openai.com@other.invalid/oauth/authorize?a",
    ] {
        assert!(check_login(&manual(), &event(url)).is_err());
    }
    assert!(!permitted(&Operation::Oauth {
        revision: 0,
        draft: Draft {
            kind: "openai-codex".into(),
            ..Draft::default()
        }
    }));
    assert!(!permitted(&Operation::OauthManual {
        revision: 0,
        draft: Draft {
            kind: "openai-codex".into(),
            key: Some("unrelated-test-key".into()),
            ..Draft::default()
        }
    }));
    assert!(!permitted(&Operation::Import {
        revision: 0,
        source: "codex-cli".into(),
        kind: "openai-codex".into(),
        audience: "https://fixture.invalid".into(),
        alias: "Fixture".into(),
        consent: true
    }));
}

#[cfg(unix)]
mod fixture;
