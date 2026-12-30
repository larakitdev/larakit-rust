#[path = "../tests/testapp/app.rs"]
#[allow(dead_code)]
mod app;
#[path = "support/sso.rs"]
mod sso;

use larakit::action::Action;
use larakit::{HOOKS, HookItem, Link, PARTS, Panel, Plugin, nothing, text_input};
use laravel::http::Request;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

mod members {
    use laravel::auth::{Authenticatable, RememberToken};
    use laravel::hash::PasswordHash;
    use laravel::model::model;

    /// Someone who signs in to a panel with sign-in pages of its own.
    #[model]
    #[derive(Authenticatable)]
    pub struct Member {
        pub id: i64,
        pub name: String,
        pub email: String,
        #[serde(skip)]
        pub password: PasswordHash,
        #[serde(skip)]
        pub remember_token: Option<RememberToken>,
    }
}

use members::Member;

fn database() -> String {
    std::env::var("LARAKIT_TEST_DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".into())
}

#[laravel::input]
#[validate(anyone)]
struct NoteInput {
    #[validate(required, max_length(120))]
    note: String,
}

fn empty_panel_app() -> Application {
    app::configure(|_| true)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .create()
}

fn rich_panel_app() -> Application {
    let ping = Action::new("ping", "Ping", |_: ()| async { Ok("pong".to_owned()) })
        .icon("refresh")
        .color("primary")
        .soft()
        .size("sm");

    let feedback = Action::ask_with_request(
        "feedback",
        "Feedback",
        [text_input("note", "Note", nothing).required()],
        |req, _: (), input: NoteInput| {
            let user = req.header("x-user").unwrap_or("anon").to_owned();
            async move { Ok(format!("{user}: {}", input.note)) }
        },
    )
    .icon("message");

    let gated = Action::new("gated", "Gated", |_: ()| async { Ok("ok".to_owned()) })
        .authorize(|req, _| req.header("x-role") == Some("admin"));

    let hook_deploy = Action::new("deploy", "Deploy", |_: ()| async {
        Ok("deployed".to_owned())
    })
    .icon("send")
    .color("success");

    let hook_announce = Action::ask(
        "announce",
        "Announce",
        [text_input("note", "Note", nothing).required()],
        |_: (), input: NoteInput| async move { Ok(format!("Announced: {}", input.note)) },
    )
    .icon("bell");

    let hook_secret = Action::new("secret-hook", "Secret Hook", |_: ()| async {
        Ok("hidden".to_owned())
    });

    let plugin = Plugin::new(
        r#"{"id":"hooked","name":"Hooked","version":"1.0.0","protocol":1,"languages":["rust"],"ui":"ui","hooks":["topbar.start","content.end","auth.login.after"],"replaces":["tenantSwitcher"]}"#,
    );

    let panel = Panel::new("Rich", "/admin", |_| true)
        .can(|req, perm| {
            if req.header("x-deny-perm") == Some(perm) {
                return false;
            }
            req.header("x-deny-all") != Some("1")
        })
        .links([
            Link::new("Plain", "/plain"),
            Link::new("Docs", "https://larakit.com")
                .icon("book")
                .color("indigo")
                .outline()
                .size("sm")
                .badge("New")
                .badge_color("success"),
            Link::new("Alerts", "/alerts")
                .icon("bell")
                .ghost()
                .icon_only()
                .post(),
            Link::new("Variants", "/variants").solid(),
            Link::new("Soft", "/soft").soft(),
            Link::new("TextLink", "/text-link").link(),
        ])
        .topbar_action(ping)
        .topbar_actions([feedback, gated])
        .render_hook(
            "topbar.start",
            HookItem::button("Status", "/status")
                .icon("check")
                .color("success")
                .soft()
                .size("xs")
                .badge("OK")
                .badge_color("success"),
        )
        .render_hook(
            "topbar.end",
            HookItem::button("Refresh", "/refresh")
                .icon("refresh")
                .icon_only()
                .post(),
        )
        .render_hook("page.header.actions.after", HookItem::action(hook_deploy))
        .render_hook("table.toolbar.end", HookItem::action(hook_announce))
        .render_hook(
            "sidebar.footer",
            HookItem::action(hook_secret)
                .allow(|req: &Request| req.header("x-role") == Some("admin")),
        )
        .render_hook(
            "content.start",
            HookItem::badge("Beta")
                .icon("star")
                .color("info")
                .href("#/beta"),
        )
        .render_hook(
            "form.before",
            HookItem::banner("Maintenance")
                .description("Scheduled at midnight.")
                .icon("warning")
                .color("warning"),
        )
        .render_hook(
            "body.end",
            HookItem::text("Build 42").icon("code").color("gray"),
        )
        .render_hook(
            "infolist.after",
            HookItem::text("Admin note")
                .allow(|req: &Request| req.header("x-role") == Some("admin")),
        )
        .plugin(plugin);

    app::configure_with(panel)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .create()
}

