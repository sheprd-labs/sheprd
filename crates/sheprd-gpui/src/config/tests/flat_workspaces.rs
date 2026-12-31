use super::*;

#[test]
fn flat_workspaces_is_off_until_turned_on() -> anyhow::Result<()> {
    assert!(!Config::default().sidebar_style.workspace_groups.flat);
    let config = Config::parse("[sidebar]\nflat_workspaces = true")?;
    assert!(config.sidebar_style.workspace_groups.flat);
    assert!(config.unknown_keys.is_empty());
    Ok(())
}
