use super::*;

#[test]
fn preferences_sync_is_off_until_it_is_turned_on() -> anyhow::Result<()> {
    // The gate is strict: absent config, an empty [fleet], and an empty
    // [fleet.preferences-sync] all mean off. Only an explicit true
    // enables the feature — a misspelled key or a default value can
    // never leak the sidebar's state off the machine.
    assert!(!Config::default().fleet.preferences_sync.enabled);
    assert!(!Config::parse("")?.fleet.preferences_sync.enabled);
    assert!(!Config::parse("[fleet]\n")?.fleet.preferences_sync.enabled);
    assert!(
        !Config::parse("[fleet.preferences-sync]\n")?
            .fleet
            .preferences_sync
            .enabled
    );
    assert!(
        !Config::parse("[fleet.preferences-sync]\nenabled = false\n")?
            .fleet
            .preferences_sync
            .enabled
    );
    assert!(
        Config::parse("[fleet.preferences-sync]\nenabled = true\n")?
            .fleet
            .preferences_sync
            .enabled
    );
    Ok(())
}