#[test]
fn parts_and_hooks_match_protocol_lists() {
    assert_eq!(PARTS.len(), 22);
    assert!(PARTS.contains(&"tenantSwitcher"));

    let schema_path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../protocol/plugin.schema.json");
    if let Ok(raw) = std::fs::read_to_string(schema_path) {
        let schema: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(
            schema["properties"]["replaces"]["items"]["enum"],
            json!(PARTS)
        );
    }

    assert_eq!(HOOKS.len(), 24);
    for expected in [
        "topbar.start",
        "topbar.before-search",
        "topbar.after-search",
        "topbar.end",
        "sidebar.header",
        "sidebar.nav.start",
        "sidebar.nav.end",
        "sidebar.footer",
        "content.start",
        "content.end",
        "page.header.actions.before",
        "page.header.actions.after",
        "table.toolbar.start",
        "table.toolbar.end",
        "table.before",
        "table.after",
        "form.before",
        "form.after",
        "infolist.before",
        "infolist.after",
        "body.start",
        "body.end",
        "auth.login.before",
        "auth.login.after",
    ] {
        assert!(HOOKS.contains(&expected), "missing hook {expected}");
    }
}

#[laravel::test(app = empty_panel_app)]
async fn empty_topbar_actions_and_hooks_are_omitted(app: Application) {
    let body: Value = app.get("/admin/api/panel").await.json();
    let obj = body.as_object().unwrap();
    assert!(!obj.contains_key("topbarActions"), "{body}");
    assert!(!obj.contains_key("hooks"), "{body}");
    assert!(obj["plugins"][0].get("hooks").is_none());
}

#[laravel::test(app = rich_panel_app)]
async fn rich_links_and_plugin_hooks_serialize_cleanly(app: Application) {
    let body: Value = app.get("/admin/api/panel").await.json();

    assert_eq!(
        body["links"][0],
        json!({ "label": "Plain", "href": "/plain", "icon": "", "post": false })
    );
    assert_eq!(
        body["links"][1],
        json!({
            "label": "Docs",
            "href": "https://larakit.com",
            "icon": "book",
            "post": false,
            "color": "indigo",
            "variant": "outline",
            "size": "sm",
            "badge": "New",
            "badgeColor": "success"
        })
    );
    assert_eq!(
        body["links"][2],
        json!({
            "label": "Alerts",
            "href": "/alerts",
            "icon": "bell",
            "post": true,
            "variant": "ghost",
            "iconOnly": true
        })
    );
    assert_eq!(body["links"][3]["variant"], "solid");
    assert_eq!(body["links"][4]["variant"], "soft");
    assert_eq!(body["links"][5]["variant"], "link");

    assert_eq!(
        body["plugins"][0]["hooks"],
        json!(["topbar.start", "content.end", "auth.login.after"])
    );
}

