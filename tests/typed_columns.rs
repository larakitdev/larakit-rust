#[path = "../tests/testapp/app.rs"]
#[allow(dead_code)]
mod app;

use app::Post;
use larakit::{
    IconColumn, ImageColumn, Panel, Resource, TextColumn, badge, boolean, image, list, text,
};
use laravel::testing::prelude::*;
use serde_json::Value;

/// The test database. Everything in it is deleted.
fn database() -> String {
    std::env::var("LARAKIT_TEST_DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".into())
}

/// Posts with columns made from closures, the way the typed ones should come out. "Remind at"
/// is the label a typed column makes of `remind_at`.
fn plain() -> Resource<Post> {
    Resource::new("plain", "Plain", || Post::query().with(Post::user)).columns([
        text("title", "Title", |p: &Post| p.title.clone())
            .sortable(Post::title)
            .searchable(Post::title),
        badge("status", "Status", |p: &Post| p.status.clone())
            .sortable(Post::status)
            .colors([("draft", "warning"), ("published", "success")]),
        boolean("featured", "Featured", |p: &Post| p.featured),
        text("priority", "Priority", |p: &Post| p.priority).sortable(Post::priority),
        text("created_at", "Created", |p: &Post| p.created_at.to_string()).date_time(),
        text("remind_at", "Remind at", |p: &Post| {
            p.remind_at.map(|t| t.to_string())
        }),
        image("cover", "Cover", |p: &Post| p.cover.clone()),
        text("author", "Author", |p: &Post| p.user.name.clone()),
    ])
}

/// The same posts with typed columns.
fn typed() -> Resource<Post> {
    Resource::new("typed", "Typed", || Post::query().with(Post::user)).columns([
        TextColumn::make(Post::title).sortable().searchable(),
        TextColumn::make(Post::status)
            .badge()
            .sortable()
            .colors([("draft", "warning"), ("published", "success")]),
        IconColumn::make(Post::featured),
        TextColumn::make(Post::priority).sortable(),
        TextColumn::make(Post::created_at)
            .label("Created")
            .date_time(),
        TextColumn::make(Post::remind_at),
        ImageColumn::make(Post::cover),
        TextColumn::computed("author", |p: &Post| p.user.name.clone()),
    ])
}

mod nullable {
    use laravel::model::model;

    /// The posts, with a title that may be null.
    #[model(table = "posts")]
    pub struct NullablePost {
        pub id: i64,
        pub title: Option<String>,
    }
}

use nullable::NullablePost;

/// The posts searched by a title that may be null.
fn nullable() -> Resource<NullablePost> {
    Resource::new("nullable", "Nullable", NullablePost::query)
        .columns([TextColumn::make(NullablePost::title).searchable()])
}

fn panel() -> Panel {
    Panel::new("Larakit", "/admin", |_| true)
        .screen(plain())
        .screen(typed())
        .screen(nullable())
}

