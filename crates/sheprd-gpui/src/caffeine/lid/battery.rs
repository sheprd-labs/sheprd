//! The battery, as `pmset -g batt` reports it.

/// Below this share of charge a Mac on battery sleeps with its lid closed.
const LOW_PERCENT: u8 = 20;

/// Reads `pmset -g batt`: on battery with less than the low share left. A
/// Mac on its charger, or one whose charge cannot be read, is not low.
pub(super) fn low(report: &str) -> bool {
    let percent = report.split('%').next().and_then(|before| {
        let digits = before
            .rsplit(|character: char| !character.is_ascii_digit())
            .next()?;
        digits.parse::<u8>().ok()
    });
    report.contains("'Battery Power'") && percent.is_some_and(|percent| percent < LOW_PERCENT)
}
