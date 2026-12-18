#[path = "../tests/testapp/app.rs"]
#[allow(dead_code)]
mod app;

use app::{Post, Topic, User};
use larakit::action::Action;
use larakit::{
    Choice, HookItem, Page, Panel, RepeatableEntry, Repeater, Resource, SelectFrom, SelectMany,
    SelectSearch, TextEntry, TextInput, Textarea, infolist_items, items, section,
};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// The test database. Everything in it is deleted.
fn database() -> String {
    std::env::var("LARAKIT_TEST_DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".into())
}

/// The input of every form here. Only a line without a SKU is wrong.
#[laravel::input]
#[validate(anyone)]
pub struct MadeInput {
    pub title: Option<String>,
    pub note: Option<String>,
    pub status: Option<String>,
    pub topics: Option<Vec<i64>>,
    pub name: Option<String>,
    pub reason: Option<String>,
    #[serde(default)]
    pub lines: Vec<LineInput>,
}

#[laravel::input]
pub struct LineInput {
    #[validate(required)]
    pub sku: String,
}

fn ask<M: Send + 'static>(name: &'static str) -> Action<M> {
    Action::ask(
        name,
        "Ask",
        [Textarea::keyed("reason"), lines()],
        |_: M, _: MadeInput| async { Ok(String::new()) },
    )
}

fn lines() -> larakit::Field<()> {
    Repeater::keyed("lines", [TextInput::keyed("sku").required()])
}

fn posts() -> Resource<Post> {
    Resource::new("posts", "Posts", || {
        Post::query().with(Post::user).with(Post::topics)
    })
    .form(
        items![
            TextInput::make(Post::title),
            TextInput::make(Post::note).label("Headline"),
            TextInput::make(Post::status).label(""),
            SelectMany::computed("topics", Topic::query, Topic::name, |p: &Post| {
                p.topics.iter().map(|t| t.id).collect()
            })
            .creating([TextInput::keyed("name"), lines()], |_: MadeInput| async {
                Ok(Choice::new(1, "Made"))
            },),
            Repeater::computed("lines", [TextInput::keyed("sku").required()], |_: &Post| {
                Value::Null
            }),
        ],
        |_: MadeInput| async { Post::query().first_or_fail().await },
        |post: Post, _: MadeInput| async { Ok(post) },
    )
    .infolist(infolist_items![
        TextEntry::make(Post::title),
        section(
            "Writer",
            infolist_items![TextEntry::computed("user.name", |p: &Post| p
                .user
                .name
                .clone())]
        ),
        RepeatableEntry::computed("tags", [TextEntry::keyed("sku")], |_: &Post| Value::Null),
    ])
    .actions([ask("row")])
    .header_actions([ask("header")])
}

fn credits() -> Resource<Post> {
    Resource::new("credits", "Credits", Post::query).form(
        items![Repeater::computed(
            "lines",
            [
                SelectFrom::keyed("user_id", User::query, User::name),
                SelectSearch::keyed(
                    "owner_id",
                    |_: String| async { Ok(Vec::<Choice>::new()) },
                    |_: Vec<String>| async { Ok(Vec::<Choice>::new()) },
                ),
            ],
            |_: &Post| Value::Null
        )],
        |_: MadeInput| async { Post::query().first_or_fail().await },
        |post: Post, _: MadeInput| async { Ok(post) },
    )
}

/// A panel with a field or an entry named once in every place that sends one.
fn create() -> Application {
    let page = Page::new("made", "Made")
        .form(
            items![TextInput::keyed("title"), lines()],
            || async { Ok(json!({})) },
            |_: MadeInput| async { Ok("Saved.".to_string()) },
        )
        .actions([ask("page")]);
    let panel = Panel::new("Larakit", "/admin", |_| true)
        .screen(posts())
        .screen(credits())
        .page(page)
        .topbar_action(ask("topbar"))
        .render_hook("content.start", HookItem::action(ask("hook")))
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
                ("labels.note", "Not"),
                ("labels.status", "Durum"),
                ("labels.topics", "Konular"),
                ("labels.name", "Ad"),
                ("labels.user.name", "Yazar"),
                ("labels.tags", "Etiketler"),
                ("labels.sku", "Stok kodu"),
                ("labels.reason", "Neden"),
                ("labels.lines", "Satırlar"),
            ],
        );
    app::configure_with(panel)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

