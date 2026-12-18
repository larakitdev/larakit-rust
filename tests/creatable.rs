//! A resource that edits but never creates, the same as go/creatable_test.go.
#[allow(dead_code)]
#[path = "../tests/testapp/app.rs"]
mod app;

use larakit::{ImportColumn, Panel, ResourcePage, text};
use laravel::inertia;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

struct Pages;

impl inertia::Middleware for Pages {}

fn database() -> String {
    std::env::var("LARAKIT_TEST_DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".into())
}

const ACCEPT: &str = "text/html, application/xhtml+xml";

/// The panel whose posts are edited but never created, also as the posts of a user.
fn panel() -> Panel {
    let related = larakit::has_many::<app::User, app::Post, _>(
        "posts",
        "Posts",
        "user_id",
        app::posts().creatable(false),
        |_, _| {},
    );
    let users = larakit::Resource::new("users", "Users", app::User::query)
        .columns([text("name", "Name", |u: &app::User| u.name.clone())])
        .relations([related]);
    Panel::new("Larakit", "/admin", |_| true)
        .plugin(app::stars())
        .screen(app::posts().creatable(false))
        .screen(users)
}

fn not_creatable() -> Application {
    app::configure_with(panel())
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

/// A repeater's row select asks the relation manager's own address, and a field that is no row field is not found.
#[laravel::test(app = not_creatable)]
async fn a_relation_manager_answers_a_row_select(app: Application) {
    let base = "/admin/api/users/1/relations/posts/options/credits";
    let found: Value = app.get(format!("{base}/user_id?search=lin")).await.json();
    assert_eq!(found["options"][0]["label"], "Linus");
    assert_eq!(app.get(format!("{base}/nope")).await.status().as_u16(), 404);
}

/// `creatable(false)`: no New button, the create addresses are not found, and editing still works.
#[laravel::test(app = not_creatable)]
async fn a_resource_that_is_not_creatable_only_edits(app: Application) {
    let status = |r: laravel::testing::TestResponse| r.status().as_u16();
    let panel: Value = app.get("/admin/api/panel").await.json();
    assert_eq!(panel["resources"][0]["name"], "posts");
    assert_eq!(panel["resources"][0]["canCreate"], false);
    assert_eq!(panel["resources"][1]["relations"][0]["canCreate"], false);
    let post = json!({ "title": "x", "status": "draft" });
    assert_eq!(
        status(app.post("/admin/api/posts").json(post.clone()).await),
        404
    );
    assert_eq!(
        status(
            app.post("/admin/api/users/1/relations/posts")
                .json(post.clone())
                .await
        ),
        404
    );
    let page = app
        .get("/admin/posts/create")
        .header("x-inertia", "true")
        .header("accept", ACCEPT)
        .await;
    assert_eq!(status(page), 404);
    let sent = app
        .post("/admin/posts")
        .header("x-inertia", "true")
        .header("accept", ACCEPT)
        .json(post)
        .await;
    assert_eq!(status(sent), 404);
    app.get("/admin/posts/2/edit")
        .header("x-inertia", "true")
        .await
        .assert_inertia()
        .equals("modal.mode", "edit");

    let record: Value = app.get("/admin/api/posts/2").await.json();
    let changed = app
        .put("/admin/api/posts/2")
        .header("x-larakit-version", record["version"].as_str().unwrap())
        .json(json!({ "title": "Edited", "status": "draft" }))
        .await;
    assert_eq!(status(changed), 200);
    let record: Value = app.get("/admin/api/posts/2").await.json();
    assert_eq!(record["values"]["title"], "Edited");
}

#[test]
fn a_resource_that_is_not_creatable_has_no_create_permission() {
    let names: Vec<String> = panel().permissions().into_iter().map(|p| p.name).collect();
    assert!(!names.iter().any(|n| n.ends_with(".create")), "{names:?}");
    assert!(names.iter().any(|n| n == "posts.update"), "{names:?}");
}

/// `creatable(false)` refuses what would create: `allow_create`, a create page and an import.
#[test]
fn a_resource_that_is_not_creatable_is_checked() {
    let check = |posts: larakit::Resource<app::Post>| {
        Panel::new("Larakit", "/admin", |_| true)
            .plugin(app::stars())
            .screen(posts)
            .check()
            .err()
    };
    assert_eq!(
        check(app::posts().creatable(true).allow_create(|_| true)),
        None
    );
    assert_eq!(
        check(app::posts().creatable(false).allow_create(|_| true)).as_deref(),
        Some("larakit: posts: it is not creatable, so allow_create has nothing to decide")
    );
    assert_eq!(
        check(
            app::posts()
                .creatable(false)
                .pages([ResourcePage::create("posts/Create")])
        )
        .as_deref(),
        Some("larakit: posts: page create: the resource is not creatable")
    );
    #[allow(deprecated)]
    let old = app::posts()
        .creatable(false)
        .page_component("create", "posts/Create");
    assert_eq!(
        check(old).as_deref(),
        Some("larakit: posts: page create: the resource is not creatable")
    );
    let import = app::posts()
        .creatable(false)
        .importable([ImportColumn::new("title", "Title")], |_| async { Ok(()) });
    assert_eq!(
        check(import).as_deref(),
        Some("larakit: posts: it is not creatable, so it can't be importable")
    );
}
