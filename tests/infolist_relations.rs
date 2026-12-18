#[path = "../tests/testapp/app.rs"]
#[allow(dead_code)]
mod app;

use larakit::action::{Action, Bulk};
use larakit::{
    Choice, FILLED, Panel, Resource, badge_entry, bool_entry, callout, code_entry, color_entry,
    fieldset, grid, has_many, icon_entry, image_entry, infolist_items, key_value_entry,
    markdown_entry, nothing, repeatable_entry, rich_entry, section, select_filter, tab, tabs, text,
    text_entry, text_input,
};
use laravel::db;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn database() -> String {
    std::env::var("LARAKIT_TEST_DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".into())
}

#[laravel::input]
#[validate(anyone)]
struct ChildPostInput {
    #[validate(required, max_length(120))]
    title: String,
    #[validate(required, one_of(["draft", "published"]))]
    status: String,
    user_id: i64,
}

#[laravel::input]
#[validate(anyone)]
struct RenameInput {
    #[validate(required, max_length(120))]
    title: String,
}

fn child_posts_resource() -> Resource<app::Post> {
    Resource::new("rel-posts", "Posts", app::Post::query)
        .columns([
            text("title", "Title", |p: &app::Post| p.title.clone())
                .sortable(app::Post::title)
                .searchable(app::Post::title)
                .editable_text(|mut p: app::Post, v: String| async move {
                    update!(p { title: v }).await?;
                    Ok(p)
                }),
            text("status", "Status", |p: &app::Post| p.status.clone()),
            text("priority", "Priority", |p: &app::Post| p.priority).sortable(app::Post::priority),
        ])
        .filters([select_filter(
            "status",
            "Status",
            app::Post::status,
            [
                Choice::new("draft", "Draft"),
                Choice::new("published", "Published"),
            ],
        )])
        .reorderable(app::Post::priority)
        .exportable()
        .form(
            [
                text_input("title", "Title", |p: &app::Post| p.title.clone()).required(),
                text_input("status", "Status", |p: &app::Post| p.status.clone())
                    .default_value("draft"),
            ],
            |input: ChildPostInput| async move {
                create!(app::Post {
                    credits: laravel::db::Json(Vec::new()),
                    user_id: input.user_id,
                    title: input.title,
                    status: input.status,
                    note: String::new(),
                    group: "news".to_owned(),
                    rating: "0".to_owned(),
                    category: String::new(),
                    tags: Some(db::Json(Vec::new())),
                    featured: false,
                    priority: 0,
                    visibility: "everyone".to_owned(),
                    layout: "narrow".to_owned(),
                    publish_on: None,
                    remind_at: None,
                    code: String::new(),
                    internal: String::new(),
                    cover: String::new(),
                })
                .await
            },
            |mut post: app::Post, input: ChildPostInput| async move {
                update!(post {
                    user_id: input.user_id,
                    title: input.title,
                    status: input.status,
                })
                .await?;
                Ok(post)
            },
        )
        .actions([
            Action::ask(
                "rename",
                "Rename",
                [text_input("title", "Title", nothing).required()],
                |mut post: app::Post, input: RenameInput| async move {
                    update!(post { title: input.title }).await?;
                    Ok("Renamed.".to_owned())
                },
            )
            .modal_eyebrow("Post Action")
            .modal_description("Update the post title.")
            .slide_over()
            .modal_width("lg")
            .modal_submit_label("Apply")
            .modal_cancel_label("Nevermind"),
            Action::new("whose", "Whose", |_: app::Post| async {
                // The parent record, inside a request of the child.
                Ok(larakit::parent_record::<app::User>()?.name)
            }),
        ])
        .bulk_actions([
            Bulk::new("publish", "Publish", |items: Vec<app::Post>| async move {
                let n = items.len();
                for mut p in items {
                    update!(p {
                        status: "published".to_owned()
                    })
                    .await?;
                }
                Ok(format!("{n} published."))
            })
            .modal_eyebrow("Bulk")
            .modal_description("Publish selected posts.")
            .modal_width("md")
            .modal_submit_label("Publish all")
            .modal_cancel_label("Cancel"),
        ])
        .deletable(|post| async move { post.delete().await })
}

