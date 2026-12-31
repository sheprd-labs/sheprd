use super::*;

#[test]
fn a_flat_row_moves_alone_between_rows_of_one_checkout() {
    let rows = [
        workspace("first", Some(("repo", false))),
        workspace("second", Some(("repo", false))),
        workspace("other", None),
        workspace("link", Some(("repo", true))),
    ];
    let flat = WorkspaceGroups {
        flat: true,
        ..WorkspaceGroups::default()
    };
    let plan = |id| Plan::new(&rows, rows.len(), &flat, id).unwrap();
    assert_eq!(plan("other").units, [vec![0], vec![1], vec![2], vec![3]]);
    assert_eq!(
        plan("other").request(&rows, 1),
        request(&["other"], Some("second"))
    );
    assert_eq!(
        plan("link").request(&rows, 0),
        request(&["link"], Some("first"))
    );
    assert_eq!(plan("first").request(&rows, 4), request(&["first"], None));
}