fn create() -> Application {
    app::configure_with(panel())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

fn columns_of(panel: &Value, screen: &str) -> Value {
    panel["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == screen)
        .unwrap_or_else(|| panel_without(screen))["columns"]
        .clone()
}

fn panel_without(screen: &str) -> ! {
    panic!("the panel has no screen {screen}")
}

fn cells_of(rows: &Value) -> Vec<Value> {
    rows["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["cells"].clone())
        .collect()
}

#[laravel::test(app = create)]
async fn typed_columns_define_like_plain_ones(app: Application) {
    let panel = app.get("/admin/api/panel").await.json();
    assert_eq!(columns_of(&panel, "typed"), columns_of(&panel, "plain"));
}

#[laravel::test(app = create)]
async fn typed_columns_show_sort_and_search_like_plain_ones(app: Application) {
    for query in [
        "sort=title",
        "sort=-priority",
        "sort=status",
        "search=post%201",
    ] {
        let plain = app.get(format!("/admin/api/plain?{query}")).await.json();
        let typed = app.get(format!("/admin/api/typed?{query}")).await.json();
        assert!(!cells_of(&plain).is_empty(), "{query} finds posts");
        assert_eq!(cells_of(&typed), cells_of(&plain), "{query}");
        assert_eq!(typed["total"], plain["total"], "{query}");
    }
}

#[laravel::test(app = create)]
async fn a_text_column_that_may_be_null_searches_like_one_that_may_not(app: Application) {
    let plain = app.get("/admin/api/plain?search=post%201").await.json();
    let nullable = app.get("/admin/api/nullable?search=post%201").await.json();
    assert_ne!(plain["total"], 0);
    assert_eq!(nullable["total"], plain["total"]);
}

#[test]
fn searching_a_column_that_is_not_text_stops_the_panel() {
    let panel = Panel::new("Larakit", "/admin", |_| true).screen(
        Resource::new("posts", "Posts", Post::query)
            .columns([TextColumn::make(Post::priority).searchable()]),
    );
    let problem = panel.check().unwrap_err();
    assert!(
        problem.contains("column priority: only a column that holds text can be searched"),
        "{problem}"
    );
}

#[test]
fn sorting_a_computed_column_stops_the_panel() {
    let panel = Panel::new("Larakit", "/admin", |_| true).screen(
        Resource::new("posts", "Posts", Post::query).columns([TextColumn::computed(
            "shout",
            |p: &Post| p.title.to_uppercase(),
        )
        .sortable()]),
    );
    let problem = panel.check().unwrap_err();
    assert!(
        problem.contains("column shout: a computed column sorts with sortable_by"),
        "{problem}"
    );
}

#[test]
fn a_badge_on_an_icon_column_stops_the_panel() {
    let panel = Panel::new("Larakit", "/admin", |_| true).screen(
        Resource::new("posts", "Posts", Post::query)
            .columns([IconColumn::make(Post::featured).badge()]),
    );
    let problem = panel.check().unwrap_err();
    assert!(
        problem.contains("column featured: only a text column is shown as a badge"),
        "{problem}"
    );
}

/// A panel whose made labels have Turkish texts: in code, and in tests/testapp/lang/tr.json,
/// which says `labels.category`. The status column's label is written, so `labels.status` is
/// not used.
fn translated() -> Application {
    let screen = Resource::new("posts", "Posts", || Post::query().with(Post::user))
        .columns([
            TextColumn::make(Post::title),
            TextColumn::computed("user.name", |p: &Post| p.user.name.clone()),
            TextColumn::make(Post::category),
            TextColumn::make(Post::status).label("State"),
            TextColumn::make(Post::note),
        ])
        .exportable();
    let panel = Panel::new("Larakit", "/admin", |_| true)
        .screen(screen)
        .widget(list(
            "made",
            "Made",
            5,
            || Post::query().with(Post::user),
            [
                TextColumn::make(Post::title),
                TextColumn::computed("user.name", |p: &Post| p.user.name.clone()),
                TextColumn::make(Post::note).label("Remark"),
            ],
        ))
        .locale_by(|r| {
            r.headers()
                .get("x-lang")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_string()
        })
        .translations(
            "tr",
            [
                ("labels.title", "Başlık"),
                ("labels.user.name", "Yazar"),
                ("labels.status", "Durum"),
            ],
        )
        .lang_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/testapp/lang"));
    app::configure_with(panel)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

fn labels(columns: &Value) -> Vec<String> {
    columns
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["label"].as_str().unwrap().to_owned())
        .collect()
}

#[laravel::test(app = translated)]
async fn made_labels_are_said_in_the_visitors_language(app: Application) {
    let tr = app
        .get("/admin/api/panel")
        .header("x-lang", "tr")
        .await
        .json();
    assert_eq!(
        labels(&columns_of(&tr, "posts")),
        ["Başlık", "Yazar", "Kategori", "State", "Note"]
    );
    let en = app
        .get("/admin/api/panel")
        .header("x-lang", "en")
        .await
        .json();
    assert_eq!(
        labels(&columns_of(&en, "posts")),
        ["Title", "User name", "Category", "State", "Note"]
    );
    let list = app
        .get("/admin/api/dashboard/made")
        .header("x-lang", "tr")
        .await
        .json();
    assert_eq!(labels(&list["columns"]), ["Başlık", "Yazar", "Remark"]);
    let csv = app
        .get("/admin/api/posts/export?ids=1")
        .header("x-lang", "tr")
        .await
        .text();
    let head = csv
        .trim_start_matches('\u{FEFF}')
        .lines()
        .next()
        .unwrap_or("");
    assert_eq!(head, "Başlık,Yazar,Kategori,State,Note");
}
