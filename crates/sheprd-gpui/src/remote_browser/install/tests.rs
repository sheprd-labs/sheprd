use super::*;

fn ssh(target: &str) -> ConnectTarget {
    ConnectTarget::Ssh {
        target: target.into(),
        session: "default".into(),
    }
}

fn key(target: &str, choice: Choice) -> Key {
    let scope = crate::browser::Scope::endpoint("ssh:box");
    (scope, ssh(target), choice)
}

#[test]
fn a_device_edited_to_name_another_machine_gets_the_tools_again() {
    let mut tried = Tried::default();
    let now = Instant::now();
    assert!(tried.begin(&key("old", Choice::Installed), now));
    assert!(!tried.begin(&key("old", Choice::Installed), now));
    assert!(tried.begin(&key("new", Choice::Installed), now));
    assert!(tried.begin(&key("new", Choice::Declined), now));
}

#[test]
fn a_failed_host_is_tried_again_after_a_while_and_then_left() {
    let mut tried = Tried::default();
    let key = key("box", Choice::Installed);
    let mut now = Instant::now();
    for _ in 1..TRIES {
        assert!(tried.begin(&key, now));
        // Still running: no second one starts beside it.
        assert!(!tried.begin(&key, now + RETRY));
        tried.failed(&key, now);
        assert!(!tried.begin(&key, now));
        now += RETRY;
    }
    assert!(tried.begin(&key, now));
    tried.failed(&key, now);
    assert!(!tried.begin(&key, now + RETRY * 10));
}
