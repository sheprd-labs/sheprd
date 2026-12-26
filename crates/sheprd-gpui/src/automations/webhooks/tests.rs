#![allow(clippy::unwrap_used)]

use super::{Link, section::row};
use crate::{
    automations::{
        Action, Look, Machine, Opened, Read,
        tests::{section, status, wanted},
        webhooks::Delivered,
    },
    sidebar::ActivityPanel,
};
use gpui::{Modifiers, VisualTestContext};
use sheprd_automation::report::{
    DeliveryAbout, REPOSITORY_WEBHOOK, RepoConnections, RepoWebhook, RepoWebhooks, Status,
    WebhookDelivery, WebhookOwner, WebhookStatus,
};
use std::sync::Arc;

const SCRIPT: &str = "/repo/.herdr/automations/nightly.luau";

fn plain(text: &str) -> String {
    text.replace(['\u{2068}', '\u{2069}'], "")
}

fn came(outcome: &str) -> WebhookDelivery {
    WebhookDelivery {
        at: 1_000,
        event: "workflow_run".into(),
        status: 200,
        outcome: outcome.into(),
        ..WebhookDelivery::default()
    }
}

/// A host whose nightly script has a webhook on `o/live`, which also has one
/// of its own.
fn connected() -> Status {
    let deliveries = vec![
        WebhookDelivery {
            run: Some(128),
            about: DeliveryAbout {
                action: "failure".into(),
                branch: "main".into(),
                ..DeliveryAbout::default()
            },
            ..came("fired")
        },
        came("unsigned"),
    ];
    Status {
        receiving: true,
        webhooks: vec![
            WebhookStatus {
                script: Some(SCRIPT.into()),
                trigger: "main-ci".into(),
                repo: Some("O/live".into()),
                last_delivery: Some(1_000),
                deliveries,
                ..WebhookStatus::default()
            },
            WebhookStatus {
                repo: Some("o/live".into()),
                last_delivery: Some(900),
                ..WebhookStatus::default()
            },
        ],
        ..status()
    }
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("no {selector}"));
    cx.simulate_click(bounds.center(), Modifiers::default());
    section::draw(cx);
}

#[test]
fn each_delivery_says_what_it_did() {
    let says = |delivery: &WebhookDelivery| {
        let said = Delivered::of(delivery);
        (plain(&said.text), said.look)
    };
    let started = WebhookDelivery {
        run: Some(212),
        ..came("fired")
    };
    assert_eq!(says(&started), ("Started run #212".into(), Look::Ok));
    let late = WebhookDelivery {
        late: true,
        ..started
    };
    assert_eq!(
        says(&late),
        ("Started run #212, late".into(), Look::Waiting)
    );
    let missed = |path: &str, found: Option<&str>| WebhookDelivery {
        about: DeliveryAbout {
            missed: Some(path.into()),
            found: found.map(str::to_owned),
            ..DeliveryAbout::default()
        },
        ..came("filtered")
    };
    for (delivery, text) in [
        (
            missed("body.workflow_run.head_branch", Some("fix/tabs")),
            "Skipped: branch is fix/tabs",
        ),
        (
            missed("body.workflow_run.conclusion", Some("success")),
            "Skipped: conclusion is success",
        ),
        (
            missed("body.sender.login", None),
            "Skipped: login does not match",
        ),
        (missed("fork", None), "Skipped: from a fork"),
    ] {
        assert_eq!(says(&delivery), (text.to_owned(), Look::Paused));
    }
    assert_eq!(says(&came("unsigned")).1, Look::Failed);
    // An outcome a newer daemon names still says what was answered.
    assert_eq!(says(&came("teleported")).0, "Answered 200");
}

#[test]
fn a_row_says_whose_a_webhook_is_and_only_ours_can_go() {
    let hook = |owner| RepoWebhook {
        owner,
        active: true,
        host: "hooks.slack.com".into(),
        ..RepoWebhook::default()
    };
    let here = RepoWebhook {
        trigger: Some(REPOSITORY_WEBHOOK.into()),
        ..hook(WebhookOwner::ThisComputer)
    };
    let shown = row(&here, "framework", 0);
    assert_eq!(
        (shown.name.as_str(), shown.line.as_str(), shown.ours),
        ("framework", "Refreshes pull requests", true)
    );
    let old = RepoWebhook {
        out_of_date: true,
        ..here
    };
    assert_eq!(row(&old, "framework", 0).look, Look::Waiting);
    let other = row(&hook(WebhookOwner::Other), "framework", 0);
    assert_eq!(
        (other.name.as_str(), other.ours),
        ("hooks.slack.com", false)
    );
    let off = RepoWebhook {
        active: false,
        ..hook(WebhookOwner::Unknown)
    };
    assert_eq!(row(&off, "framework", 0).line, "Turned off on GitHub");
}

