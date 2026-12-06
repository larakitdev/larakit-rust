//! The screens as Inertia pages at their own addresses, the same as go/inertia_test.go.
#[path = "../tests/testapp/app.rs"]
mod app;
#[path = "support/schema.rs"]
mod schema;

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

/// The panel and the screen go to a browser once: a later visit that says it holds them gets only their keys, and
/// the browser keeps its own. A key is a fingerprint of the value, so a browser that holds another one is sent it.
#[laravel::test(app = create)]
async fn the_panel_and_the_screen_are_sent_once(app: Application) {
    let visit = |path: &'static str, held: String| {
        let app = &app;
        async move {
            let mut request = app.get(path).header("x-inertia", "true");
            if !held.is_empty() {
                request = request.header("x-inertia-except-once-props", held);
            }
            let res = request.await;
            res.assert_ok();
            res.json()
        }
    };
    let keys = once_keys(&visit("/admin/posts", String::new()).await);
    assert!(
        keys.len() == 2 && keys[0].starts_with("larakit:") && keys[1].starts_with("screen:"),
        "the once props are {keys:?}, want a larakit and a screen key"
    );
    // The same visitor gets the same keys, so the browser's copy holds.
    assert_eq!(
        once_keys(&visit("/admin/posts/2/edit", String::new()).await),
        keys
    );
    let page = visit("/admin/posts?page=2", keys.join(",")).await;
    assert!(page["props"].get("larakit").is_none() && page["props"].get("screen").is_none());
    assert_eq!(page["props"]["table"]["page"], json!(2));
    assert_eq!(once_keys(&page), keys, "the browser keeps its copies");
    // A browser that holds another panel, such as another visitor's, is sent this one.
    let page = visit(
        "/admin/posts",
        format!("larakit:0000000000000000,{}", keys[1]),
    )
    .await;
    assert_eq!(page["props"]["larakit"]["name"], json!("Larakit"));
    assert!(page["props"].get("screen").is_none());
}