#[laravel::test(app = rich_panel_app)]
async fn topbar_actions_panel_filtering_permissions_and_execution(app: Application) {
    // Non-admin does not see `gated`, sees `ping` and `feedback`.
    let body: Value = app.get("/admin/api/panel").await.json();
    let names: Vec<_> = body["topbarActions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["ping", "feedback"]);
    assert_eq!(body["topbarActions"][0]["color"], "primary");
    assert_eq!(body["topbarActions"][0]["variant"], "soft");
    assert_eq!(body["topbarActions"][0]["size"], "sm");
    assert_eq!(body["topbarActions"][1]["form"][0]["key"], "note");

    // Admin sees `gated` too.
    let admin_body: Value = app
        .get("/admin/api/panel")
        .header("x-role", "admin")
        .await
        .json();
    let admin_names: Vec<_> = admin_body["topbarActions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(admin_names, vec!["ping", "feedback", "gated"]);

    // When all permissions are denied, `topbarActions` is omitted completely.
    let denied_body: Value = app
        .get("/admin/api/panel")
        .header("x-deny-all", "1")
        .await
        .json();
    assert!(denied_body.get("topbarActions").is_none(), "{denied_body}");

    // Normal action execution.
    let res = app
        .post("/admin/api/topbar/actions/ping")
        .json(json!({}))
        .await;
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.json()["message"], "pong");

    // Ask action validation + execution.
    let bad = app
        .post("/admin/api/topbar/actions/feedback")
        .json(json!({ "note": "" }))
        .await;
    assert_eq!(bad.status().as_u16(), 422);

    let ok = app
        .post("/admin/api/topbar/actions/feedback")
        .header("x-user", "ada")
        .json(json!({ "note": "great" }))
        .await;
    assert_eq!(ok.status().as_u16(), 200);
    assert_eq!(ok.json()["message"], "ada: great");

    // Permission check (403) and authorize check (403) and unknown (404).
    let forbidden_perm = app
        .post("/admin/api/topbar/actions/ping")
        .header("x-deny-perm", "topbar.action.ping")
        .json(json!({}))
        .await;
    assert_eq!(forbidden_perm.status().as_u16(), 403);

    let forbidden_auth = app
        .post("/admin/api/topbar/actions/gated")
        .json(json!({}))
        .await;
    assert_eq!(forbidden_auth.status().as_u16(), 403);

    let ok_auth = app
        .post("/admin/api/topbar/actions/gated")
        .header("x-role", "admin")
        .json(json!({}))
        .await;
    assert_eq!(ok_auth.status().as_u16(), 200);

    let missing = app
        .post("/admin/api/topbar/actions/nope")
        .json(json!({}))
        .await;
    assert_eq!(missing.status().as_u16(), 404);
}

#[laravel::test(app = rich_panel_app)]
async fn render_hooks_payload_permissions_and_action_routes(app: Application) {
    let body: Value = app.get("/admin/api/panel").await.json();
    let hooks = body["hooks"].as_object().unwrap();

    assert_eq!(
        hooks["topbar.start"][0],
        json!({
            "type": "button",
            "label": "Status",
            "href": "/status",
            "icon": "check",
            "color": "success",
            "variant": "soft",
            "size": "xs",
            "badge": "OK",
            "badgeColor": "success"
        })
    );
    assert_eq!(
        hooks["topbar.end"][0],
        json!({
            "type": "button",
            "label": "Refresh",
            "href": "/refresh",
            "icon": "refresh",
            "iconOnly": true,
            "post": true
        })
    );
    assert_eq!(hooks["page.header.actions.after"][0]["type"], "action");
    assert_eq!(
        hooks["page.header.actions.after"][0]["action"]["name"],
        "deploy"
    );
    assert_eq!(
        hooks["table.toolbar.end"][0]["action"]["form"][0]["key"],
        "note"
    );
    assert_eq!(
        hooks["content.start"][0],
        json!({
            "type": "badge",
            "label": "Beta",
            "icon": "star",
            "color": "info",
            "href": "#/beta"
        })
    );
    assert_eq!(
        hooks["form.before"][0],
        json!({
            "type": "banner",
            "title": "Maintenance",
            "description": "Scheduled at midnight.",
            "icon": "warning",
            "color": "warning"
        })
    );
    assert_eq!(
        hooks["body.end"][0],
        json!({
            "type": "text",
            "text": "Build 42",
            "icon": "code",
            "color": "gray"
        })
    );
    // Filtered-out slots are omitted when empty for this visitor.
    assert!(!hooks.contains_key("sidebar.footer"));
    assert!(!hooks.contains_key("infolist.after"));

    // Admin sees filtered slots.
    let admin_body: Value = app
        .get("/admin/api/panel")
        .header("x-role", "admin")
        .await
        .json();
    let admin_hooks = admin_body["hooks"].as_object().unwrap();
    assert_eq!(
        admin_hooks["sidebar.footer"][0]["action"]["name"],
        "secret-hook"
    );
    assert_eq!(admin_hooks["infolist.after"][0]["text"], "Admin note");

    // Permission filtering for hook.action.{name}.
    let denied_deploy: Value = app
        .get("/admin/api/panel")
        .header("x-deny-perm", "hook.action.deploy")
        .await
        .json();
    assert!(
        denied_deploy["hooks"]
            .get("page.header.actions.after")
            .is_none(),
        "{denied_deploy}"
    );

    // Execute normal hook action.
    let deploy_res = app
        .post("/admin/api/hooks/actions/deploy")
        .json(json!({}))
        .await;
    assert_eq!(deploy_res.status().as_u16(), 200);
    assert_eq!(deploy_res.json()["message"], "deployed");

    // Execute Ask hook action.
    let bad_announce = app
        .post("/admin/api/hooks/actions/announce")
        .json(json!({ "note": "" }))
        .await;
    assert_eq!(bad_announce.status().as_u16(), 422);

    let ok_announce = app
        .post("/admin/api/hooks/actions/announce")
        .json(json!({ "note": "v2 live" }))
        .await;
    assert_eq!(ok_announce.status().as_u16(), 200);
    assert_eq!(ok_announce.json()["message"], "Announced: v2 live");

    // Enforce hook.action.{name} permission and HookItem::allow.
    let forbidden_perm = app
        .post("/admin/api/hooks/actions/deploy")
        .header("x-deny-perm", "hook.action.deploy")
        .json(json!({}))
        .await;
    assert_eq!(forbidden_perm.status().as_u16(), 403);

    let forbidden_allow = app
        .post("/admin/api/hooks/actions/secret-hook")
        .json(json!({}))
        .await;
    assert_eq!(forbidden_allow.status().as_u16(), 403);

    let ok_allow = app
        .post("/admin/api/hooks/actions/secret-hook")
        .header("x-role", "admin")
        .json(json!({}))
        .await;
    assert_eq!(ok_allow.status().as_u16(), 200);

    let missing = app
        .post("/admin/api/hooks/actions/missing")
        .json(json!({}))
        .await;
    assert_eq!(missing.status().as_u16(), 404);
}

#[test]
fn panel_permissions_register_topbar_and_hook_actions() {
    let panel = Panel::new("Test", "/admin", |_| true)
        .topbar_action(Action::new("sync", "Sync", |_: ()| async {
            Ok(String::new())
        }))
        .render_hook(
            "topbar.start",
            HookItem::action(Action::new("purge", "Purge", |_: ()| async {
                Ok(String::new())
            })),
        );
    let perms = panel.permissions();
    assert!(
        perms
            .iter()
            .any(|p| p.name == "topbar.action.sync" && p.label == "Sync" && p.group == "Topbar")
    );
    assert!(
        perms
            .iter()
            .any(|p| p.name == "hook.action.purge" && p.label == "Purge" && p.group == "Hooks")
    );
}

#[test]
fn validation_catches_invalid_links_hooks_actions_and_plugin_manifests() {
    let base = || Panel::new("Test", "/admin", |_| true);
    let act = |name: &'static str| Action::new(name, "Run", |_: ()| async { Ok(String::new()) });

    // Rich Link validation errors.
    for (label, bad_link) in [
        ("color", Link::new("X", "/x").color("neon")),
        ("variant", Link::new("X", "/x").variant("rounded")),
        ("size", Link::new("X", "/x").size("xxl")),
        (
            "badge color",
            Link::new("X", "/x").badge("1").badge_color("neon"),
        ),
        ("shows only its icon", Link::new("X", "/x").icon_only()),
    ] {
        let err = base().links([bad_link]).check().unwrap_err();
        assert!(err.contains(label), "{label}: {err}");
    }

    // Hook name & item validation errors.
    assert!(
        base()
            .render_hook("unknown.slot", HookItem::text("hi"))
            .check()
            .unwrap_err()
            .contains("unknown render hook")
    );

    assert!(
        base()
            .render_hook("topbar.start", HookItem::action(act("dup")))
            .render_hook("content.end", HookItem::action(act("dup")))
            .check()
            .unwrap_err()
            .contains("two actions named \"dup\"")
    );

    assert!(
        base()
            .topbar_action(act("same"))
            .topbar_action(act("same"))
            .check()
            .unwrap_err()
            .contains("unique name")
    );

    for (needle, item) in [
        ("needs a label", HookItem::from(HookItem::button("", "/x"))),
        (
            "starts with",
            HookItem::from(HookItem::button("X", "javascript:x")),
        ),
        (
            "post",
            HookItem::from(HookItem::button("X", "https://example.com").post()),
        ),
        (
            "color",
            HookItem::from(HookItem::button("X", "/x").color("neon")),
        ),
        (
            "variant",
            HookItem::from(HookItem::button("X", "/x").variant("flat")),
        ),
        (
            "size",
            HookItem::from(HookItem::button("X", "/x").size("giant")),
        ),
        (
            "badge color",
            HookItem::from(HookItem::button("X", "/x").badge_color("neon")),
        ),
        (
            "only its icon",
            HookItem::from(HookItem::button("X", "/x").icon_only()),
        ),
        (
            "unknown icon",
            HookItem::from(HookItem::button("X", "/x").icon("nope")),
        ),
        ("needs a label", HookItem::badge("")),
        ("starts with", HookItem::badge("v1").href("javascript:bad")),
        ("color", HookItem::badge("v1").color("neon")),
        ("needs a title", HookItem::banner("")),
        ("color", HookItem::banner("Hi").color("neon")),
        ("needs content", HookItem::text("")),
        ("unknown icon", HookItem::text("Hi").icon("nope")),
        ("color", HookItem::text("Hi").color("neon")),
        ("color", HookItem::action(act("bad-color").color("neon"))),
    ] {
        let err = base()
            .render_hook("topbar.start", item)
            .check()
            .unwrap_err();
        assert!(err.contains(needle), "{needle}: {err}");
    }

    // Hook action with invalid Ask form field is rejected.
    let bad_ask = Action::ask(
        "bad-form",
        "Bad",
        [larakit::hidden_field("secret", nothing)],
        |_: (), _: NoteInput| async { Ok(String::new()) },
    );
    assert!(
        base()
            .render_hook("topbar.start", HookItem::action(bad_ask))
            .check()
            .unwrap_err()
            .contains("hidden")
    );

    // Plugin manifest hooks validation.
    let no_script = Plugin::new(
        r#"{"id":"p","name":"P","version":"1","protocol":1,"languages":["rust"],"hooks":["topbar.start"]}"#,
    );
    assert!(
        base()
            .plugin(no_script)
            .check()
            .unwrap_err()
            .contains("but no ui")
    );

    let bad_hook = Plugin::new(
        r#"{"id":"p","name":"P","version":"1","protocol":1,"languages":["rust"],"ui":"ui","hooks":["bad.hook"]}"#,
    );
    assert!(
        base()
            .plugin(bad_hook)
            .check()
            .unwrap_err()
            .contains("not a render hook")
    );

    let dup_hook = Plugin::new(
        r#"{"id":"p","name":"P","version":"1","protocol":1,"languages":["rust"],"ui":"ui","hooks":["topbar.start","topbar.start"]}"#,
    );
    assert!(
        base()
            .plugin(dup_hook)
            .check()
            .unwrap_err()
            .contains("twice")
    );
}

fn sync(answer: &'static str) -> HookItem {
    HookItem::action(Action::new("sync", "Sync", move |_: ()| async move {
        Ok(answer.to_owned())
    }))
}

const SSO: &str =
    r#"{"id":"sso","name":"SSO","version":"1.0.0","protocol":1,"languages":["rust"]}"#;

fn plugin_items_panel() -> Panel {
    // The plugins come first here: their items still go after the panel's own.
    Panel::new("Joined", "/admin", |_| true)
        .plugin(
            Plugin::new(r#"{"id":"first","name":"First","version":"1.0.0","protocol":1,"languages":["rust"]}"#)
                .render_hook("topbar.end", HookItem::text("b")),
        )
        .plugin(
            Plugin::new(r#"{"id":"second","name":"Second","version":"1.0.0","protocol":1,"languages":["rust"]}"#)
                .render_hook("topbar.end", HookItem::text("c"))
                .render_hook("body.end", sync("Synced")),
        )
        .render_hook("topbar.end", HookItem::text("a"))
}

fn plugin_items_app() -> Application {
    app::configure_with(plugin_items_panel())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .create()
}

#[laravel::test(app = plugin_items_app)]
async fn plugin_hook_items_join_the_panels(app: Application) {
    let body: Value = app.get("/admin/api/panel").await.json();
    let texts: Vec<_> = body["hooks"]["topbar.end"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["text"].as_str().unwrap())
        .collect();
    assert_eq!(texts, ["a", "b", "c"]);
    assert!(
        plugin_items_panel()
            .permissions()
            .iter()
            .any(|p| p.name == "hook.action.sync")
    );
    let res = app
        .post("/admin/api/hooks/actions/sync")
        .json(json!({}))
        .await;
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.json()["message"], "Synced");
}

fn refusable_plugin_app() -> Application {
    let item = sync("Synced").allow(|req: &Request| req.header("x-role") != Some("guest"));
    let panel = Panel::new("Refusable", "/admin", |_| true)
        .can(|req, perm| req.header("x-deny-perm") != Some(perm))
        .plugin(Plugin::new(SSO).render_hook("body.end", item));
    app::configure_with(panel)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .create()
}

/// Checks that the plugin's action is there and runs, and that a request with the header is refused it.
async fn assert_sync_refused_with(app: &Application, header: &'static str, value: &'static str) {
    let shown: Value = app.get("/admin/api/panel").await.json();
    assert_eq!(shown["hooks"]["body.end"][0]["action"]["name"], "sync");
    let ran = app
        .post("/admin/api/hooks/actions/sync")
        .json(json!({}))
        .await;
    assert_eq!(ran.status().as_u16(), 200);

    let hidden = app.get("/admin/api/panel").header(header, value).await;
    assert_eq!(hidden.status().as_u16(), 200);
    let hidden: Value = hidden.json();
    assert!(hidden["hooks"].get("body.end").is_none(), "{hidden}");
    let refused = app
        .post("/admin/api/hooks/actions/sync")
        .header(header, value)
        .json(json!({}))
        .await;
    assert_eq!(refused.status().as_u16(), 403);
}

#[laravel::test(app = refusable_plugin_app)]
async fn plugin_hook_action_is_refused_by_its_allow(app: Application) {
    assert_sync_refused_with(&app, "x-role", "guest").await;
}

#[laravel::test(app = refusable_plugin_app)]
async fn plugin_hook_action_is_refused_by_its_permission(app: Application) {
    assert_sync_refused_with(&app, "x-deny-perm", "hook.action.sync").await;
}

#[test]
fn plugin_hook_items_are_checked() {
    let sso = || Plugin::new(SSO);
    for (plugin, want) in [
        (
            sso().render_hook("not.a.hook", HookItem::text("hi")),
            r#"larakit: plugin sso: unknown render hook "not.a.hook""#,
        ),
        (
            sso().render_hook("topbar.end", HookItem::text("hi").icon("nope")),
            r#"larakit: plugin sso: unknown icon "nope""#,
        ),
        (
            sso()
                .render_hook("topbar.end", HookItem::text("hi"))
                .render_hook("topbar.end", HookItem::text("hi").icon("nope")),
            r#"larakit: plugin sso: unknown icon "nope""#,
        ),
        (
            sso().render_hook("topbar.end", sync("")),
            r#"larakit: plugin sso: render hooks have two actions named "sync""#,
        ),
    ] {
        let err = Panel::new("Test", "/admin", |_| true)
            .render_hook("body.end", sync(""))
            .plugin(plugin)
            .check()
            .unwrap_err();
        assert!(err.starts_with(want), "{err}, want {want}");
    }
}

#[test]
fn login_hooks_take_no_action() {
    let panel = || Panel::new("Test", "/admin", |_| true);
    for hook in ["auth.login.before", "auth.login.after"] {
        let problem =
            format!("hook {hook:?} can't have an action, since nobody is signed in there");
        assert_eq!(
            panel().render_hook(hook, sync("")).check().unwrap_err(),
            format!("larakit: {problem}")
        );
        assert_eq!(
            panel()
                .plugin(Plugin::new(SSO).render_hook(hook, sync("")))
                .check()
                .unwrap_err(),
            format!("larakit: plugin sso: {problem}")
        );
    }
}

#[test]
fn login_hooks_without_sign_in_pages() {
    let panel = || {
        Panel::new("Test", "/admin", |_| true)
            .icon("example", "M4 4h16v16H4z")
            .plugin(sso::sso("example"))
    };
    panel().auth(larakit::app_auth("/login")).check().unwrap();
    panel().check().unwrap();
    sso::sso("").check().unwrap();
}

#[test]
fn no_password_checks() {
    const NO_BUTTON: &str = "larakit: plugin sso: it turns passwords off, so it needs a button of its own at auth.login.before or auth.login.after, or one of them in the hooks of larakit.json";
    const NO_PAGES: &str = "larakit: plugin sso: it turns passwords off, which needs a panel with sign-in pages of its own";
    const DRAWS_BEFORE: &str = r#"{"id":"sso","name":"SSO","version":"1","protocol":1,"languages":["rust"],"ui":"ui","hooks":["auth.login.before"]}"#;
    const DRAWS_AFTER: &str = r#"{"id":"sso","name":"SSO","version":"1","protocol":1,"languages":["rust"],"ui":"ui","hooks":["auth.login.after"]}"#;
    const DRAWS_ELSEWHERE: &str = r#"{"id":"sso","name":"SSO","version":"1","protocol":1,"languages":["rust"],"ui":"ui","hooks":["topbar.end"]}"#;
    let button = || HookItem::button("Sign in with Example", "/auth/example/redirect");
    let sso = || Plugin::new(SSO).no_password();
    let own = |panel: Panel| panel.auth(larakit::auth::<Member>());
    let app = |panel: Panel| panel.auth(larakit::app_auth("/login"));
    let none = |panel: Panel| panel;
    type SignIn<'a> = &'a dyn Fn(Panel) -> Panel;
    // What Panel::check says, then what Plugin::check says: None when the plugin is fine.
    for (name, plugin, auth, want, alone) in [
        (
            "a button before",
            sso().render_hook("auth.login.before", button()),
            &own as SignIn,
            None,
            None,
        ),
        (
            "a button after",
            sso()
                .render_hook("auth.login.after", HookItem::text("or"))
                .render_hook("auth.login.after", button()),
            &own,
            None,
            None,
        ),
        (
            "draws before",
            Plugin::new(DRAWS_BEFORE).no_password(),
            &own,
            None,
            None,
        ),
        (
            "draws after",
            Plugin::new(DRAWS_AFTER).no_password(),
            &own,
            None,
            None,
        ),
        ("nothing", sso(), &own, Some(NO_BUTTON), Some(NO_BUTTON)),
        (
            "a badge",
            sso().render_hook(
                "auth.login.after",
                HookItem::badge("Example").href("/auth/example/redirect"),
            ),
            &own,
            Some(NO_BUTTON),
            Some(NO_BUTTON),
        ),
        (
            "a banner",
            sso().render_hook("auth.login.after", HookItem::banner("Example")),
            &own,
            Some(NO_BUTTON),
            Some(NO_BUTTON),
        ),
        (
            "a text",
            sso().render_hook("auth.login.after", HookItem::text("Example")),
            &own,
            Some(NO_BUTTON),
            Some(NO_BUTTON),
        ),
        (
            "a button elsewhere",
            sso().render_hook("topbar.end", button()),
            &own,
            Some(NO_BUTTON),
            Some(NO_BUTTON),
        ),
        (
            "draws elsewhere",
            Plugin::new(DRAWS_ELSEWHERE).no_password(),
            &own,
            Some(NO_BUTTON),
            Some(NO_BUTTON),
        ),
        (
            "the application's page",
            sso().render_hook("auth.login.after", button()),
            &app,
            Some(NO_PAGES),
            None,
        ),
        (
            "no sign-in",
            sso().render_hook("auth.login.after", button()),
            &none,
            Some(NO_PAGES),
            None,
        ),
    ] {
        // The buttons of the panel and of another plugin are there in every case, and never count.
        let other = Plugin::new(
            r#"{"id":"other","name":"Other","version":"1","protocol":1,"languages":["rust"]}"#,
        )
        .render_hook("auth.login.after", button());
        let panel = auth(Panel::new("Test", "/admin", |_| true))
            .render_hook("auth.login.after", button())
            .plugin(other)
            .plugin(plugin.clone());
        assert_eq!(panel.check().err().as_deref(), want, "{name}: Panel::check");
        assert_eq!(
            plugin.check().err().as_deref(),
            alone,
            "{name}: Plugin::check"
        );
    }
}
