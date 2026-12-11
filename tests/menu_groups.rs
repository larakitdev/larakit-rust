//! The order of the menu's groups, the same as go/menu_groups_test.go.
#[path = "../tests/testapp/app.rs"]
#[allow(dead_code)]
mod app;

use larakit::{Page, Panel};
use laravel::inertia;
use laravel::testing::prelude::*;

struct Pages;

impl inertia::Middleware for Pages {}

fn database() -> String {
    std::env::var("LARAKIT_TEST_DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".into())
}

fn create_with(panel: Panel) -> Application {
    app::configure_with(panel)
        .with_middleware(|middleware, _| {
            middleware.web(|web| {
                web.append(inertia::middleware(Pages));
            });
        })
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

/// The test panel with a page in the group "Setup", which comes after the screens in code.
fn with_setup() -> Panel {
    app::panel(|_| true).page(Page::new("setup", "Setup").group("Setup"))
}

fn ordered() -> Application {
    create_with(with_setup().menu_groups(["Setup", "Content"]))
}

fn unordered() -> Application {
    create_with(with_setup())
}

/// The group of each entry of the menu on the panel's first page, in order.
async fn menu_groups_of(app: &Application) -> Vec<String> {
    let page = app.get("/admin").header("x-inertia", "true").await.json();
    page["props"]["larakit"]["menu"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| entry["group"].as_str().unwrap_or("").to_owned())
        .collect()
}

fn rank(group: &str) -> u8 {
    match group {
        "" => 0,
        "Setup" => 1,
        _ => 2,
    }
}

#[laravel::test(app = ordered)]
async fn menu_groups_order_the_menu(app: Application) {
    let got = menu_groups_of(&app).await;
    assert!(got.contains(&"Setup".to_owned()), "{got:?}");
    // A page's group comes before a screen's, and the entries without a group stay first.
    assert!(got.is_sorted_by_key(|g| rank(g)), "{got:?}");
}

/// The server orders the menu itself, so the panel's JSON stays as the protocol defines it.
#[laravel::test(app = ordered)]
async fn menu_groups_stay_out_of_the_panels_json(app: Application) {
    let panel: serde_json::Value = app.get("/admin/api/panel").await.assert_ok().json();
    assert!(panel.get("menuGroups").is_none(), "{panel}");
}

/// Without menu_groups the server sends the menu in the order of code, as before, and the
/// browser groups it.
#[laravel::test(app = unordered)]
async fn without_menu_groups_the_menu_is_in_the_order_of_code(app: Application) {
    let got = menu_groups_of(&app).await;
    assert!(!got.is_sorted_by_key(|g| rank(g)), "{got:?}");
}

#[test]
fn menu_groups_are_checked() {
    let panel = |groups: &[&'static str]| {
        Panel::new("Admin", "/admin", |_| true)
            .page(Page::new("reports", "Reports").group("Content"))
            .menu_groups(groups.iter().copied())
    };
    for (problem, groups) in [
        ("which no screen or page has", &["Contnet"][..]),
        ("twice", &["Content", "Content"][..]),
        ("an empty heading", &[""][..]),
    ] {
        let error = panel(groups).check().unwrap_err();
        assert!(error.contains(problem), "{groups:?}: {error}");
    }
    panel(&["Content"]).check().unwrap();
}