fn once_keys(page: &Value) -> Vec<String> {
    let mut keys: Vec<String> = page["onceProps"]
        .as_object()
        .map(|once| once.keys().cloned().collect())
        .unwrap_or_default();
    keys.sort();
    keys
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

/// An error inside a list keeps its place, `items.0.sku`, from the validator to the page's errors, which is
/// where Inertia's form reads it: `@larakit/react` shows it under the field of that row.
#[laravel::test(app = create)]
async fn nested_errors_keep_their_place(app: Application) {
    let res = app
        .post("/admin/posts")
        .header("x-inertia", "true")
        .from("/admin/posts/create")
        .json(json!({ "title": "Tags", "status": "draft", "tags": ["go", "cobol"] }))
        .header("accept", ACCEPT)
        .await;
    res.assert_redirect_back_with_errors(&["tags.1"]);
    let errors = res.session("errors").cloned().unwrap();
    let page = app
        .get("/admin/posts/create")
        .header("x-inertia", "true")
        .with_session(json!({ "errors": errors }))
        .await
        .assert_inertia();
    let shown = page
        .prop("errors")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    assert!(
        shown.contains_key("tags.1") && shown.len() == 1,
        "the page's errors are {shown:?}, want only tags.1"
    );
}

/// A file goes to its field's uploads endpoint first; the form then sends its path as JSON, with the rest.
/// The form's own address takes no multipart body, so a file sent with it is refused, not lost silently.
#[laravel::test(app = create)]
async fn files_go_through_their_own_endpoint(app: Application) {
    use laravel::http::client::Attachment;
    let _disk = laravel::storage::fake("local").unwrap();
    app.post("/admin/posts")
        .header("x-inertia", "true")
        .header("accept", ACCEPT)
        .attach("cover", Attachment::fake_image("a.png", 2, 2))
        .await
        .assert_status(415);

    let done = app
        .post("/admin/api/posts/uploads/cover")
        .header("accept", "application/json")
        .attach("file", Attachment::fake_image("a.png", 2, 2))
        .await;
    done.assert_status(201);
    let mine = done.session("larakit.uploads").cloned().unwrap();
    let path = done.json()["value"].as_str().unwrap().to_owned();
    app.post("/admin/posts")
        .header("x-inertia", "true")
        .with_session(json!({ "larakit.uploads": mine }))
        .json(json!({ "title": "Cover", "status": "draft", "cover": path }))
        .header("accept", ACCEPT)
        .await
        .assert_status(303);
    app.assert_database_has("posts", json!({ "title": "Cover", "cover": path }))
        .await;
    // Somebody else's path is a field error on the form.
    app.post("/admin/posts")
        .header("x-inertia", "true")
        .from("/admin/posts/create")
        .json(json!({ "title": "Other", "status": "draft", "cover": "posts/theirs.png" }))
        .header("accept", ACCEPT)
        .await
        .assert_redirect_back_with_errors(&["cover"]);
}

/// The Inertia pages of conformance/pages.json, which go/pages_test.go writes: Go and Rust send the same page for
/// the same data. What differs from one run to the next, such as the time a post was made, is masked first.
#[laravel::test(app = create)]
async fn pages_conformance(app: Application) {
    let Ok(file) = std::fs::read_to_string("../protocol/conformance/pages.json") else {
        eprintln!("skipped: the protocol files are in the Larakit repository");
        return;
    };
    let cases: Value = serde_json::from_str(&file).unwrap();
    let mut held = String::new();
    let mut problems = Vec::new();
    for case in cases.as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut request = app
            .get(format!("/admin{}", case["path"].as_str().unwrap()))
            .header("x-inertia", "true")
            .header("accept", ACCEPT);
        if let Some(headers) = case["headers"].as_object() {
            for (key, value) in headers {
                request = request.header(
                    key.as_str(),
                    value.as_str().unwrap().replace("$once", &held),
                );
            }
        }
        let res = request.await;
        res.assert_status(case["status"].as_u64().unwrap_or(200) as u16);
        let page = res.json();
        if let Err(e) = schema::conforms("pages.schema.json", &page) {
            problems.push(format!(
                "{name}: the page doesn't follow pages.schema.json: {e}"
            ));
        }
        if held.is_empty() {
            held = once_keys(&page).join(",");
        }
        let got = mask_page(page, "");
        if let Some(at) = first_difference(&case["page"], &got, "page") {
            problems.push(format!("{name}: {at} differs; the whole page is\n{got}"));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n\n"));
}

/// Replaces what differs from one run to the next: times, a record's version, the hash of an asset and the
/// fingerprint in a once prop's key. The application's head is left out.
fn mask_page(value: Value, key: &str) -> Value {
    let is_hex = |s: &str, len: usize| s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit());
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, item)| {
                    let k = match k.split_once(':') {
                        Some((name, print)) if key == "onceProps" && is_hex(print, 16) => {
                            format!("{name}:*")
                        }
                        _ => k,
                    };
                    // The head is the application's own shared prop, and its title follows the framework.
                    let item = match key == "props" && k == "head" {
                        true => json!("*"),
                        false => mask_page(item, &k),
                    };
                    (k, item)
                })
                .collect(),
        ),
        Value::Array(list) => {
            Value::Array(list.into_iter().map(|item| mask_page(item, key)).collect())
        }
        Value::String(s) if (key == "created_at" || key == "updated_at") && !s.is_empty() => {
            json!("*")
        }
        Value::String(s) if key == "version" && is_hex(&s, 64) => json!("*"),
        Value::String(s) => {
            let mut out = String::new();
            let mut rest = s.as_str();
            while let Some(at) = rest.find("?id=") {
                out.push_str(&rest[..at + 4]);
                rest = &rest[at + 4..];
                let end = rest
                    .find(|c: char| !c.is_ascii_hexdigit())
                    .unwrap_or(rest.len());
                out.push_str(if end > 0 { "*" } else { "" });
                rest = &rest[end..];
            }
            out.push_str(rest);
            Value::String(out)
        }
        other => other,
    }
}

/// Where two JSON values first differ.
fn first_difference(want: &Value, got: &Value, at: &str) -> Option<String> {
    match (want, got) {
        (Value::Object(w), Value::Object(g)) => {
            let mut keys: Vec<&String> = w.keys().chain(g.keys()).collect();
            keys.sort();
            keys.dedup();
            keys.into_iter().find_map(|k| match (w.get(k), g.get(k)) {
                (Some(wv), Some(gv)) => first_difference(wv, gv, &format!("{at}.{k}")),
                _ => Some(format!("{at}.{k}")),
            })
        }
        (Value::Array(w), Value::Array(g)) if w.len() == g.len() => w
            .iter()
            .zip(g)
            .enumerate()
            .find_map(|(i, (wv, gv))| first_difference(wv, gv, &format!("{at}.{i}"))),
        // A JSON number is its value: Go writes the float 2 as 2, Rust as 2.0.
        (Value::Number(w), Value::Number(g)) if w.as_f64() == g.as_f64() => None,
        _ if want == got => None,
        _ => Some(at.to_owned()),
    }
}

/// The same page is the same bytes on every request, so a cache or an ETag can rely on it, as in Go.
#[laravel::test(app = create)]
async fn pages_are_the_same_bytes(app: Application) {
    for path in ["/admin/posts?perPage=50", "/admin/posts/2/edit"] {
        let get = || {
            app.get(path)
                .header("x-inertia", "true")
                .header("accept", ACCEPT)
        };
        let first = get().await;
        first.assert_ok();
        let first = first.text();
        for _ in 0..5 {
            assert_eq!(
                get().await.text(),
                first,
                "{path}: the page differs from one request to the next"
            );
        }
    }
}
