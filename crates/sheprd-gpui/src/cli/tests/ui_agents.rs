use super::*;
use control::{ControlCommand, UiCommand};

#[test]
fn ui_agents_opens_the_list_and_takes_nothing_more() {
    let parse = |args: &[&str]| LaunchOptions::parse(args.iter().copied());
    let LaunchMode::Control(invocation) = parse(&["ui", "agents"]).unwrap().mode else {
        panic!("not a control command");
    };
    assert_eq!(invocation.command, ControlCommand::Ui(UiCommand::Agents));
    assert!(parse(&["ui", "agents", "extra"]).is_err());
}
