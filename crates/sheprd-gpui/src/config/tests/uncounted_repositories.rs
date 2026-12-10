use super::*;

#[test]
fn every_repository_counts_until_one_is_listed() -> anyhow::Result<()> {
    let listed = |text: &str| -> anyhow::Result<Vec<String>> {
        Ok(Config::parse(text)?.sidebar_style.uncounted_repositories)
    };
    assert!(listed("")?.is_empty());
    assert!(listed(DEFAULT_CONFIG)?.is_empty());
    assert!(listed("[sidebar]\nuncounted_repositories = []")?.is_empty());
    assert_eq!(
        listed("[sidebar]\nuncounted_repositories = [' big-org/busy ', '  ', 'a/b']")?,
        ["big-org/busy", "a/b"]
    );
    assert!(Config::parse("[sidebar]\nuncounted_repositories = 'a/b'").is_err());
    Ok(())
}
