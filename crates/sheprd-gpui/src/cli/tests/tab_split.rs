use super::*;

fn split(args: &[&str]) -> Result<bool, ()> {
    let words = ["tab", "split"].iter().chain(args).copied();
    match LaunchOptions::parse(words).map_err(|_| ())?.mode {
        LaunchMode::Control(invocation) => match invocation.command {
            control::ControlCommand::Tab(control::TabCommand::Split { right }) => Ok(right),
            other => panic!("not a split: {other:?}"),
        },
        _ => panic!("control command"),
    }
}

#[test]
fn split_goes_down_unless_told_right() {
    assert_eq!(split(&[]), Ok(false));
    assert_eq!(split(&["down"]), Ok(false));
    assert_eq!(split(&["right"]), Ok(true));
    for args in [&["up"][..], &["down", "right"], &["--workspace"]] {
        assert_eq!(split(args), Err(()), "{args:?}");
    }
}
