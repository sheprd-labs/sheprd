use super::*;

#[gpui::test]
fn a_workspace_carries_its_reported_tokens(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(crate::sidebar::layout_tests::fixture_window);
    let state = view.update(cx, |view, cx| {
        let mut snapshot = crate::sidebar::layout_tests::snapshot(2);
        snapshot.workspaces[0].tokens = vec![
            ("parent".into(), "w1".into()),
            ("herdr-gpui-1".into(), "open".into()),
        ];
        view.live.snapshot = Some(Arc::new(snapshot));
        view.hosted_state(cx)
    });
    let workspaces = &state.main["workspaces"];
    assert_eq!(workspaces[0]["tokens"], json!({ "parent": "w1" }));
    assert_eq!(workspaces[1]["tokens"], json!({}));
}
