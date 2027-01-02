use super::*;

#[test]
fn split_pane_has_a_stable_wire_form() {
    for (right, text) in [
        (false, r#"{"op":"split_pane"}"#),
        (true, r#"{"op":"split_pane","right":true}"#),
    ] {
        let op = WorkOp::SplitPane { right };
        assert_eq!(serde_json::to_string(&op).unwrap(), text);
        assert_eq!(serde_json::from_str::<WorkOp>(text).unwrap(), op);
        assert_eq!(op.wait_seconds(), SPLIT_WAIT_SECONDS);
    }
    assert_eq!(
        serde_json::to_string(&Reply::PaneSplit { pane: "t7".into() }).unwrap(),
        r#"{"kind":"pane_split","pane":"t7"}"#
    );
}
