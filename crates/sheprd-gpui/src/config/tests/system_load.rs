use super::*;
use crate::config::system_load::Interval;
use std::time::Duration;

/// `[system_load] interval` follows bedside unless it names seconds, which
/// are kept within a second and a minute; anything else does not load.
#[test]
fn system_load_interval_is_bedside_or_seconds() -> anyhow::Result<()> {
    assert_eq!(Config::default().system_load.interval, Interval::Bedside);
    assert_eq!(Config::parse("")?.system_load.interval, Interval::Bedside);
    assert_eq!(
        Config::parse(DEFAULT_CONFIG)?.system_load.interval,
        Interval::Bedside
    );
    let interval = |value: &str| -> anyhow::Result<Interval> {
        Ok(
            Config::parse(&format!("[system_load]\ninterval = {value}"))?
                .system_load
                .interval,
        )
    };
    assert_eq!(interval("\"bedside\"")?, Interval::Bedside);
    let every = |seconds| Interval::Every(Duration::from_secs_f64(seconds));
    assert_eq!(interval("2")?, every(2.));
    assert_eq!(interval("1.5")?, every(1.5));
    assert_eq!(interval("0.1")?, every(1.), "raised to a second");
    assert_eq!(interval("-3")?, every(1.));
    assert_eq!(interval("nan")?, every(1.));
    assert_eq!(interval("3600")?, every(60.), "lowered to a minute");
    assert!(interval("\"fast\"").is_err());
    assert!(interval("true").is_err());
    Ok(())
}