#[gpui::test]
fn the_section_shows_each_repository_and_asks_before_removing(cx: &mut gpui::TestAppContext) {
    let (view, cx) = section::window(cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.automations.install_for_test(
                wanted(Machine::Local, "This computer"),
                Read::Ready(Arc::new(connected())),
            );
            let webhooks = &mut view.automations.webhooks;
            let read = webhooks.hosts.entry(Machine::Local).or_default();
            read.at = Some(std::time::Instant::now());
            read.found = Some(Ok(Arc::new(RepoConnections {
                repositories: Vec::new(),
                not_connected: vec!["o/polled".into()],
            })));
            let list = RepoWebhooks {
                repo: "o/live".into(),
                hooks: vec![
                    RepoWebhook {
                        id: 77,
                        owner: WebhookOwner::ThisComputer,
                        trigger: Some("main-ci".into()),
                        active: true,
                        ..RepoWebhook::default()
                    },
                    RepoWebhook {
                        id: 78,
                        owner: WebhookOwner::Other,
                        active: true,
                        ..RepoWebhook::default()
                    },
                ],
                fleet_known: true,
                ..RepoWebhooks::default()
            };
            webhooks.lists.insert(
                "o/live".into(),
                super::Listing {
                    machine: Machine::Local,
                    found: Some(Ok(Arc::new(list))),
                    asked: None,
                },
            );
            let shown = |view: &crate::SheprdWindow| {
                view.automations
                    .webhooks
                    .repositories(&view.automations.hosts, view.receives_webhooks())
                    .into_iter()
                    .map(|one| (one.slug, one.link))
                    .collect::<Vec<_>>()
            };
            // Turned off here: what came before does not make it live.
            assert_eq!(shown(view)[0].1, Link::Stopped);
            assert_eq!(view.repository_link("o/live"), Some(Link::Stopped));
            view.config.remote.webhooks = true;
            assert_eq!(view.repository_link("o/live"), Some(Link::Live(900)));
            assert_eq!(
                shown(view),
                [
                    ("o/live".to_owned(), Link::Live(900)),
                    ("o/polled".to_owned(), Link::Polled)
                ]
            );
            // On, but nothing reaches it, as while its relay is away.
            let away = Status {
                receiving: false,
                ..connected()
            };
            view.automations.install_for_test(
                wanted(Machine::Local, "This computer"),
                Read::Ready(Arc::new(away)),
            );
            assert_eq!(shown(view)[0].1, Link::Stopped);
            view.config.remote.webhooks = false;
            view.show_activity_panel(ActivityPanel::Webhooks, window, cx);
        });
    });
    section::draw(cx);
    for selector in [
        "activity-webhooks",
        "webhooks-section",
        "automations-webhooks",
        "automations-repository-0",
        "automations-repository-1",
        "automations-webhook-0-1",
        "automations-webhook-connect-1",
        "automations-webhook-remove-0-0",
        // Nothing reaches this computer yet, and the section says so.
        "automations-webhooks-off",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "no {selector}");
    }
    assert!(cx.debug_bounds("automations-webhook-connect-0").is_none());
    assert!(
        cx.debug_bounds("automations-webhook-remove-0-1").is_none(),
        "a webhook that is not Sheprd's offers no Remove"
    );

    // One click only asks.
    click(cx, "automations-webhook-remove-0-0");
    let action = Action::HookRemove {
        repo: "o/live".into(),
        id: 77,
    };
    view.read_with(cx, |view, _| {
        assert_eq!(
            view.automations.webhooks.asking,
            Some((Machine::Local, action.clone()))
        );
        assert!(view.automations.hosts[0].busy.is_none());
    });
    assert_eq!(
        action.args(),
        [
            "hooks", "github", "remove", "--repo", "o/live", "77", "--yes"
        ]
    );
}