fn users_with_infolist_and_relations() -> Resource<app::User> {
    Resource::new("users", "Users", app::User::query)
        .icon("users")
        .columns([text("name", "Name", |u: &app::User| u.name.clone())])
        .infolist(infolist_items![
            callout("Profile summary")
                .description("Read-only account record.")
                .icon("user")
                .color("info"),
            section(
                "Details",
                infolist_items![
                    grid(
                        2,
                        [
                            text_entry("name", "Name", |u: &app::User| u.name.clone())
                                .icon("user")
                                .icon_color("primary")
                                .copyable()
                                .tooltip("Account name")
                                .placeholder("Unknown"),
                            badge_entry("role", "Role", |_: &app::User| "admin")
                                .colors([("admin", "success")])
                                .labels([("admin", "Administrator")]),
                        ],
                    ),
                    fieldset(
                        "Flags & Formatting",
                        [
                            bool_entry("active", "Active", |_: &app::User| true)
                                .true_icon("check")
                                .false_icon("x"),
                            icon_entry("badge_icon", "Badge", |_: &app::User| "star")
                                .tone("warning"),
                            image_entry("avatar", "Avatar", |_: &app::User| "/img/a.png")
                                .round()
                                .size(48),
                            color_entry("accent", "Accent", |_: &app::User| "#3b82f6"),
                            text_entry("balance", "Balance", |_: &app::User| 1999_i64)
                                .money("EUR")
                                .cents()
                                .prefix("Total ")
                                .suffix(" incl. VAT")
                                .span(6),
                            text_entry("score", "Score", |_: &app::User| 42.5_f64).number(2),
                            text_entry("joined_date", "Joined", |_: &app::User| "2026-01-01")
                                .date()
                                .limit(10),
                            text_entry(
                                "joined_dt",
                                "Joined At",
                                |_: &app::User| "2026-01-01T00:00:00Z"
                            )
                            .date_time(),
                            text_entry("joined_time", "Time", |_: &app::User| "12:00:00").time(),
                            text_entry("since", "Seen", |_: &app::User| "2026-01-01T00:00:00Z")
                                .since(),
                            text_entry("highlights", "Highlights", |_: &app::User| {
                                json!(["Fast", "Clean"])
                            })
                            .bulleted()
                            .span_full(),
                        ],
                    ),
                    tabs([
                        tab(
                            "Rich Content",
                            [
                                key_value_entry("meta", "Meta", |_: &app::User| {
                                    json!({"plan": "pro"})
                                }),
                                markdown_entry("bio", "Bio", |_: &app::User| "**Hello**"),
                                rich_entry("notes", "Notes", |_: &app::User| "<p>Hi</p>")
                                    .visible_when("name", FILLED),
                                code_entry("snippet", "Snippet", |_: &app::User| "fn main() {}")
                                    .hidden_when("role", "guest"),
                            ],
                        ),
                        tab(
                            "History",
                            [repeatable_entry(
                                "events",
                                "Events",
                                [text_entry("kind", "Kind", nothing)],
                                |_: &app::User| json!([{"kind": "created"}]),
                            )
                            .columns(2)],
                        ),
                    ]),
                    text_entry("secret_note", "Secret Note", |u: &app::User| {
                        format!("secret-{}", u.id)
                    })
                    .allow_see(|req| req.header("x-see-secret") == Some("1")),
                ],
            )
            .collapsible(),
        ])
        .infolist_columns(2)
        .allow_view_record(|_, u| u.name != "Hidden User")
        .relations([has_many::<app::User, app::Post, _>(
            "posts",
            "User Posts",
            "user_id",
            child_posts_resource(),
            |req, user| {
                let uid = user.id;
                req.transform_input(move |input| {
                    input.insert("user_id".into(), json!(uid));
                });
            },
        )
        .icon("file")])
}

