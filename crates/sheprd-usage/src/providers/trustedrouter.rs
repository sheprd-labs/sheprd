//! TrustedRouter key limits, spend, and credits, read with an API key: the
//! `api_key` setting (or `TRUSTEDROUTER_API_KEY` here), else
//! `TRUSTEDROUTER_API_KEY` on the probed host. A key may be capped per UTC
//! day, week, and month besides its total limit, and each cap it has is a
//! window. With a management key the account's prepaid credits are the
//! balance; other keys may not read them, so they are not asked for.

use crate::text::Text;
use crate::{
    Result,
    {
        model::{Account, Balance, Kind, Provider, Report, Section, Unit, Window},
        probe::{Probe, Request, Secret},
        service::{Meta, Service, Setting, Timestamp, json},
        values::usd,
    },
};
use serde::Deserialize;

const KEY: &str = "https://api.trustedrouter.com/v1/key";
/// The account's credits are served by the website's host only.
const CREDITS: &str = "https://trustedrouter.com/v1/credits";

pub(crate) struct Trustedrouter;

static META: Meta = Meta::new("trustedrouter", "TrustedRouter")
    .dashboard("https://trustedrouter.com/console/activity")
    .status_page("https://status.trustedrouter.com")
    .settings(&[Setting::new(
        "api_key",
        &["TRUSTEDROUTER_API_KEY"],
        "usage-trustedrouter-setting-api-key",
    )]);

impl Service for Trustedrouter {
    fn meta(&self) -> &'static Meta {
        &META
    }

    fn fetch(&self, probe: &mut Probe) -> Option<Result<Report>> {
        let key = probe
            .setting("api_key")
            .or_else(|| probe.env("TRUSTEDROUTER_API_KEY"))?;
        Some(fetch(probe, &key))
    }
}

fn fetch(probe: &mut Probe, key: &Secret) -> Result<Report> {
    let request = |url: &str| {
        Request::get(url)
            .bearer(key)
            .header("Accept", "application/json")
            .header("X-Title", "Sheprd")
    };
    let data = parse_key(&probe.body(request(KEY))?)?;
    // The key's own answer is worth showing even when the credits fail.
    let credits = if data.management == Some(true) {
        probe.body(request(CREDITS)).ok()
    } else {
        None
    };
    Ok(report(&data, credits.as_deref()))
}

/// Builds the report from the key's answer and, when it arrived and parses,
/// the account's credits.
fn report(key: &KeyData, credits: Option<&str>) -> Report {
    let balance = credits
        .and_then(|body| json::<Envelope<Credits>>(body).ok())
        .map(|Envelope { data }| {
            // Running requests hold a part of the credits, which `available`
            // leaves out.
            let left = data
                .available
                .unwrap_or(data.total_credits - data.total_usage);
            Balance::new(
                Text::message("usage-trustedrouter-credits"),
                left.max(0.),
                Unit::Currency("USD".into()),
            )
            .out_of(data.total_credits)
        });
    Report::new(
        Provider(&Trustedrouter),
        Account {
            email: None,
            plan: None,
        },
        key.windows(),
    )
    .with_balances(balance)
    .with_sections([key.facts()])
}

fn parse_key(body: &str) -> Result<KeyData> {
    Ok(json::<Envelope<KeyData>>(body)?.data)
}

#[derive(Deserialize)]
struct Envelope<T> {
    data: T,
}

#[derive(Deserialize)]
struct Credits {
    total_credits: f64,
    total_usage: f64,
    available: Option<f64>,
}

#[derive(Deserialize)]
struct KeyData {
    limit: Option<f64>,
    limit_remaining: Option<f64>,
    limit_daily: Option<f64>,
    limit_daily_remaining: Option<f64>,
    limit_daily_resets_at: Option<Timestamp>,
    limit_weekly: Option<f64>,
    limit_weekly_remaining: Option<f64>,
    limit_weekly_resets_at: Option<Timestamp>,
    limit_monthly: Option<f64>,
    limit_monthly_remaining: Option<f64>,
    limit_monthly_resets_at: Option<Timestamp>,
    usage: Option<f64>,
    usage_daily: Option<f64>,
    usage_weekly: Option<f64>,
    usage_monthly: Option<f64>,
    management: Option<bool>,
}

