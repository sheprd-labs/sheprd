use super::*;

#[test]
fn the_retired_classic_flag_is_a_plain_local_launch() {
    let options = LaunchOptions::parse(["--classic"]).unwrap();
    assert_eq!(options.mode, LaunchMode::Normal);
    assert!(matches!(options.target, ConnectTarget::Local));
}

#[test]
fn the_retired_classic_flag_keeps_the_connection_options() {
    let options = LaunchOptions::parse(["--classic", "--session", "work"]).unwrap();
    assert!(matches!(
        options.target,
        ConnectTarget::Session { ref name, development: false } if name == "work"
    ));
}

#[test]
fn new_instance_is_a_plain_local_launch() {
    let options = LaunchOptions::parse(["--new-instance"]).unwrap();
    assert_eq!(options.mode, LaunchMode::Normal);
    assert!(matches!(options.target, ConnectTarget::Local));
}
