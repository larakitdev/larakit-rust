//! The screens as Inertia pages at their own addresses, the same as go/inertia_test.go.
#[path = "../tests/testapp/app.rs"]
mod app;

use laravel::inertia;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

struct Pages;

impl inertia::Middleware for Pages {}

fn database() -> String {
    std::env::var("LARAKIT_TEST_DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".into())
}

/// The test app with Inertia's middleware in the web group, as a new Laravel app has it.
fn create() -> Application {
    app::configure(|_| true)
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

/// Inertia's client asks for HTML, so field errors go back to the form rather than out as JSON.
const ACCEPT: &str = "text/html, application/xhtml+xml";

/// The list is an Inertia page: the panel, the screen and the rows the address asks for.
#[laravel::test(app = create)]
async fn the_list_is_an_inertia_page(app: Application) {
    let res = app
        .get("/admin/posts?search=Post+0&sort=-title&perPage=10")
        .header("x-inertia", "true")
        .header("accept", ACCEPT)
        .await;
    res.assert_ok();
    let page = res.assert_inertia();
    page.equals("screen.name", "posts")
        .equals("larakit.name", "Larakit")
        .equals("query.search", "Post 0")
        .equals("query.sort", "-title")
        .equals("modal", Value::Null)
        .equals("table.data.0.cells.title", "Post 09");
    // A reload of the table leaves the panel and the screen out.
    page.reload_only(&["table"])
        .await
        .missing("larakit")
        .missing("screen")
        .has("table");

    // A filter that the screen doesn't have is a field error, as on the JSON endpoint.
    app.get("/admin/posts?filter.nope=1")
        .header("x-inertia", "true")
        .header("accept", ACCEPT)
        .from("/admin/posts")
        .await
        .assert_redirect_back_with_errors(&["filter.nope"]);
    app.get("/admin/posts?filter.status=draft")
        .header("x-inertia", "true")
        .await
        .assert_inertia()
        .equals("query.filters.status", "draft");
}

/// The form opens as a modal at its own address, for a new record and for one that exists.
#[laravel::test(app = create)]
async fn the_form_is_a_modal_at_its_own_address(app: Application) {
    app.get("/admin/posts/create")
        .header("x-inertia", "true")
        .await
        .assert_inertia()
        .equals("modal.mode", "create");
    let res = app
        .get("/admin/posts/2/edit")
        .header("x-inertia", "true")
        .await;
    let page = res.assert_inertia();
    page.equals("modal.mode", "edit")
        .equals("modal.record.id", "2");
    assert!(
        page.prop("modal.record.version")
            .and_then(Value::as_str)
            .is_some_and(|v| !v.is_empty())
    );
    // A record the visitor may not see stays hidden.
    app.get("/admin/posts/999999/edit")
        .header("x-inertia", "true")
        .await
        .assert_not_found();
    // Topics may not be seen at all.
    app.get("/admin/topics")
        .header("x-inertia", "true")
        .await
        .assert_forbidden();
}

/// Saving goes back to the list with a message; field errors go back to the form.
#[laravel::test(app = create)]
async fn the_form_saves_through_inertia(app: Application) {
    app.post("/admin/posts")
        .header("x-inertia", "true")
        .from("/admin/posts/create")
        .json(json!({ "status": "draft" }))
        .header("accept", ACCEPT)
        .await
        .assert_redirect_back_with_errors(&["title"]);
    let made = app
        .post("/admin/posts?sort=-title")
        .header("x-inertia", "true")
        .json(json!({ "title": "From Inertia", "status": "draft" }))
        .header("accept", ACCEPT)
        .await;
    made.assert_status(303)
        .assert_redirect_to("/admin/posts?sort=-title");
    app.assert_database_has("posts", json!({ "title": "From Inertia" }))
        .await;

    let page = app
        .get("/admin/posts/2/edit")
        .header("x-inertia", "true")
        .await
        .assert_inertia();
    let version = page
        .prop("modal.record.version")
        .and_then(Value::as_str)
        .unwrap()
        .to_owned();
    app.put("/admin/posts/2")
        .header("x-inertia", "true")
        .header("x-larakit-version", &version)
        .json(json!({ "title": "Changed", "status": "draft" }))
        .header("accept", ACCEPT)
        .await
        .assert_status(303)
        .assert_redirect_to("/admin/posts");
    app.assert_database_has("posts", json!({ "id": 2, "title": "Changed" }))
        .await;
    // The same version again is stale now: back to the form, with a message.
    app.put("/admin/posts/2")
        .header("x-inertia", "true")
        .header("x-larakit-version", &version)
        .from("/admin/posts/2/edit")
        .json(json!({ "title": "Again", "status": "draft" }))
        .header("accept", ACCEPT)
        .await
        .assert_status(303)
        .assert_redirect_to("/admin/posts/2/edit");
    app.assert_database_missing("posts", json!({ "title": "Again" }))
        .await;
}

/// A row action runs and goes back to the list with its message.
#[laravel::test(app = create)]
async fn a_row_action_runs_through_inertia(app: Application) {
    app.post("/admin/posts/2/actions/note")
        .header("x-inertia", "true")
        .json(json!({ "text": "hi" }))
        .header("accept", ACCEPT)
        .await
        .assert_status(303)
        .assert_redirect_to("/admin/posts");
    app.post("/admin/posts/2/actions/note")
        .header("x-inertia", "true")
        .from("/admin/posts")
        .json(json!({}))
        .header("accept", ACCEPT)
        .await
        .assert_redirect_back_with_errors(&["text"]);
    app.post("/admin/posts/2/actions/nope")
        .header("x-inertia", "true")
        .json(json!({}))
        .header("accept", ACCEPT)
        .await
        .assert_not_found();
}
