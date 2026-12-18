#[path = "../tests/testapp/app.rs"]
mod app;

use larakit::action::{Action, Bulk};
use larakit::{
    Choice, Page, Panel, Point, Resource, Role, Roles, Series, Stat, Tenant, area_chart,
    area_series, area_series_with_request, custom_widget_with_request, delete_role_for_tenant,
    give_role_for_tenant, list_roles_for_tenant, list_with_request, nothing, pie_chart,
    pie_chart_with_request, roles_of_for_tenant, save_role_for_tenant, select_filter,
    stats_with_request, take_role_for_tenant, tenant, tenant_id, text, text_input, widget_filter,
};
use laravel::http::Request;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

struct Pages;

impl laravel::inertia::Middleware for Pages {}

/// Inertia's middleware in the web group, as a new Laravel app has it, so the plugin's page can be visited.
fn with_inertia(middleware: &mut laravel::http::MiddlewareConfig) {
    middleware.web(|web| {
        web.append(laravel::inertia::middleware(Pages));
    });
}

fn database() -> String {
    std::env::var("LARAKIT_TEST_DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".into())
}

fn disabled_tenancy_app() -> Application {
    app::configure(|_| true)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

fn tenant_resolver(req: Request) -> std::future::Ready<laravel::Result<Vec<Tenant>>> {
    let user = req.header("x-user").unwrap_or("alice");
    let tenants = match user {
        "alice" | "root" => vec![
            Tenant::new("acme", "Acme Corp")
                .slug("acme")
                .color("primary"),
            Tenant::new("beta", "Beta Labs").avatar("/img/beta.png"),
        ],
        "bob" => vec![Tenant::new("beta", "Beta Labs")],
        "nobody" => vec![],
        _ => vec![],
    };
    std::future::ready(Ok(tenants))
}

fn tenanted_roles_app() -> Application {
    let roles =
        Roles::new(|req: Request| async move { Ok(req.header("x-user").map(str::to_owned)) })
            .super_admins(["root"]);

    let posts = Resource::new("posts", "Posts", app::Post::query)
        .columns([text("title", "Title", |p: &app::Post| p.title.clone())])
        .navigation_badge_with_request(|req| {
            let tid = tenant_id(req).unwrap_or("none").to_owned();
            async move {
                Ok(match tid.as_str() {
                    "acme" => 3,
                    "beta" => 9,
                    _ => 0,
                })
            }
        });

    let plugin = larakit::Plugin::new(
        r#"{"id":"tenant-info","name":"Tenant Info","version":"0.1.0","protocol":1,"languages":["rust"],"ui":"ui","widgets":["average"],"pages":["ctx"]}"#,
    )
    .page(
        Page::new("ctx", "Context").load_with_request(|req| {
            let active = tenant(req).cloned();
            async move {
                Ok(json!({
                    "tenantId": active.as_ref().map(|t| t.id.as_str()),
                    "tenantName": active.as_ref().map(|t| t.name.as_str()),
                }))
            }
        }),
    );

    let panel = Panel::new("Tenanted", "/admin", |_| true)
        .tenancy(tenant_resolver)
        .roles(roles)
        .roles_screen()
        .screen(posts)
        .plugin(plugin)
        .dashboard([
            stats_with_request("summary", "Summary", |req| {
                let tid = tenant_id(req).map(str::to_owned);
                let status = widget_filter(req, "status");
                async move {
                    Ok(vec![Stat::new(
                        "Context",
                        format!(
                            "{}:{}",
                            tid.as_deref().unwrap_or("none"),
                            status.as_deref().unwrap_or("all")
                        ),
                    )])
                }
            })
            .empty("Nothing to show")
            .assistive("Tenant-scoped summary stats")
            .defer_filters(true)
            .filters([select_filter(
                "status",
                "Status",
                app::Post::status,
                [
                    Choice::new("draft", "Draft"),
                    Choice::new("published", "Published"),
                ],
            )]),
            pie_chart("by-status-pie", "By status", || async {
                Ok(vec![Point::new("Draft", 4), Point::new("Published", 6)])
            }),
            pie_chart_with_request("negative-pie", "Bad pie", |_| async {
                Ok(vec![Point::new("Oops", -1)])
            }),
            area_chart("daily-area", "Daily area", || async {
                Ok(vec![Point::new("Mon", 2), Point::new("Tue", 5)])
            }),
            area_series_with_request("traffic-area", "Traffic", |req| {
                let region = widget_filter(req, "region").unwrap_or_else(|| "all".into());
                async move {
                    let mult = if region == "eu" { 2 } else { 1 };
                    Ok((
                        vec!["Mon".into(), "Tue".into()],
                        vec![
                            Series::new("Web", [10 * mult, 20 * mult]),
                            Series::new("API", [5 * mult, 15 * mult]),
                        ],
                    ))
                }
            })
            .stacked(true),
            area_series("plain-area-series", "Plain Area Series", || async {
                Ok((
                    vec!["W1".into(), "W2".into()],
                    vec![Series::new("Signups", [3, 7])],
                ))
            }),
            list_with_request(
                "filtered-posts",
                "Filtered posts",
                5,
                |req| {
                    let q = app::Post::query().order_by(app::Post::id.asc());
                    match widget_filter(req, "status") {
                        Some(status) => q.filter(app::Post::status.eq(status)),
                        None => q,
                    }
                },
                [text("title", "Title", |p: &app::Post| p.title.clone())],
            ),
            custom_widget_with_request("tenant-info/average", "req-custom", "Req Custom", |req| {
                let tid = tenant_id(req).map(str::to_owned);
                async move { Ok(json!({ "tenant": tid })) }
            }),
        ]);

    app::configure_with(panel)
        .with_middleware(|middleware, _| with_inertia(middleware))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

fn request_aware_closures_app() -> Application {
    let posts = Resource::new("posts", "Posts", app::Post::query)
        .columns([text("title", "Title", |p: &app::Post| p.title.clone())])
        .form_with_request(
            [
                text_input("title", "Title", |p: &app::Post| p.title.clone()),
                text_input("status", "Status", |p: &app::Post| p.status.clone()),
            ],
            |req, input: app::PostInput| {
                let tid = tenant_id(req).unwrap_or("global").to_owned();
                async move {
                    laravel::model::create!(app::Post {
                        credits: laravel::db::Json(Vec::new()),
                        user_id: 1,
                        title: format!("[{tid}] {}", input.title),
                        status: input.status,
                        note: String::new(),
                        group: String::new(),
                        rating: "0",
                        category: String::new(),
                        tags: None,
                        featured: false,
                        priority: 0,
                        visibility: "everyone",
                        layout: "narrow",
                        publish_on: None,
                        remind_at: None,
                        code: String::new(),
                        internal: String::new(),
                        cover: String::new(),
                    })
                    .await
                }
            },
            |req, mut post, input: app::PostInput| {
                let tid = tenant_id(req).unwrap_or("global").to_owned();
                async move {
                    laravel::model::update!(post {
                        title: format!("[{tid}] {}", input.title),
                        status: input.status,
                    })
                    .await?;
                    Ok(post)
                }
            },
        )
        .actions([
            Action::new_with_request("ping", "Ping", |req, post: app::Post| {
                let tid = tenant_id(req).unwrap_or("none").to_owned();
                async move { Ok(format!("{}@{tid}", post.title)) }
            }),
            Action::ask_with_request(
                "note",
                "Note",
                [text_input("text", "Note", nothing::<()>).required()],
                |req, post: app::Post, input: app::NoteInput| {
                    let tid = tenant_id(req).unwrap_or("none").to_owned();
                    async move { Ok(format!("{}:{}@{tid}", post.title, input.text)) }
                },
            ),
        ])
        .bulk_actions([Bulk::new_with_request(
            "tag-tenant",
            "Tag tenant",
            |req, items: Vec<app::Post>| {
                let tid = tenant_id(req).unwrap_or("none").to_owned();
                async move { Ok(format!("{}@{tid}", items.len())) }
            },
        )]);

    let panel = Panel::new("Actions", "/admin", |_| true)
        .tenancy(tenant_resolver)
        .screen(posts);

    app::configure_with(panel)
        .with_middleware(|middleware, _| with_inertia(middleware))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

#[laravel::test(app = disabled_tenancy_app)]
async fn panel_omits_tenancy_and_roles_screen_when_disabled(app: Application) {
    let panel: Value = app.get("/admin/api/panel").await.json();
    assert!(
        panel.get("tenancy").is_none(),
        "tenancy key must be omitted when disabled: {panel}"
    );
    let resources = panel["resources"].as_array().unwrap();
    assert!(
        !resources.iter().any(|r| r["name"] == "roles"),
        "roles screen must be strictly opt-in"
    );
    assert_eq!(app.get("/admin/api/roles").await.status().as_u16(), 404);
    // Existing dashboard widgets omit new optional fields unless set.
    let w0 = &panel["dashboard"][0];
    assert!(w0.get("empty").is_none());
    assert!(w0.get("filters").is_none());
    assert!(w0.get("deferFilters").is_none());
    assert!(w0.get("assistive").is_none());
    assert!(w0.get("stacked").is_none());
}

#[laravel::test(app = tenanted_roles_app)]
async fn tenancy_resolution_headers_and_panel_payload(app: Application) {
    // Omitted header selects first allowed tenant ("acme") for alice.
    let panel: Value = app
        .get("/admin/api/panel")
        .header("x-user", "root")
        .await
        .json();
    assert_eq!(panel["tenancy"]["enabled"], true);
    assert_eq!(panel["tenancy"]["active"], "acme");
    let tenants = panel["tenancy"]["tenants"].as_array().unwrap();
    assert_eq!(tenants.len(), 2);
    assert_eq!(tenants[0]["id"], "acme");
    assert_eq!(tenants[0]["slug"], "acme");
    assert_eq!(tenants[0]["color"], "primary");
    assert!(tenants[0].get("avatar").is_none());
    assert_eq!(tenants[1]["id"], "beta");
    assert_eq!(tenants[1]["avatar"], "/img/beta.png");
    assert!(tenants[1].get("slug").is_none());

    // The switcher's choice, kept in the session, selects "beta".
    let panel_beta: Value = app
        .get("/admin/api/panel")
        .header("x-user", "root")
        .with_cookies_from(&in_tenant(&app, "root", "beta").await)
        .await
        .json();
    assert_eq!(panel_beta["tenancy"]["active"], "beta");

    // Unauthorized or unknown tenant can't be chosen: 403 JSON error.
    let denied = app
        .post("/admin/tenant")
        .header("x-user", "bob")
        .json(json!({ "tenant": "acme" }))
        .await;
    assert_eq!(denied.status().as_u16(), 403);
    let err_body: Value = denied.json();
    assert!(err_body["message"].as_str().is_some());

    // User with zero allowed tenants gets empty tenants and 403 if choosing one.
    let no_tenants: Value = app
        .get("/admin/api/panel")
        .header("x-user", "nobody")
        .await
        .json();
    assert_eq!(no_tenants["tenancy"]["enabled"], true);
    assert_eq!(no_tenants["tenancy"]["tenants"], json!([]));
    assert!(no_tenants["tenancy"].get("active").is_none());
    assert_eq!(
        app.post("/admin/tenant")
            .header("x-user", "nobody")
            .json(json!({ "tenant": "acme" }))
            .await
            .status()
            .as_u16(),
        403
    );
}

#[laravel::test(app = tenanted_roles_app)]
async fn tenant_scoped_roles_isolate_permissions(app: Application) {
    // Same role name ("editor") in two different tenants with different permissions.
    save_role_for_tenant(
        Some("acme"),
        &Role {
            name: "editor".into(),
            label: "Acme Editor".into(),
            permissions: vec!["posts.view".into(), "widget.summary".into()],
        },
    )
    .await
    .unwrap();
    save_role_for_tenant(
        Some("beta"),
        &Role {
            name: "editor".into(),
            label: "Beta Editor".into(),
            permissions: vec!["page.tenant-info/ctx".into()],
        },
    )
    .await
    .unwrap();

    give_role_for_tenant(Some("acme"), "alice", "editor")
        .await
        .unwrap();
    give_role_for_tenant(Some("beta"), "alice", "editor")
        .await
        .unwrap();

    assert_eq!(
        roles_of_for_tenant(Some("acme"), "alice").await.unwrap(),
        vec!["editor"]
    );
    assert_eq!(list_roles_for_tenant(Some("acme")).await.unwrap().len(), 1);
    assert_eq!(list_roles_for_tenant(Some("beta")).await.unwrap().len(), 1);

    // Under "acme", alice sees posts + widget.summary, NOT page.tenant-info/ctx.
    assert_eq!(
        app.get("/admin/api/posts")
            .header("x-user", "alice")
            .with_cookies_from(&in_tenant(&app, "alice", "acme").await)
            .await
            .status()
            .as_u16(),
        200
    );
    assert_eq!(
        app.get("/admin/tenant-info/ctx")
            .header("x-inertia", "true")
            .header("x-user", "alice")
            .with_cookies_from(&in_tenant(&app, "alice", "acme").await)
            .await
            .status()
            .as_u16(),
        403
    );

    // Under "beta", alice sees page.tenant-info/ctx, NOT posts.
    let ctx_page: Value = app
        .get("/admin/tenant-info/ctx")
        .header("x-inertia", "true")
        .header("x-user", "alice")
        .with_cookies_from(&in_tenant(&app, "alice", "beta").await)
        .await
        .json();
    assert_eq!(ctx_page["props"]["data"]["tenantId"], "beta");
    assert_eq!(ctx_page["props"]["data"]["tenantName"], "Beta Labs");
    assert_eq!(
        app.get("/admin/api/posts")
            .header("x-user", "alice")
            .with_cookies_from(&in_tenant(&app, "alice", "beta").await)
            .await
            .status()
            .as_u16(),
        403
    );

    // Taking/deleting in one tenant leaves the other tenant intact.
    take_role_for_tenant(Some("acme"), "alice", "editor")
        .await
        .unwrap();
    assert!(
        roles_of_for_tenant(Some("acme"), "alice")
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        roles_of_for_tenant(Some("beta"), "alice").await.unwrap(),
        vec!["editor"]
    );
    delete_role_for_tenant(Some("acme"), "editor")
        .await
        .unwrap();
    assert!(
        list_roles_for_tenant(Some("acme"))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(list_roles_for_tenant(Some("beta")).await.unwrap().len(), 1);
}

#[laravel::test(app = tenanted_roles_app)]
async fn roles_screen_crud_permissions_and_tenant_scoping(app: Application) {
    // Super admin sees roles screen in /api/panel and can list permissions.
    let panel: Value = app
        .get("/admin/api/panel")
        .header("x-user", "root")
        .await
        .json();
    let roles_res = panel["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "roles")
        .expect("roles screen present");
    assert_eq!(roles_res["canCreate"], true);
    let perm_options = roles_res["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == "permissions")
        .unwrap()["options"]
        .as_array()
        .unwrap();
    assert!(perm_options.iter().any(|o| o["value"] == "posts.view"));
    assert!(perm_options.iter().any(|o| o["value"] == "roles.view"));

    assert!(
        perm_options
            .iter()
            .any(|o| o["value"] == "roles.action.delete")
    );

    // Create role in "acme".
    let created = app
        .post("/admin/api/roles")
        .header("x-user", "root")
        .with_cookies_from(&in_tenant(&app, "root", "acme").await)
        .json(json!({
            "name": "reviewer",
            "label": "Reviewer",
            "permissions": ["posts.view", "roles.view"]
        }))
        .await;
    assert_eq!(created.status().as_u16(), 201);
    let acme_id = created.json()["id"].as_str().unwrap().to_owned();

    // Duplicate role name in same tenant fails with 422.
    assert_eq!(
        app.post("/admin/api/roles")
            .header("x-user", "root")
            .with_cookies_from(&in_tenant(&app, "root", "acme").await)
            .json(json!({ "name": "reviewer", "label": "Dup", "permissions": [] }))
            .await
            .status()
            .as_u16(),
        422
    );

    // Same role name in "beta" succeeds independently.
    let beta = app
        .post("/admin/api/roles")
        .header("x-user", "root")
        .with_cookies_from(&in_tenant(&app, "root", "beta").await)
        .json(
            json!({ "name": "reviewer", "label": "Beta Reviewer", "permissions": ["posts.view"] }),
        )
        .await;
    assert_eq!(beta.status().as_u16(), 201);
    let beta_id = beta.json()["id"].as_str().unwrap().to_owned();
    // A role of another tenant is not found.
    assert_eq!(
        app.get(format!("/admin/api/roles/{beta_id}"))
            .header("x-user", "root")
            .with_cookies_from(&in_tenant(&app, "root", "acme").await)
            .await
            .status()
            .as_u16(),
        404
    );

    // List in acme shows only acme's role.
    let list_acme: Value = app
        .get("/admin/api/roles?search=rev")
        .header("x-user", "root")
        .with_cookies_from(&in_tenant(&app, "root", "acme").await)
        .await
        .json();
    assert_eq!(list_acme["total"], 1);
    assert_eq!(list_acme["data"][0]["cells"]["label"], "Reviewer");

    // Show & update with optimistic lock check.
    let shown: Value = app
        .get(format!("/admin/api/roles/{acme_id}"))
        .header("x-user", "root")
        .with_cookies_from(&in_tenant(&app, "root", "acme").await)
        .await
        .json();
    let version = shown["version"].as_str().unwrap().to_owned();
    assert_eq!(shown["values"]["label"], "Reviewer");

    // Stale version returns 409.
    assert_eq!(
        app.put(format!("/admin/api/roles/{acme_id}"))
            .header("x-user", "root")
            .with_cookies_from(&in_tenant(&app, "root", "acme").await)
            .header("X-Larakit-Version", "stale-version")
            .json(json!({ "label": "Updated", "permissions": ["posts.view"] }))
            .await
            .status()
            .as_u16(),
        409
    );

    // Valid version updates cleanly.
    let updated = app
        .put(format!("/admin/api/roles/{acme_id}"))
        .header("x-user", "root")
        .with_cookies_from(&in_tenant(&app, "root", "acme").await)
        .header("X-Larakit-Version", &version)
        .json(json!({
            "label": "Senior Reviewer",
            "permissions": ["posts.view", "widget.summary"]
        }))
        .await;
    assert_eq!(updated.status().as_u16(), 200);

    let after: Value = app
        .get(format!("/admin/api/roles/{acme_id}"))
        .header("x-user", "root")
        .with_cookies_from(&in_tenant(&app, "root", "acme").await)
        .await
        .json();
    assert_eq!(after["values"]["label"], "Senior Reviewer");
    assert_eq!(
        after["values"]["permissions"],
        json!(["posts.view", "widget.summary"])
    );

    // Delete in acme does not delete beta's reviewer.
    assert_eq!(
        app.post(format!("/admin/api/roles/{acme_id}/actions/delete"))
            .header("x-user", "root")
            .with_cookies_from(&in_tenant(&app, "root", "acme").await)
            .json(json!({}))
            .await
            .status()
            .as_u16(),
        200
    );
    assert_eq!(
        app.get(format!("/admin/api/roles/{acme_id}"))
            .header("x-user", "root")
            .with_cookies_from(&in_tenant(&app, "root", "acme").await)
            .await
            .status()
            .as_u16(),
        404
    );
    assert_eq!(
        app.get(format!("/admin/api/roles/{beta_id}"))
            .header("x-user", "root")
            .with_cookies_from(&in_tenant(&app, "root", "beta").await)
            .await
            .status()
            .as_u16(),
        200
    );

    // Bulk delete removes beta's reviewer.
    let bulk = app
        .post("/admin/api/roles/bulk/delete")
        .header("x-user", "root")
        .with_cookies_from(&in_tenant(&app, "root", "beta").await)
        .json(json!({ "ids": [beta_id] }))
        .await;
    assert_eq!(bulk.status().as_u16(), 200);
    assert_eq!(bulk.json()["message"], "1 deleted.");
}

#[laravel::test(app = tenanted_roles_app)]
async fn widget_upgrades_and_request_aware_closures(app: Application) {
    let panel: Value = app
        .get("/admin/api/panel")
        .header("x-user", "root")
        .await
        .json();
    let widgets = panel["dashboard"].as_array().unwrap();

    // Check widget metadata serialization and skip_serializing_if behavior.
    let summary = widgets.iter().find(|w| w["name"] == "summary").unwrap();
    assert_eq!(summary["empty"], "Nothing to show");
    assert_eq!(summary["assistive"], "Tenant-scoped summary stats");
    assert_eq!(summary["deferFilters"], true);
    assert_eq!(summary["filters"][0]["key"], "status");
    assert!(summary.get("stacked").is_none());

    let pie = widgets
        .iter()
        .find(|w| w["name"] == "by-status-pie")
        .unwrap();
    assert_eq!(pie["type"], "pie");
    assert!(pie.get("empty").is_none());
    assert!(pie.get("filters").is_none());
    assert!(pie.get("deferFilters").is_none());
    assert!(pie.get("assistive").is_none());

    let area = widgets
        .iter()
        .find(|w| w["name"] == "traffic-area")
        .unwrap();
    assert_eq!(area["type"], "area");
    assert_eq!(area["stacked"], true);

    // widget_filter via filter_<key> and JSON filters, plus active tenant in stats_with_request.
    let s1: Value = app
        .get("/admin/api/dashboard/summary?filter_status=published")
        .header("x-user", "root")
        .with_cookies_from(&in_tenant(&app, "root", "beta").await)
        .await
        .json();
    assert_eq!(s1["stats"][0]["value"], "beta:published");

    let s2: Value = app
        .get("/admin/api/dashboard/summary?filters=%7B%22status%22%3A%22draft%22%7D")
        .header("x-user", "root")
        .await
        .json();
    assert_eq!(s2["stats"][0]["value"], "acme:draft");

    // Pie & area chart data endpoints.
    let pie_data: Value = app
        .get("/admin/api/dashboard/by-status-pie")
        .header("x-user", "root")
        .await
        .json();
    assert_eq!(pie_data["points"][0]["label"], "Draft");
    assert_eq!(pie_data["points"][1]["value"], 6);

    // Negative pie chart value fails validation.
    assert_eq!(
        app.get("/admin/api/dashboard/negative-pie")
            .header("x-user", "root")
            .await
            .status()
            .as_u16(),
        500
    );

    let area_data: Value = app
        .get("/admin/api/dashboard/daily-area")
        .header("x-user", "root")
        .await
        .json();
    assert_eq!(area_data["points"][1]["value"], 5);

    let area_series_data: Value = app
        .get("/admin/api/dashboard/traffic-area?filter_region=eu")
        .header("x-user", "root")
        .await
        .json();
    assert_eq!(area_series_data["labels"], json!(["Mon", "Tue"]));
    assert_eq!(area_series_data["series"][0]["values"], json!([20, 40]));

    let plain_series: Value = app
        .get("/admin/api/dashboard/plain-area-series")
        .header("x-user", "root")
        .await
        .json();
    assert_eq!(plain_series["series"][0]["values"], json!([3, 7]));

    // list_with_request respects widget_filter.
    let list_data: Value = app
        .get("/admin/api/dashboard/filtered-posts?filter_status=published")
        .header("x-user", "root")
        .await
        .json();
    assert_eq!(list_data["rows"].as_array().unwrap().len(), 5);

    // custom_widget_with_request receives tenant.
    let custom_data: Value = app
        .get("/admin/api/dashboard/req-custom")
        .header("x-user", "root")
        .with_cookies_from(&in_tenant(&app, "root", "beta").await)
        .await
        .json();
    assert_eq!(custom_data["tenant"], "beta");

    // Resource::navigation_badge_with_request scopes badge by active tenant.
    let badges_acme: Value = app
        .get("/admin/api/badges")
        .header("x-user", "root")
        .with_cookies_from(&in_tenant(&app, "root", "acme").await)
        .await
        .json();
    assert_eq!(badges_acme["badges"]["posts"], 3);

    let badges_beta: Value = app
        .get("/admin/api/badges")
        .header("x-user", "root")
        .with_cookies_from(&in_tenant(&app, "root", "beta").await)
        .await
        .json();
    assert_eq!(badges_beta["badges"]["posts"], 9);

    // Page::load_with_request sees active tenant.
    let page_data: Value = app
        .get("/admin/tenant-info/ctx")
        .header("x-inertia", "true")
        .header("x-user", "root")
        .with_cookies_from(&in_tenant(&app, "root", "acme").await)
        .await
        .json();
    assert_eq!(page_data["props"]["data"]["tenantId"], "acme");
}

#[laravel::test(app = request_aware_closures_app)]
async fn resource_form_and_actions_with_request(app: Application) {
    let created = app
        .post("/admin/api/posts")
        .with_cookies_from(&in_tenant(&app, "", "beta").await)
        .json(json!({ "title": "Hello", "status": "draft" }))
        .await;
    assert_eq!(created.status().as_u16(), 201);
    let id = created.json()["id"].as_str().unwrap().to_owned();

    let shown: Value = app.get(format!("/admin/api/posts/{id}")).await.json();
    assert_eq!(shown["values"]["title"], "[beta] Hello");

    let ping = app
        .post(format!("/admin/api/posts/{id}/actions/ping"))
        .with_cookies_from(&in_tenant(&app, "", "beta").await)
        .json(json!({}))
        .await;
    assert_eq!(ping.status().as_u16(), 200);
    assert_eq!(ping.json()["message"], "[beta] Hello@beta");

    let ask = app
        .post(format!("/admin/api/posts/{id}/actions/note"))
        .with_cookies_from(&in_tenant(&app, "", "acme").await)
        .json(json!({ "text": "ok" }))
        .await;
    assert_eq!(ask.status().as_u16(), 200);
    assert_eq!(ask.json()["message"], "[beta] Hello:ok@acme");

    let bulk = app
        .post("/admin/api/posts/bulk/tag-tenant")
        .with_cookies_from(&in_tenant(&app, "", "beta").await)
        .json(json!({ "ids": [id] }))
        .await;
    assert_eq!(bulk.status().as_u16(), 200);
    assert_eq!(bulk.json()["message"], "1@beta");
}

/// Chooses a tenant as the switcher does, for `user` (none when empty). The answer's session cookie keeps it: send it
/// with `with_cookies_from`.
async fn in_tenant(app: &Application, user: &str, tenant: &str) -> laravel::testing::TestResponse {
    let mut choose = app.post("/admin/tenant").json(json!({ "tenant": tenant }));
    if !user.is_empty() {
        choose = choose.header("x-user", user);
    }
    let chosen = choose.await;
    assert_eq!(chosen.status().as_u16(), 200, "choosing {tenant}");
    chosen
}
