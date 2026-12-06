#[path = "../tests/testapp/app.rs"]
#[allow(dead_code)]
mod app;

use larakit::{
    InfolistItem, Panel, Resource, badge_entry, bool_entry, icon_entry, image_entry, nothing,
    repeatable_entry, text_entry,
};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

type Post = app::Post;

fn check(entry: InfolistItem<Post>) -> Result<(), String> {
    Panel::new("x", "/admin", |_| true)
        .screen(Resource::new("posts", "Posts", Post::query).infolist([entry]))
        .check()
}

fn title() -> larakit::Entry<Post> {
    text_entry("title", "Title", |p: &Post| p.title.clone())
}

/// The same entries are refused, and the same accepted, by go/infolist_checks_test.go.
#[test]
fn infolist_entry_checks() {
    let refused: Vec<(&str, InfolistItem<Post>)> = vec![
        (
            "format on a boolean",
            bool_entry("featured", "Featured", |p: &Post| p.featured)
                .number(0)
                .into(),
        ),
        (
            "size on an icon",
            icon_entry("status", "Status", |p: &Post| p.status.clone())
                .size(24)
                .into(),
        ),
        ("round on a text", title().round().into()),
        (
            "colors on a text",
            title().colors([("true", "success")]).into(),
        ),
        ("labels on a text", title().labels([("a", "A")]).into()),
        ("tone on a text", title().tone("primary").into()),
        (
            "bulleted on an image",
            image_entry("cover", "Cover", |p: &Post| p.cover.clone())
                .bulleted()
                .into(),
        ),
        (
            "true icon on a badge",
            badge_entry("status", "Status", |p: &Post| p.status.clone())
                .true_icon("check")
                .into(),
        ),
        (
            "no such tone",
            badge_entry("status", "Status", |p: &Post| p.status.clone())
                .tone("neon")
                .into(),
        ),
        ("no such icon color", title().icon_color("neon").into()),
        (
            "cents without money",
            text_entry("priority", "Priority", |p: &Post| p.priority)
                .number(0)
                .cents()
                .into(),
        ),
        (
            "a size over 1000",
            image_entry("cover", "Cover", |p: &Post| p.cover.clone())
                .size(1001)
                .into(),
        ),
        ("a span over 12", title().span(13).into()),
        (
            "sub-entry condition unknown",
            repeatable_entry(
                "items",
                "Items",
                [text_entry("sku", "SKU", nothing).visible_when("nope", "x")],
                |_: &Post| json!([]),
            )
            .into(),
        ),
        (
            "nested list",
            repeatable_entry(
                "items",
                "Items",
                [repeatable_entry(
                    "sub",
                    "Sub",
                    [text_entry("a", "A", nothing)],
                    nothing,
                )],
                |_: &Post| json!([]),
            )
            .into(),
        ),
    ];
    for (name, entry) in refused {
        let err = check(entry).expect_err(name);
        assert!(err.starts_with("larakit: "), "{name}: {err}");
    }

    let accepted: Vec<InfolistItem<Post>> = vec![
        bool_entry("featured", "Featured", |p: &Post| p.featured)
            .colors([("true", "success"), ("false", "danger")])
            .labels([("true", "Yes")])
            .true_icon("check")
            .false_icon("x")
            .into(),
        icon_entry("status", "Status", |p: &Post| p.status.clone())
            .colors([("draft", "warning")])
            .labels([("draft", "Draft")])
            .tone("info")
            .into(),
        badge_entry("category", "Category", |p: &Post| p.category.clone())
            .tone("primary")
            .bulleted()
            .into(),
        title()
            .bulleted()
            .icon("check")
            .icon_color("success")
            .into(),
        image_entry("cover", "Cover", |p: &Post| p.cover.clone())
            .size(64)
            .round()
            .into(),
        repeatable_entry(
            "items",
            "Items",
            [
                text_entry("sku", "SKU", nothing),
                text_entry("note", "Note", nothing).visible_when("sku", "a"),
            ],
            |_: &Post| json!([]),
        )
        .into(),
    ];
    let panel = Panel::new("x", "/admin", |_| true)
        .screen(Resource::new("posts", "Posts", Post::query).infolist(accepted));
    panel.check().unwrap();

    // A true-or-false value drawn as an icon, such as a truck for express shipping.
    let icon_for_bool: Vec<InfolistItem<Post>> = vec![
        icon_entry("featured", "Featured", |p: &Post| p.featured)
            .true_icon("star")
            .false_icon("x")
            .labels([("true", "Featured")])
            .into(),
    ];
    let panel = Panel::new("x", "/admin", |_| true)
        .screen(Resource::new("posts", "Posts", Post::query).infolist(icon_for_bool));
    panel.check().unwrap();
}

fn database() -> String {
    std::env::var("LARAKIT_TEST_DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".into())
}

fn create_app() -> Application {
    let posts = Resource::new("posts", "Posts", Post::query).infolist([
        InfolistItem::from(
            bool_entry("featured", "Featured", |p: &Post| p.featured)
                .true_icon("check")
                .false_icon("x"),
        ),
        badge_entry("status", "Status", |p: &Post| p.status.clone())
            .tone("info")
            .into(),
        repeatable_entry(
            "items",
            "Items",
            [text_entry("sku", "SKU", nothing)],
            |_: &Post| json!([]),
        )
        .into(),
    ]);
    app::configure_with(Panel::new("x", "/admin", |_| true).screen(posts))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

/// The browser reads a tone as `color`, the true and false icons as `icons`, and the entries
/// of a list as `fields`, as Go sends them.
#[laravel::test(app = create_app)]
async fn infolist_entry_json(app: Application) {
    let panel: Value = app.get("/admin/api/panel").await.assert_ok().json();
    let entries = &panel["resources"][0]["infolist"]["entries"];
    assert_eq!(
        entries[0]["look"]["icons"],
        json!({ "true": "check", "false": "x" })
    );
    assert_eq!(entries[1]["look"]["color"], "info");
    assert_eq!(entries[2]["look"]["fields"][0]["key"], "sku");
}