impl KeyData {
    fn windows(&self) -> Vec<Window> {
        [
            window(
                Kind::Daily,
                self.limit_daily,
                self.limit_daily_remaining,
                self.usage_daily,
                self.limit_daily_resets_at.as_ref(),
            ),
            window(
                Kind::Weekly,
                self.limit_weekly,
                self.limit_weekly_remaining,
                self.usage_weekly,
                self.limit_weekly_resets_at.as_ref(),
            ),
            window(
                Kind::Monthly,
                self.limit_monthly,
                self.limit_monthly_remaining,
                self.usage_monthly,
                self.limit_monthly_resets_at.as_ref(),
            ),
            window(
                Kind::Named(Text::message("usage-trustedrouter-api-key-limit")),
                self.limit,
                self.limit_remaining,
                self.usage,
                None,
            ),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn facts(&self) -> Section {
        let money = |amount: f64| Text::service(usd(amount));
        let mut facts = vec![(
            Text::message("usage-trustedrouter-total-limit"),
            match capped(self.limit) {
                Some(limit) => money(limit),
                None => Text::message("usage-trustedrouter-no-limit"),
            },
        )];
        for (label, value) in [
            ("usage-trustedrouter-key-used", self.usage),
            ("usage-trustedrouter-today", self.usage_daily),
            ("usage-trustedrouter-this-week", self.usage_weekly),
            ("usage-trustedrouter-this-month", self.usage_monthly),
        ] {
            if let Some(value) = value {
                facts.push((Text::message(label), money(value)));
            }
        }
        Section::Facts {
            title: Text::message("usage-trustedrouter-api-key"),
            facts,
        }
    }
}

fn capped(limit: Option<f64>) -> Option<f64> {
    limit.filter(|limit| *limit > 0.)
}

/// One cap of the key. The reported remainder comes first, because it also
/// leaves out what running requests hold, then the spend counted so far.
fn window(
    kind: Kind,
    limit: Option<f64>,
    remaining: Option<f64>,
    spent: Option<f64>,
    resets_at: Option<&Timestamp>,
) -> Option<Window> {
    let limit = capped(limit)?;
    let spent = remaining.map(|left| limit - left).or(spent)?;
    let length = kind.length();
    Some(Window::new(
        kind,
        spent / limit * 100.,
        resets_at.and_then(Timestamp::time),
        length,
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn read(key: &str, credits: Option<&str>) -> Report {
        report(&parse_key(key).unwrap(), credits)
    }

    #[test]
    fn each_cap_of_the_key_is_a_window() {
        let report = read(
            r#"{"data":{"limit":200,"limit_remaining":148,"usage":50,
                "usage_daily":3,"usage_weekly":12,"usage_monthly":40,
                "limit_daily":10,"limit_daily_remaining":7,
                "limit_daily_resets_at":"2026-12-29T00:00:00Z",
                "limit_weekly":30,"limit_weekly_remaining":null,
                "limit_monthly":null,"management":false}}"#,
            None,
        );
        assert_eq!(report.provider.id(), "trustedrouter");
        let windows: Vec<_> = report
            .windows
            .iter()
            .map(|window| (window.kind.clone(), window.percent()))
            .collect();
        assert_eq!(
            windows,
            [
                (Kind::Daily, 30),
                // No remainder is reported, so the week's spend counts.
                (Kind::Weekly, 40),
                // Two dollars are held by running requests: 52 of 200.
                (
                    Kind::Named(Text::message("usage-trustedrouter-api-key-limit")),
                    26
                ),
            ]
        );
        assert_eq!(
            report.windows[0].resets_at,
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_798_502_400))
        );
        assert_eq!(report.windows[1].resets_at, None);
        assert!(report.balances.is_empty());
        let Section::Facts { facts, .. } = &report.sections[0] else {
            panic!("expected facts");
        };
        assert_eq!(
            facts,
            &[
                (
                    Text::message("usage-trustedrouter-total-limit"),
                    Text::service("$200.00")
                ),
                (
                    Text::message("usage-trustedrouter-key-used"),
                    Text::service("$50.00")
                ),
                (
                    Text::message("usage-trustedrouter-today"),
                    Text::service("$3.00")
                ),
                (
                    Text::message("usage-trustedrouter-this-week"),
                    Text::service("$12.00")
                ),
                (
                    Text::message("usage-trustedrouter-this-month"),
                    Text::service("$40.00")
                ),
            ]
        );
    }

    #[test]
    fn an_uncapped_key_has_no_window() {
        let report = read(r#"{"data":{"limit":null,"usage":3.5}}"#, None);
        assert!(report.windows.is_empty());
        let Section::Facts { facts, .. } = &report.sections[0] else {
            panic!("expected facts");
        };
        assert_eq!(
            facts[0],
            (
                Text::message("usage-trustedrouter-total-limit"),
                Text::message("usage-trustedrouter-no-limit")
            )
        );
    }

    #[test]
    fn credits_held_by_running_requests_are_not_left() {
        let key = r#"{"data":{"management":true}}"#;
        let held = read(
            key,
            Some(r#"{"data":{"total_credits":100,"total_usage":60,"reserved":10,"available":30}}"#),
        );
        assert_eq!(held.balances[0].text(), "$30.00 of $100.00");
        let plain = read(
            key,
            Some(r#"{"data":{"total_credits":100,"total_usage":60}}"#),
        );
        assert_eq!(plain.balances[0].amount, 40.);
        assert!(read(key, Some("{}")).balances.is_empty());
    }

    #[test]
    fn a_body_without_data_is_an_error() {
        assert!(parse_key("{}").is_err());
        assert!(parse_key("<html>").is_err());
    }
}
