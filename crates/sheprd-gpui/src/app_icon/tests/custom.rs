#![allow(clippy::unwrap_used)]

use super::super::{Custom, follow};
use gpui::TestAppContext;

#[gpui::test]
fn a_failed_icon_is_tried_again_once_its_file_exists(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let icon = folder.path().join("icon.png");
    cx.update(|cx| follow(Some(&icon), cx));
    cx.run_until_parked();
    cx.update(|cx| assert_eq!(cx.global::<Custom>().path, None));

    std::fs::write(&icon, super::PNG).unwrap();
    cx.update(|cx| follow(Some(&icon), cx));
    cx.run_until_parked();
    cx.update(|cx| assert_eq!(cx.global::<Custom>().path, Some(icon)));
}

#[gpui::test]
fn a_newer_icon_cancels_the_load_of_an_older_one(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let icon = folder.path().join("icon.png");
    std::fs::write(&icon, super::PNG).unwrap();
    cx.update(|cx| {
        // Its failure would forget the newer icon.
        follow(Some(&folder.path().join("missing.png")), cx);
        follow(Some(&icon), cx);
    });
    cx.run_until_parked();
    cx.update(|cx| assert_eq!(cx.global::<Custom>().path, Some(icon)));
}
