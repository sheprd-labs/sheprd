use super::*;
use crate::sidebar::activity::counts::Counts;
use std::collections::HashSet;

#[test]
fn an_uncounted_repository_adds_no_pull_requests_or_issues() {
    let busy = |native_id: &str| {
        let mut item = item(native_id, "Busy");
        item.key.source.repository = "Big-Org/Busy".into();
        item.updated_at = Some(chrono::Utc::now());
        item
    };
    let mut busy_pull = busy("pr/1");
    busy_pull.pull_request = Some(pull_request(1));
    let mut pull = item("pr/2", "Mine");
    pull.pull_request = Some(pull_request(2));
    let items = [busy_pull, busy("3"), busy("4"), pull, item("5", "Mine")];
    let count = |uncounted: &[String]| {
        let mut counts = Counts::default();
        counts.add(&mut HashSet::new(), &items, uncounted);
        counts
    };

    let all = count(&[]);
    assert_eq!(all.of(ActivityPanel::PullRequests), Some(2));
    assert_eq!(all.of(ActivityPanel::Issues), Some(3));

    // Repository names match in any case.
    let mine = count(&["big-org/busy".into()]);
    assert_eq!(mine.of(ActivityPanel::PullRequests), Some(1));
    assert_eq!(mine.of(ActivityPanel::Issues), Some(1));
    // Nor does a change there light the bubble.
    assert_eq!(mine.latest(ActivityPanel::PullRequests), None);
    assert_eq!(mine.latest(ActivityPanel::Issues), None);
}
