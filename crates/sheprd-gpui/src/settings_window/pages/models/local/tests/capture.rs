//! Opt-in native screenshots with a disposable display and synthetic profile.
//! No helper is launched. Never run these against a user's desktop.
use super::{Section, local_fixture};
use crate::settings_window::SettingsWindow;
use crate::settings_window::pages::models::{
    Pending,
    tests::{accounts, remote},
};
use gpui::{AppContext, Bounds, WeakEntity, px, size};
use sheprd_client::providers::{AuxiliaryRole, Operation, Tuning};
use std::time::Duration;

#[test]
#[ignore = "requires an isolated Xvfb display and SHEPRD_MODELS_CAPTURE directory"]
fn isolated_models_window() {
    let Some(dir) = std::env::var_os("SHEPRD_MODELS_CAPTURE").map(std::path::PathBuf::from) else {
        return;
    };
    assert!(dir.is_absolute() && dir.is_dir());
    assert!(std::env::var_os("WAYLAND_DISPLAY").is_none());
    assert_eq!(
        std::env::var("DISPLAY").unwrap(),
        std::env::var("SHEPRD_MODELS_XVFB").unwrap()
    );
    gpui_platform::application()
        .with_assets(crate::icons::Icons)
        .run(move |cx| {
            let bounds = Bounds::centered(None, size(px(1000.), px(840.)), cx);
            let opening = cx.open_window(
                crate::aux_window::options(bounds, size(px(680.), px(560.)), "Models"),
                |_window, cx| {
                    cx.new(|cx| {
                        let mut view = SettingsWindow::new(WeakEntity::new_invalid(), cx);
                        view.section = Section::Models;
                        view
                    })
                },
            );
            cx.spawn(async move |cx| {
                let handle = opening.await.unwrap();
                for (name, theme) in [
                    ("dark", "GitHub Dark Default"),
                    ("light", "GitHub Light Default"),
                ] {
                    for tab in [
                        "models",
                        "disabled",
                        "local",
                        "connect",
                        "routes",
                        "import",
                        "auxiliary",
                        "aux-review",
                        "host",
                    ] {
                        let _host = handle
                            .update(cx, |view, window, cx| {
                                view.close_models(cx);
                                view.host = None;
                                view.theme = crate::config::Theme::builtin(theme).unwrap();
                                view.config.theme = theme.into();
                                view.refresh_control_appearance(cx);
                                if tab == "host" {
                                    let main = cx.new(|cx| {
                                        crate::sidebar::layout_tests::fixture_window(window, cx)
                                    });
                                    view.source = main.downgrade();
                                    remote::attach(view, &main, cx);
                                    return Some(main);
                                }
                                let mut snapshot = local_fixture();
                                let accounts = accounts::with_accounts();
                                snapshot.auxiliary = accounts.auxiliary;
                                snapshot.imports = accounts.imports;
                                snapshot.catalog = accounts.catalog;
                                for (i, (alias, model)) in
                                    [("Studio", "spruce-14b"), ("Development", "spruce-7b")]
                                        .into_iter()
                                        .enumerate()
                                {
                                    let p = &mut snapshot.providers[i];
                                    p.alias = alias.into();
                                    p.endpoint = format!("http://127.0.0.1:{}/v1", 8080 + i);
                                    p.models[0].id = model.into();
                                }
                                if tab != "local" {
                                    snapshot.local = None;
                                }
                                let mut preset = snapshot.catalog[0].clone();
                                preset.endpoint = snapshot.providers[0].endpoint.clone();
                                if tab == "routes" {
                                    view.models.pending = Some(Pending {
                                        question: crate::i18n::fl!("settings-models-route-consent"),
                                        operation: Operation::Tune {
                                            revision: snapshot.revision,
                                            choice: snapshot.providers[1].models[0].choice.clone(),
                                            tuning: Tuning {
                                                fallbacks: vec![
                                                    snapshot.providers[0].models[0].choice.clone(),
                                                ],
                                                ..Default::default()
                                            },
                                        },
                                    });
                                }
                                let codex = snapshot.catalog[1].clone();
                                view.update_local(&snapshot, cx);
                                view.models.accept(snapshot, cx);
                                if tab == "disabled" {
                                    view.models_unavailable(cx);
                                }
                                if tab == "connect" {
                                    view.edit_model_provider(preset, None, cx);
                                }
                                if tab == "import" {
                                    view.edit_model_provider(codex, None, cx);
                                    view.review_import(0, cx);
                                }
                                if tab == "auxiliary" {
                                    view.show_auxiliary(None, cx);
                                }
                                if tab == "aux-review" {
                                    view.review_auxiliary(
                                        AuxiliaryRole::Vision,
                                        Some("opaque-one".into()),
                                        cx,
                                    );
                                }
                                cx.notify();
                                None
                            })
                            .unwrap();
                        cx.background_executor()
                            .timer(Duration::from_millis(900))
                            .await;
                        let target = dir.join(format!("{tab}-{name}.png"));
                        cx.background_executor()
                            .spawn(async move { crate::test_capture::capture("Models", target) })
                            .await
                            .expect("capture Models window");
                    }
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
}