#[gpui::test]
fn a_scripts_page_shows_its_webhook_and_opens_the_run(cx: &mut gpui::TestAppContext) {
    let (view, cx) = section::window(cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.automations.install_for_test(
                wanted(Machine::Local, "This computer"),
                Read::Ready(Arc::new(connected())),
            );
            view.automations.list_hidden = true;
            view.show_activity_panel(ActivityPanel::Automations, window, cx);
            view.open_automation(
                Opened::Script {
                    machine: Machine::Local,
                    path: SCRIPT.into(),
                },
                cx,
            );
        });
    });
    section::draw(cx);
    for selector in [
        "automations-webhook-card-0",
        "automations-webhook-copy-url-0",
        "automations-webhook-copy-secret-0",
        "automations-webhook-rotate-0",
        "automations-webhook-remove-0",
        "automations-delivery-0-1",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "no {selector}");
    }
    // It is connected only while deliveries reach this computer.
    assert!(
        cx.debug_bounds("automations-webhook-state-0-Waiting")
            .is_some()
    );
    view.update(cx, |view, _| view.config.remote.webhooks = true);
    section::draw(cx);
    assert!(cx.debug_bounds("automations-webhook-state-0-Ok").is_some());
    // The repository's own webhook is the Webhooks section's, not this script's.
    assert!(cx.debug_bounds("automations-webhook-card-1").is_none());
    assert!(cx.debug_bounds("automations-delivery-details").is_none());
    click(cx, "automations-delivery-0-0");
    assert!(cx.debug_bounds("automations-delivery-details").is_some());
    view.read_with(cx, |view, _| {
        assert!(view.automations.webhooks.open_delivery.is_some());
    });
    click(cx, "automations-delivery-0-0");
    assert!(cx.debug_bounds("automations-delivery-details").is_none());
}

/// A host with `o/r`, connected when its webhook last delivered `at`.
fn has(at: Option<i64>) -> Status {
    Status {
        receiving: true,
        webhooks: vec![WebhookStatus {
            // A script's own webhook leaves its pull requests on the timer.
            script: at.is_none().then(|| SCRIPT.into()),
            repo: Some("o/r".into()),
            last_delivery: at,
            ..WebhookStatus::default()
        }],
        ..status()
    }
}

#[gpui::test]
fn another_computers_webhook_does_not_hide_connect_here(cx: &mut gpui::TestAppContext) {
    let (view, cx) = section::window(cx);
    let studio = Machine::Ssh("studio".into());
    let shown = |view: &crate::SheprdWindow| {
        view.automations
            .webhooks
            .repositories(&view.automations.hosts, true)
            .into_iter()
            .map(|one| (one.machine, one.link))
            .collect::<Vec<_>>()
    };
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let automations = &mut view.automations;
            let live = Read::Ready(Arc::new(has(Some(900))));
            automations.install_for_test(wanted(studio.clone(), "studio"), live);
            assert_eq!(shown(view), [(studio, Link::Live(900))]);
            view.automations.install_for_test(
                wanted(Machine::Local, "This computer"),
                Read::Ready(Arc::new(has(None))),
            );
            assert_eq!(shown(view), [(Machine::Local, Link::Polled)]);
            // The same whichever host is listed first.
            view.automations.hosts.reverse();
            assert_eq!(shown(view), [(Machine::Local, Link::Polled)]);
            view.show_activity_panel(ActivityPanel::Webhooks, window, cx);
        });
    });
    section::draw(cx);
    assert!(cx.debug_bounds("automations-webhook-connect-0").is_some());
}

#[gpui::test]
fn every_repository_gets_its_turn_and_none_once_the_section_is_left(cx: &mut gpui::TestAppContext) {
    let (view, cx) = section::window(cx);
    let slugs: std::collections::BTreeSet<_> = (0..super::MAX_REPOSITORIES + 5)
        .map(|n| format!("o/r{n:03}"))
        .collect();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.show_activity_panel(ActivityPanel::Webhooks, window, cx);
            let claim = |view: &mut crate::SheprdWindow| {
                view.automations
                    .webhooks
                    .claim(&Machine::Local, slugs.clone())
            };
            let first = claim(view);
            assert_eq!(first.len(), super::MAX_REPOSITORIES);
            for slug in &first {
                assert!(view.ask_webhooks_of(slug, &Machine::Local));
            }
            let second = claim(view);
            for slug in slugs.iter().filter(|slug| !first.contains(slug)) {
                assert!(second[..5].contains(slug), "{slug} waits for ever");
            }
            view.show_activity_panel(ActivityPanel::Workspaces, window, cx);
            assert!(!view.ask_webhooks_of(&second[0], &Machine::Local));
        });
    });
}