async fn panel_in(app: &Application, lang: &str) -> Value {
    app.get("/admin/api/panel")
        .header("x-lang", lang)
        .await
        .json()
}

#[laravel::test(app = create)]
async fn made_labels_are_said_in_the_visitors_language(app: Application) {
    let turkish = panel_in(&app, "tr").await;
    let english = panel_in(&app, "en").await;
    let again = panel_in(&app, "tr").await;
    assert_eq!(turkish, again, "a visitor in English changed the panel");
    for (path, tr, en) in [
        ("/resources/0/fields/0/label", "Başlık", "Title"),
        ("/resources/0/fields/1/label", "Headline", "Headline"),
        ("/resources/0/fields/2/label", "", ""),
        ("/resources/0/fields/3/label", "Konular", "Topics"),
        (
            "/resources/0/fields/3/select/create/fields/0/label",
            "Ad",
            "Name",
        ),
        (
            "/resources/0/fields/4/look/fields/0/label",
            "Stok kodu",
            "Sku",
        ),
        ("/resources/0/infolist/entries/0/label", "Başlık", "Title"),
        (
            "/resources/0/infolist/entries/1/label",
            "Yazar",
            "User name",
        ),
        ("/resources/0/infolist/entries/2/label", "Etiketler", "Tags"),
        (
            "/resources/0/infolist/entries/2/look/fields/0/label",
            "Stok kodu",
            "Sku",
        ),
        ("/resources/0/actions/0/form/0/label", "Neden", "Reason"),
        (
            "/resources/0/headerActions/0/form/0/label",
            "Neden",
            "Reason",
        ),
        ("/pages/0/form/fields/0/label", "Başlık", "Title"),
        ("/pages/0/form/fields/1/label", "Satırlar", "Lines"),
        (
            "/pages/0/form/fields/1/look/fields/0/label",
            "Stok kodu",
            "Sku",
        ),
        ("/pages/0/actions/0/form/0/label", "Neden", "Reason"),
        ("/topbarActions/0/form/0/label", "Neden", "Reason"),
        (
            "/hooks/content.start/0/action/form/0/label",
            "Neden",
            "Reason",
        ),
    ] {
        assert_eq!(turkish.pointer(path), Some(&json!(tr)), "tr {path}");
        assert_eq!(english.pointer(path), Some(&json!(en)), "en {path}");
    }
}

/// The error of a repeater's row names the field by its made label in the language of the visitor
/// who sent it, in every kind of form.
#[laravel::test(app = create)]
async fn nested_errors_use_the_translated_label(app: Application) {
    let body = json!({ "lines": [{ "sku": "" }] });
    for (method, url) in [
        ("POST", "/admin/api/made/form"),
        ("POST", "/admin/api/posts"),
        ("PUT", "/admin/api/posts/1"),
        ("POST", "/admin/api/posts/options/topics"),
        ("POST", "/admin/api/posts/actions/header"),
    ] {
        for (lang, want) in [("tr", "Stok kodu"), ("en", "Sku"), ("tr", "Stok kodu")] {
            let request = match method {
                "PUT" => app.put(url).header("x-larakit-version", "any"),
                _ => app.post(url),
            };
            let answer = request.header("x-lang", lang).json(body.clone()).await;
            assert_eq!(answer.status().as_u16(), 422, "{method} {url}");
            let errors = answer.json();
            let message = errors["errors"]["lines.0.sku"][0]
                .as_str()
                .unwrap_or_else(|| panic!("{method} {url}: {errors}"));
            assert!(
                message.contains(want) && !message.contains("lines.0.sku"),
                "{method} {url} in {lang}: {message}"
            );
        }
    }
}

/// A select with a key reads nothing and asks the server, as the one of a resource's form does.
#[laravel::test(app = create)]
async fn keyed_selects_are_remote_rows(app: Application) {
    let panel = panel_in(&app, "en").await;
    for (path, key) in [
        ("/resources/1/fields/0/look/fields/0", "user_id"),
        ("/resources/1/fields/0/look/fields/1", "owner_id"),
    ] {
        let field = panel.pointer(path).unwrap_or_else(|| panic!("{path}"));
        assert_eq!(field["key"], json!(key), "{path}");
        assert_eq!(field["type"], json!("select"), "{path}");
        assert_eq!(field["select"]["remote"], json!(true), "{path}");
    }
    assert_eq!(
        panel.pointer("/resources/1/fields/0/look/fields/0/label"),
        Some(&json!("User id"))
    );
}
