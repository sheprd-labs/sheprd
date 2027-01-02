use super::{connected, terminal};
use crate::{Error, Method, stall, wire::Terminal};
use serde_json::{Value, json};

fn read(change: impl FnOnce(&mut Value)) -> Terminal {
    let mut value = terminal("t1");
    value["pid"] = json!(7);
    change(&mut value);
    serde_json::from_value(value).unwrap()
}

fn named() -> Terminal {
    read(|value| value["foreground"] = json!({"pid": 7, "name": "sheprd-acp"}))
}

#[test]
fn only_a_core_that_names_no_program_at_all_is_suspected() {
    let unnamed = || read(|_| {});
    assert!(stall::suspected(&[unnamed(), unnamed()]));
    assert!(!stall::suspected(&[unnamed(), named()]));
    assert!(!stall::suspected(&[]));
}

#[test]
fn terminals_with_no_program_here_raise_no_suspicion() {
    assert!(!stall::suspected(&[
        read(|value| value["state"] = json!("finished")),
        read(|value| value["address"] = json!("box/t7")),
        read(|value| value["pid"] = Value::Null),
    ]));
}

fn confirmed(answer: Value) -> crate::Result<bool> {
    let (core, mut server) = connected();
    let served = std::thread::spawn(move || {
        let request = server.request();
        assert_eq!(request["method"], "terminal.run");
        let mut message = json!({"jsonrpc": "2.0", "id": request["id"]});
        message
            .as_object_mut()
            .unwrap()
            .extend(answer.as_object().unwrap().clone());
        server.send(
            0,
            crate::frame::Kind::Data,
            &serde_json::to_vec(&message).unwrap(),
        );
        server
    });
    let verdict = stall::confirm(&core);
    drop(served.join().unwrap());
    verdict
}

fn refusal(kind: &str, message: &str) -> Value {
    json!({"error": {"code": -32000, "message": message, "data": {"kind": kind}}})
}

#[test]
fn a_holder_that_does_not_answer_is_confirmed() {
    let refused = refusal("spawn_failed", "the holder did not answer");
    assert!(confirmed(refused).unwrap());
}

#[test]
fn a_probe_that_starts_clears_the_holder() {
    assert!(!confirmed(json!({"result": terminal("t9")})).unwrap());
}

/// A wrong verdict would restart a healthy core.
#[test]
fn any_other_failure_is_no_verdict() {
    assert!(confirmed(refusal("spawn_failed", "no such file")).is_err());
    assert!(confirmed(refusal("unavailable", "the holder did not answer")).is_err());
    assert!(!Error::Timeout(Method::TerminalRun).stalled_holder());
    assert!(!Error::Lost.stalled_holder());
}
