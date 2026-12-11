use super::*;

fn followed(cx: &mut gpui::TestAppContext) -> LidClosed {
    cx.update(|cx| cx.default_global::<Caffeine>().lid_followed)
}

#[gpui::test]
fn the_lid_policy_holds_only_while_the_cup_is_on(cx: &mut gpui::TestAppContext) {
    let (log, reports) = (Log::default(), Reports::default());
    cx.update(|cx| set_lid(LidClosed::Online, cx));
    assert_eq!(followed(cx), LidClosed::Sleep);

    cx.update(|cx| toggle_with(cx, holder(&log), reports.sink()));
    // A hold in flight holds nothing yet.
    assert_eq!(followed(cx), LidClosed::Sleep);
    cx.run_until_parked();
    assert_eq!(followed(cx), LidClosed::Online);

    cx.update(|cx| toggle_with(cx, holder(&log), reports.sink()));
    cx.run_until_parked();
    assert_eq!((cup_of(cx), followed(cx)), (Cup::Off, LidClosed::Sleep));
    assert!(reports.take().is_empty());
}

#[gpui::test]
fn a_cup_already_on_follows_a_new_lid_policy_at_once(cx: &mut gpui::TestAppContext) {
    let (log, reports) = (Log::default(), Reports::default());
    cx.update(|cx| toggle_with(cx, holder(&log), reports.sink()));
    cx.run_until_parked();
    assert_eq!(followed(cx), LidClosed::Sleep);
    cx.update(|cx| set_lid(LidClosed::Awake, cx));
    assert_eq!(followed(cx), LidClosed::Awake);
    cx.update(|cx| set_lid(LidClosed::Sleep, cx));
    assert_eq!(followed(cx), LidClosed::Sleep);
}

#[gpui::test]
fn a_hold_that_ends_with_its_agents_lets_the_lid_sleep(cx: &mut gpui::TestAppContext) {
    let (log, reports) = (Log::default(), Reports::default());
    cx.update(|cx| {
        set_lid(LidClosed::Awake, cx);
        observe(window(1), local(Work::Working), cx, reports.sink());
        toggle_until_agents_finish_with(cx, holder(&log), reports.sink());
    });
    cx.run_until_parked();
    assert_eq!(followed(cx), LidClosed::Awake);
    cx.update(|cx| observe(window(1), local(Work::Idle), cx, reports.sink()));
    cx.run_until_parked();
    assert_eq!((cup_of(cx), followed(cx)), (Cup::Off, LidClosed::Sleep));
}

#[gpui::test]
fn install_takes_the_lid_policy_from_the_loaded_config(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        let mut appearance = crate::app::InitialAppearance::default();
        appearance.config.status_bar.keep_awake_lid_closed = LidClosed::Online;
        cx.set_global(appearance);
        install(cx);
        assert_eq!(cx.default_global::<Caffeine>().lid, LidClosed::Online);
    });
}