fn create_phase3_app() -> Application {
    let panel = Panel::new("Phase3", "/admin", |_| true)
        .can(|req, perm| {
            req.header("x-deny-perm")
                .is_none_or(|denied| denied != perm)
        })
        .screen(users_with_infolist_and_relations());
    app::configure_with(panel)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

#[test]
fn action_modal_fields_and_validation() {
    for width in ["", "sm", "md", "lg", "xl", "2xl", "full"] {
        let panel = Panel::new("ok", "/admin", |_| true).screen(
            Resource::new("users", "Users", app::User::query)
                .columns([text("name", "Name", |u: &app::User| u.name.clone())])
                .actions([
                    Action::new("ping", "Ping", |_: app::User| async { Ok("pong".into()) })
                        .modal_eyebrow("Confirm")
                        .modal_description("Proceed?")
                        .slide_over()
                        .modal_width(width)
                        .modal_submit_label("Go")
                        .modal_cancel_label("Stop"),
                ])
                .bulk_actions([
                    Bulk::new("ping-all", "Ping all", |_: Vec<app::User>| async {
                        Ok("pong".into())
                    })
                    .modal_width(width),
                ]),
        );
        panel
            .check()
            .unwrap_or_else(|e| panic!("width {width:?}: {e}"));
    }

    let bad_action = Panel::new("bad", "/admin", |_| true)
        .screen(
            Resource::new("users", "Users", app::User::query).actions([Action::new(
                "ping",
                "Ping",
                |_: app::User| async { Ok("pong".into()) },
            )
            .modal_width("3xl")]),
        )
        .check()
        .unwrap_err();
    assert!(bad_action.contains("modal width"), "{bad_action}");

    let bad_bulk = Panel::new("bad", "/admin", |_| true)
        .screen(
            Resource::new("users", "Users", app::User::query).bulk_actions([Bulk::new(
                "ping-all",
                "Ping all",
                |_: Vec<app::User>| async { Ok("pong".into()) },
            )
            .modal_width("narrow")]),
        )
        .check()
        .unwrap_err();
    assert!(bad_bulk.contains("modal width"), "{bad_bulk}");
}

#[test]
fn infolist_and_relation_checks() {
    // Valid standalone infolist (no form) + relations passes Panel::check().
    Panel::new("ok", "/admin", |_| true)
        .screen(users_with_infolist_and_relations())
        .check()
        .unwrap();

    // Unknown icon in entry fails check().
    let bad_icon = Panel::new("bad", "/admin", |_| true)
        .screen(Resource::new("users", "Users", app::User::query).infolist([
            text_entry("name", "Name", |u: &app::User| u.name.clone()).icon("not-an-icon"),
        ]))
        .check()
        .unwrap_err();
    assert!(bad_icon.contains("not-an-icon"), "{bad_icon}");

    // Unknown bool true_icon fails check().
    let bad_bool_icon = Panel::new("bad", "/admin", |_| true)
        .screen(
            Resource::new("users", "Users", app::User::query).infolist([bool_entry(
                "ok",
                "OK",
                |_: &app::User| true,
            )
            .true_icon("bogus")]),
        )
        .check()
        .unwrap_err();
    assert!(bad_bool_icon.contains("bogus"), "{bad_bool_icon}");

    // Invalid tone fails check().
    let bad_tone = Panel::new("bad", "/admin", |_| true)
        .screen(
            Resource::new("users", "Users", app::User::query).infolist([icon_entry(
                "st",
                "Status",
                |_: &app::User| "check",
            )
            .tone("magenta")]),
        )
        .check()
        .unwrap_err();
    assert!(bad_tone.contains("no color"), "{bad_tone}");

    // Invalid visible_when target fails check().
    let bad_when = Panel::new("bad", "/admin", |_| true)
        .screen(
            Resource::new("users", "Users", app::User::query).infolist([text_entry(
                "name",
                "Name",
                |u: &app::User| u.name.clone(),
            )
            .visible_when("missing", FILLED)]),
        )
        .check()
        .unwrap_err();
    assert!(bad_when.contains("missing"), "{bad_when}");

    // Duplicate relation name fails check().
    let dup_rel = Panel::new("bad", "/admin", |_| true)
        .screen(
            Resource::new("users", "Users", app::User::query).relations([
                has_many::<app::User, app::Post, _>(
                    "posts",
                    "Posts",
                    "user_id",
                    Resource::new("p1", "P1", app::Post::query),
                    |_, _| {},
                ),
                has_many::<app::User, app::Post, _>(
                    "posts",
                    "Posts 2",
                    "user_id",
                    Resource::new("p2", "P2", app::Post::query),
                    |_, _| {},
                ),
            ]),
        )
        .check()
        .unwrap_err();
    assert!(dup_rel.contains("posts"), "{dup_rel}");
}

#[laravel::test(app = create_phase3_app)]
async fn standalone_infolist_and_modal_serialization(app: Application) {
    let u1 = create!(app::User {
        name: "Ada Lovelace".to_owned()
    })
    .await
    .unwrap();

    // Panel definition: view=true, canCreate=false, infolist present, relations present with modal metadata
    let panel_def: Value = app.get("/admin/api/panel").await.json();
    let users_def = &panel_def["resources"][0];
    assert_eq!(users_def["name"], "users");
    assert_eq!(users_def["view"], true);
    assert_eq!(users_def["canCreate"], false);
    assert_eq!(users_def["infolist"]["columns"], 2);
    assert_eq!(users_def["infolist"]["items"][0]["type"], "callout");
    assert_eq!(users_def["infolist"]["items"][1]["type"], "section");
    // Without x-see-secret=1, secret_note is omitted from infolist.entries
    let entry_keys: Vec<&str> = users_def["infolist"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["key"].as_str())
        .collect();
    assert!(entry_keys.contains(&"name"));
    assert!(entry_keys.contains(&"events"));
    assert!(!entry_keys.contains(&"secret_note"));

    // With x-see-secret=1, secret_note appears
    let panel_secret: Value = app
        .get("/admin/api/panel")
        .header("x-see-secret", "1")
        .await
        .json();
    let secret_keys: Vec<&str> = panel_secret["resources"][0]["infolist"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["key"].as_str())
        .collect();
    assert!(secret_keys.contains(&"secret_note"));

    // Action modal fields in relation definition
    let rel = &users_def["relations"][0];
    assert_eq!(rel["name"], "posts");
    assert_eq!(rel["label"], "User Posts");
    assert_eq!(rel["icon"], "file");
    let rename_action = rel["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "rename")
        .unwrap();
    assert_eq!(rename_action["eyebrow"], "Post Action");
    assert_eq!(rename_action["description"], "Update the post title.");
    assert_eq!(rename_action["slideOver"], true);
    assert_eq!(rename_action["modalWidth"], "lg");
    assert_eq!(rename_action["submitLabel"], "Apply");
    assert_eq!(rename_action["cancelLabel"], "Nevermind");
    // Unset modal fields are omitted cleanly on delete action
    let del_action = rel["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "delete")
        .unwrap();
    assert!(del_action.get("eyebrow").is_none());
    assert!(del_action.get("slideOver").is_none());
    assert!(del_action.get("modalWidth").is_none());

    // Bulk modal fields
    let pub_bulk = rel["bulk"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["name"] == "publish")
        .unwrap();
    assert_eq!(pub_bulk["eyebrow"], "Bulk");
    assert_eq!(pub_bulk["modalWidth"], "md");
    assert!(pub_bulk.get("slideOver").is_none());

    // Standalone GET /{id} emits infolist respecting allow_see
    let show_public: Value = app
        .get(format!("/admin/api/users/{}", u1.id))
        .await
        .assert_status(200)
        .json();
    assert_eq!(show_public["infolist"]["name"], "Ada Lovelace");
    assert_eq!(show_public["infolist"]["role"], "admin");
    assert_eq!(show_public["infolist"]["active"], true);
    assert!(show_public["infolist"].get("secret_note").is_none());

    let show_secret: Value = app
        .get(format!("/admin/api/users/{}", u1.id))
        .header("x-see-secret", "1")
        .await
        .assert_status(200)
        .json();
    assert_eq!(
        show_secret["infolist"]["secret_note"],
        format!("secret-{}", u1.id)
    );
}

#[laravel::test(app = create_phase3_app)]
async fn relation_manager_crud_and_cross_parent_isolation(app: Application) {
    let u1 = create!(app::User {
        name: "Ada".to_owned()
    })
    .await
    .unwrap();
    let u2 = create!(app::User {
        name: "Linus".to_owned()
    })
    .await
    .unwrap();
    let hidden = create!(app::User {
        name: "Hidden User".to_owned()
    })
    .await
    .unwrap();

    // 1. Create child under Parent 1 (client even tries to spoof user_id = u2.id)
    let created1: Value = app
        .post(format!("/admin/api/users/{}/relations/posts", u1.id))
        .json(json!({
            "title": "Ada First",
            "status": "draft",
            "user_id": u2.id
        }))
        .await
        .assert_status(201)
        .json();
    let c1_id = created1["id"].as_str().unwrap().to_owned();
    let whose: Value = app
        .post(format!(
            "/admin/api/users/{}/relations/posts/{c1_id}/actions/whose",
            u1.id
        ))
        .json(json!({}))
        .await
        .assert_status(200)
        .json();
    assert_eq!(whose["message"], "Ada");

    let created1b: Value = app
        .post(format!("/admin/api/users/{}/relations/posts", u1.id))
        .json(json!({
            "title": "Ada Second",
            "status": "draft"
        }))
        .await
        .assert_status(201)
        .json();
    let c1b_id = created1b["id"].as_str().unwrap().to_owned();

    // Create child under Parent 2
    let created2: Value = app
        .post(format!("/admin/api/users/{}/relations/posts", u2.id))
        .json(json!({
            "title": "Linus Secret",
            "status": "published"
        }))
        .await
        .assert_status(201)
        .json();
    let c2_id = created2["id"].as_str().unwrap().to_owned();

    // 2. Index scopes strictly to parent
    let list1: Value = app
        .get(format!(
            "/admin/api/users/{}/relations/posts?sort=title",
            u1.id
        ))
        .await
        .assert_status(200)
        .json();
    assert_eq!(list1["total"], 2);
    assert_eq!(list1["data"][0]["cells"]["title"], "Ada First");
    assert_eq!(list1["data"][1]["cells"]["title"], "Ada Second");

    let list2: Value = app
        .get(format!("/admin/api/users/{}/relations/posts", u2.id))
        .await
        .assert_status(200)
        .json();
    assert_eq!(list2["total"], 1);
    assert_eq!(list2["data"][0]["cells"]["title"], "Linus Secret");

    // 3. Cross-parent isolation: Parent 1 CANNOT read, edit, patch cell, act on, bulk, or reorder Parent 2's child
    app.get(format!(
        "/admin/api/users/{}/relations/posts/{}",
        u1.id, c2_id
    ))
    .await
    .assert_status(404);

    let show1: Value = app
        .get(format!(
            "/admin/api/users/{}/relations/posts/{}",
            u1.id, c1_id
        ))
        .await
        .assert_status(200)
        .json();
    let ver1 = show1["version"].as_str().unwrap().to_owned();

    app.put(format!(
        "/admin/api/users/{}/relations/posts/{}",
        u1.id, c2_id
    ))
    .header("x-larakit-version", &ver1)
    .json(json!({ "title": "Hijacked", "status": "published" }))
    .await
    .assert_status(404);

    app.patch(format!(
        "/admin/api/users/{}/relations/posts/{}/cell",
        u1.id, c2_id
    ))
    .json(json!({ "column": "title", "value": "Hijacked" }))
    .await
    .assert_status(404);

    app.post(format!(
        "/admin/api/users/{}/relations/posts/{}/actions/rename",
        u1.id, c2_id
    ))
    .json(json!({ "title": "Hijacked" }))
    .await
    .assert_status(404);

    app.post(format!(
        "/admin/api/users/{}/relations/posts/{}/actions/delete",
        u1.id, c2_id
    ))
    .await
    .assert_status(404);

    app.post(format!(
        "/admin/api/users/{}/relations/posts/bulk/delete",
        u1.id
    ))
    .json(json!({ "ids": [c2_id] }))
    .await
    .assert_status(404);

    app.post(format!(
        "/admin/api/users/{}/relations/posts/reorder",
        u1.id
    ))
    .json(json!({ "ids": [c1_id, c2_id] }))
    .await
    .assert_status(404);

    // 4. Non-existent or hidden parent returns 404 on relation endpoints
    app.get("/admin/api/users/999999/relations/posts")
        .await
        .assert_status(404);
    app.get(format!("/admin/api/users/{}/relations/posts", hidden.id))
        .await
        .assert_status(404);

    // 5. Child permission binding is enforced (x-deny-perm)
    app.get(format!("/admin/api/users/{}/relations/posts", u1.id))
        .header("x-deny-perm", "rel-posts.view")
        .await
        .assert_status(403);
    app.post(format!("/admin/api/users/{}/relations/posts", u1.id))
        .header("x-deny-perm", "rel-posts.create")
        .json(json!({ "title": "Nope", "status": "draft" }))
        .await
        .assert_status(403);

    // 6. Parent 1 CAN edit, inline-patch, action, reorder, bulk, export its own children
    app.put(format!(
        "/admin/api/users/{}/relations/posts/{}",
        u1.id, c1_id
    ))
    .header("x-larakit-version", &ver1)
    .json(json!({
        "title": "Ada Updated",
        "status": "published",
        "user_id": u2.id // attempt to reassign parent must be ignored
    }))
    .await
    .assert_status(200);

    // Confirm child still belongs to u1 and filter works
    let list1_after: Value = app
        .get(format!(
            "/admin/api/users/{}/relations/posts?filter.status=published",
            u1.id
        ))
        .await
        .assert_status(200)
        .json();
    assert_eq!(list1_after["total"], 1);
    assert_eq!(list1_after["data"][0]["cells"]["title"], "Ada Updated");

    // Inline cell patch on own child
    let patched: Value = app
        .patch(format!(
            "/admin/api/users/{}/relations/posts/{}/cell",
            u1.id, c1_id
        ))
        .json(json!({ "column": "title", "value": "Ada Inline" }))
        .await
        .assert_status(200)
        .json();
    assert_eq!(patched["value"], "Ada Inline");

    // Reorder Parent 1's own children
    app.post(format!(
        "/admin/api/users/{}/relations/posts/reorder",
        u1.id
    ))
    .json(json!({ "ids": [&c1b_id, &c1_id] }))
    .await
    .assert_status(200);

    // Bulk action on Parent 1's own children
    let bulk_res: Value = app
        .post(format!(
            "/admin/api/users/{}/relations/posts/bulk/publish",
            u1.id
        ))
        .json(json!({ "all": true }))
        .await
        .assert_status(200)
        .json();
    assert_eq!(bulk_res["done"], 2);

    // Export scopes strictly to Parent 1
    let csv = app
        .get(format!("/admin/api/users/{}/relations/posts/export", u1.id))
        .await
        .assert_status(200)
        .text();
    assert!(csv.contains("Ada Inline"), "{csv}");
    assert!(csv.contains("Ada Second"), "{csv}");
    assert!(!csv.contains("Linus Secret"), "{csv}");

    // Row action on own child
    let acted: Value = app
        .post(format!(
            "/admin/api/users/{}/relations/posts/{}/actions/rename",
            u1.id, c1_id
        ))
        .json(json!({ "title": "Ada Final" }))
        .await
        .assert_status(200)
        .json();
    assert_eq!(acted["message"], "Renamed.");

    // Delete Parent 1's children via relation delete action & bulk delete, verify Parent 2's child is untouched
    app.post(format!(
        "/admin/api/users/{}/relations/posts/{}/actions/delete",
        u1.id, c1_id
    ))
    .await
    .assert_status(200);
    app.post(format!(
        "/admin/api/users/{}/relations/posts/bulk/delete",
        u1.id
    ))
    .json(json!({ "ids": [c1b_id] }))
    .await
    .assert_status(200);

    let list1_empty: Value = app
        .get(format!("/admin/api/users/{}/relations/posts", u1.id))
        .await
        .assert_status(200)
        .json();
    assert_eq!(list1_empty["total"], 0);

    let show2: Value = app
        .get(format!(
            "/admin/api/users/{}/relations/posts/{}",
            u2.id, c2_id
        ))
        .await
        .assert_status(200)
        .json();
    assert_eq!(show2["values"]["title"], "Linus Secret");
}
