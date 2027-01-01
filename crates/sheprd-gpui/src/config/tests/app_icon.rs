use super::*;

#[test]
fn app_icon_expands_the_home_folder() -> anyhow::Result<()> {
    let config = Config::parse("app_icon = \"~/icons/sheprd.png\"")?;
    assert_eq!(config.app_icon, Some(home()?.join("icons/sheprd.png")));
    assert!(config.unknown_keys.is_empty());
    Ok(())
}
