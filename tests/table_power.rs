#[path = "../tests/testapp/app.rs"]
#[allow(dead_code)]
mod app;

use larakit::{
    Choice, DataResource, GroupBy, ImportColumn, Panel, Resource, Summary, Tab, badge, boolean,
    json_column, text,
};
use laravel::db;
use laravel::http::client::Attachment;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use serde::Serialize;
use serde_json::{Value, json};

fn database() -> String {
    std::env::var("LARAKIT_TEST_DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".into())
}

#[derive(Clone, Serialize)]
struct MetricRow {
    id: String,
    name: String,
    region: String,
    revenue: i64,
    active: bool,
}

fn power_posts() -> Resource<app::Post> {
    Resource::new("posts", "Posts", || {
        app::Post::query().with(app::Post::user)
    })
    .icon("file")
    .columns([
        text("title", "Title", |p: &app::Post| p.title.clone())
            .sortable(app::Post::title)
            .searchable(app::Post::title)
            .icon("file")
            .editable_text(|mut p: app::Post, v: String| async move {
                update!(p { title: v }).await?;
                Ok(p)
            }),
        badge("status", "Status", |p: &app::Post| p.status.clone())
            .sortable(app::Post::status)
            .colors([("draft", "warning"), ("published", "success")])
            .icon("tag")
            .icon_after()
            .icon_colors([("draft", "warning"), ("published", "success")])
            .editable_select(
                [
                    Choice::new("draft", "Draft"),
                    Choice::new("published", "Published"),
                    Choice::new("archived", "Archived").disabled(),
                ],
                |mut p: app::Post, v: Value| async move {
                    let s = v.as_str().unwrap_or("draft").to_owned();
                    update!(p { status: s }).await?;
                    Ok(p)
                },
            ),
        boolean("featured", "Featured", |p: &app::Post| p.featured)
            .editable_toggle(|mut p: app::Post, v: bool| async move {
                update!(p { featured: v }).await?;
                Ok(p)
            })
            .allow_edit(|request, post| {
                request.header("x-deny-featured").is_none() && post.id != 2
            }),
        text("priority", "Priority", |p: &app::Post| p.priority)
            .sortable(app::Post::priority)
            .number(0)
            .summarize([
                Summary::sum().label("Total").number(0).prefix("#"),
                Summary::avg().label("Average").number(2),
                Summary::min().label("Min"),
                Summary::max().label("Max"),
                Summary::count().hidden_label(),
            ])
            .editable_number(|mut p: app::Post, v: f64| async move {
                update!(p { priority: v as i64 }).await?;
                Ok(p)
            }),
        text("note", "Note", |p: &app::Post| p.note.clone()),
    ])
    .filters([larakit::select_filter(
        "status",
        "Status",
        app::Post::status,
        [
            Choice::new("draft", "Draft"),
            Choice::new("published", "Published"),
        ],
    )])
    .defer_filters()
    .filters_layout("above")
    .tabs([
        Tab::new("all", "All").icon("list").default(),
        Tab::new("published", "Published")
            .icon("check")
            .color("success")
            .query(|q| q.filter(app::Post::status.eq("published"))),
        Tab::new("draft", "Drafts")
            .icon("clock")
            .color("warning")
            .query(|q| q.filter(app::Post::status.eq("draft"))),
    ])
    .groups([
        GroupBy::new("status", "Status").collapsible(true),
        GroupBy::new("priority", "Priority").collapsible(false),
    ])
    .default_group("status", "asc")
    .reorderable(app::Post::priority)
    .exportable()
    .importable(
        [
            ImportColumn::new("title", "Title").required(),
            ImportColumn::new("status", "Status").required(),
            ImportColumn::new("note", "Note"),
        ],
        |row| async move {
            let title = row["title"].clone();
            let status = row["status"].clone();
            if status != "draft" && status != "published" {
                return Err(laravel::Error::msg(format!("Invalid status: {status}")));
            }
            let note = row.get("note").cloned().unwrap_or_default();
            create!(app::Post {
                credits: laravel::db::Json(Vec::new()),
                user_id: 1,
                title,
                status,
                note,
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
            .await?;
            Ok(())
        },
    )
    .allow_view_record(|_, post| post.title != "Hidden")
    .allow_update(|request, post| request.header("x-readonly").is_none() && post.id != 3)
}

fn metrics_screen() -> DataResource<MetricRow> {
    DataResource::new("metrics", "Metrics", || async {
        Ok(vec![
            MetricRow {
                id: "m1".into(),
                name: "Alpha Işık".into(),
                region: "eu".into(),
                revenue: 100,
                active: true,
            },
            MetricRow {
                id: "m2".into(),
                name: "=SUM(A1:A2)".into(),
                region: "us".into(),
                revenue: 250,
                active: false,
            },
            MetricRow {
                id: "m3".into(),
                name: "Gamma".into(),
                region: "eu".into(),
                revenue: 50,
                active: true,
            },
            MetricRow {
                id: "m4".into(),
                name: "Delta, Inc.".into(),
                region: "us".into(),
                revenue: 400,
                active: false,
            },
        ])
    })
    .icon("chart")
    .columns([
        json_column::<MetricRow>("name", "Name")
            .can_sort()
            .can_search(),
        text("region", "Region", |r: &MetricRow| r.region.clone())
            .can_sort()
            .can_search(),
        text("revenue", "Revenue", |r: &MetricRow| r.revenue)
            .can_sort()
            .money("EUR")
            .summarize([
                Summary::sum().money("EUR"),
                Summary::avg().number(2),
                Summary::min(),
                Summary::max(),
                Summary::count(),
            ]),
        boolean("active", "Active", |r: &MetricRow| r.active),
    ])
    .tabs([
        Tab::new("all", "All").default(),
        Tab::new("active", "Active").filter(|r: &MetricRow| r.active),
        Tab::new("eu", "EU").filter(|r: &MetricRow| r.region == "eu"),
    ])
    .groups([GroupBy::new("region", "Region").collapsible(true)])
    .per_page([2, 10])
    .row_key(|r: &MetricRow| r.id.clone())
    .globally_searchable()
    .exportable()
}

fn create_power_app() -> Application {
    let panel = Panel::new("Power", "/admin", |_| true)
        .can(|request, perm| {
            request
                .header("x-deny-perm")
                .is_none_or(|denied| denied != perm)
        })
        .screen(power_posts())
        .screen(metrics_screen());
    app::configure_with(panel)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

#[test]
fn power_feature_checks() {
    // Tab checks
    let bad_tab_color = Panel::new("x", "/admin", |_| true)
        .screen(
            Resource::new("posts", "Posts", app::Post::query)
                .tabs([Tab::new("all", "All").color("magenta")]),
        )
        .check()
        .unwrap_err();
    assert!(bad_tab_color.contains("no color"), "{bad_tab_color}");

    let dup_default_tab = Panel::new("x", "/admin", |_| true)
        .screen(
            Resource::new("posts", "Posts", app::Post::query)
                .tabs([Tab::new("a", "A").default(), Tab::new("b", "B").default()]),
        )
        .check()
        .unwrap_err();
    assert!(
        dup_default_tab.contains("only one tab"),
        "{dup_default_tab}"
    );

    // Summary checks
    let bad_summary = Panel::new("x", "/admin", |_| true)
        .screen(
            Resource::new("posts", "Posts", app::Post::query).columns([text(
                "priority",
                "Priority",
                |p: &app::Post| p.priority,
            )
            .summarize([Summary::sum().cents()])]),
        )
        .check()
        .unwrap_err();
    assert!(bad_summary.contains("cents"), "{bad_summary}");

    // GroupBy and default_group checks
    let bad_group = Panel::new("x", "/admin", |_| true)
        .screen(
            Resource::new("posts", "Posts", app::Post::query)
                .groups([GroupBy::new("status", "Status")])
                .default_group("status", "sideways"),
        )
        .check()
        .unwrap_err();
    assert!(bad_group.contains("asc or desc"), "{bad_group}");

    // filters_layout check
    let bad_layout = Panel::new("x", "/admin", |_| true)
        .screen(Resource::new("posts", "Posts", app::Post::query).filters_layout("drawer"))
        .check()
        .unwrap_err();
    assert!(bad_layout.contains("filters_layout"), "{bad_layout}");

    // Column icon & icon_colors checks
    let bad_icon_after = Panel::new("x", "/admin", |_| true)
        .screen(
            Resource::new("posts", "Posts", app::Post::query).columns([text(
                "title",
                "Title",
                |p: &app::Post| p.title.clone(),
            )
            .icon_after()]),
        )
        .check()
        .unwrap_err();
    assert!(bad_icon_after.contains("icon_after"), "{bad_icon_after}");

    let bad_icon_color = Panel::new("x", "/admin", |_| true)
        .screen(
            Resource::new("posts", "Posts", app::Post::query).columns([text(
                "title",
                "Title",
                |p: &app::Post| p.title.clone(),
            )
            .icon("file")
            .icon_colors([("x", "pink")])]),
        )
        .check()
        .unwrap_err();
    assert!(bad_icon_color.contains("no color"), "{bad_icon_color}");

    // Import checks
    let empty_import = Panel::new("x", "/admin", |_| true)
        .screen(
            Resource::new("posts", "Posts", app::Post::query)
                .importable(Vec::<ImportColumn>::new(), |_| async { Ok(()) }),
        )
        .check()
        .unwrap_err();
    assert!(
        empty_import.contains("at least one column"),
        "{empty_import}"
    );
}

#[laravel::test(app = create_power_app)]
async fn panel_definition_exposes_power_metadata(app: Application) {
    let body: Value = app.get("/admin/api/panel").await.json();
    let posts = &body["resources"][0];
    assert_eq!(posts["name"], "posts");
    assert_eq!(posts["table"]["deferFilters"], true);
    assert_eq!(posts["table"]["filtersLayout"], "above");
    assert_eq!(posts["table"]["reorderable"], "priority");
    assert_eq!(posts["table"]["exportable"], true);
    assert_eq!(posts["defaultGroup"], "status");
    assert_eq!(posts["defaultGroupDir"], "asc");
    assert_eq!(posts["table"]["defaultGroup"], "status");
    assert_eq!(posts["table"]["defaultGroupDir"], "asc");
    assert_eq!(posts["groups"][0]["key"], "status");
    assert_eq!(posts["groups"][0]["collapsible"], true);
    assert_eq!(posts["tabs"][0]["name"], "all");
    assert_eq!(posts["tabs"][0]["default"], true);
    assert_eq!(posts["tabs"][1]["color"], "success");
    assert_eq!(posts["table"]["importable"]["columns"][0]["key"], "title");
    assert_eq!(posts["table"]["importable"]["columns"][0]["required"], true);

    // Column icons & iconAfter & iconColors & editable & summaries
    assert_eq!(posts["columns"][0]["look"]["icon"], "file");
    assert_eq!(posts["columns"][0]["editable"]["type"], "text");
    assert_eq!(posts["columns"][1]["look"]["icon"], "tag");
    assert_eq!(posts["columns"][1]["look"]["iconAfter"], true);
    assert_eq!(
        posts["columns"][1]["look"]["iconColors"]["published"],
        "success"
    );
    assert_eq!(posts["columns"][1]["editable"]["type"], "select");
    assert_eq!(posts["columns"][2]["editable"]["type"], "toggle");
    assert_eq!(posts["columns"][3]["editable"]["type"], "number");
    assert_eq!(posts["columns"][3]["summaries"][0]["type"], "sum");
    assert_eq!(posts["columns"][3]["summaries"][0]["prefix"], "#");
    assert_eq!(posts["columns"][3]["summaries"][4]["hiddenLabel"], true);
}

#[laravel::test(app = create_power_app)]
async fn tabs_tab_counts_and_summaries(app: Application) {
    // 30 seeded posts: 15 draft, 15 published.
    let all_res: Value = app.get("/admin/api/posts").await.json();
    assert_eq!(all_res["total"], 30);
    assert_eq!(all_res["tabCounts"]["all"], 30);
    assert_eq!(all_res["tabCounts"]["published"], 15);
    assert_eq!(all_res["tabCounts"]["draft"], 15);
    assert_eq!(all_res["group"], json!({ "key": "status", "dir": "asc" }));
    assert_eq!(all_res["summaries"]["priority"]["count"], 30);
    assert_eq!(all_res["summaries"]["priority"]["sum"], 0);

    // Active tab filters query & summaries while tabCounts reflect search across all tabs.
    let pub_res: Value = app.get("/admin/api/posts?tab=published").await.json();
    assert_eq!(pub_res["total"], 15);
    assert_eq!(pub_res["tabCounts"]["all"], 30);
    assert_eq!(pub_res["tabCounts"]["published"], 15);
    assert_eq!(pub_res["tabCounts"]["draft"], 15);
    assert_eq!(pub_res["summaries"]["priority"]["count"], 15);

    // Dynamic tabCounts with search
    let searched: Value = app
        .get("/admin/api/posts?tab=published&search=Post%2002")
        .await
        .json();
    assert_eq!(searched["total"], 1);
    assert_eq!(searched["tabCounts"]["all"], 1);
    assert_eq!(searched["tabCounts"]["published"], 1);
    assert_eq!(searched["tabCounts"]["draft"], 0);

    // Unknown tab -> 422
    assert_eq!(
        app.get("/admin/api/posts?tab=unknown")
            .header("accept", "application/json")
            .await
            .status()
            .as_u16(),
        422
    );

    // Empty result summaries
    let none: Value = app
        .get("/admin/api/posts?search=definitely_no_match")
        .await
        .json();
    assert_eq!(none["total"], 0);
    assert_eq!(none["summaries"]["priority"]["count"], 0);
    assert_eq!(none["summaries"]["priority"]["sum"], 0);
    assert_eq!(none["summaries"]["priority"]["avg"], Value::Null);
}

#[laravel::test(app = create_power_app)]
async fn inline_cell_editing(app: Application) {
    // Row can.editColumns reflects custom allow_edit per row (post 2 denies featured, post 3 denies all).
    let list: Value = app.get("/admin/api/posts?sort=title").await.json();
    let rows = list["data"].as_array().unwrap();
    let row = |id: &str| rows.iter().find(|r| r["id"] == id).unwrap();
    assert_eq!(row("1")["can"]["editColumns"]["featured"], true);
    assert_eq!(row("2")["can"]["editColumns"]["featured"], false);
    assert_eq!(row("3")["can"]["editColumns"]["title"], false);

    // Toggle boolean cell
    let res = app
        .patch("/admin/api/posts/1/cell")
        .json(json!({ "column": "featured", "value": true }))
        .await;
    assert_eq!(res.status().as_u16(), 200);
    let body = res.json();
    assert_eq!(body["value"], true);
    assert_eq!(body["cells"]["featured"], true);

    // Edit text cell
    let res = app
        .patch("/admin/api/posts/1/cell")
        .json(json!({ "column": "title", "value": "Updated Post 01" }))
        .await;
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.json()["value"], "Updated Post 01");

    // Edit select cell
    let res = app
        .patch("/admin/api/posts/1/cell")
        .json(json!({ "column": "status", "value": "published" }))
        .await;
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.json()["value"], "published");

    // Edit number cell and verify summary updates!
    let res = app
        .patch("/admin/api/posts/1/cell")
        .json(json!({ "column": "priority", "value": 42 }))
        .await;
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.json()["value"], 42);

    let list: Value = app.get("/admin/api/posts").await.json();
    assert_eq!(list["summaries"]["priority"]["sum"], 42);
    assert_eq!(list["summaries"]["priority"]["max"], 42);

    // Type/choice validation errors -> 422
    assert_eq!(
        app.patch("/admin/api/posts/1/cell")
            .json(json!({ "column": "featured", "value": "yes" }))
            .await
            .status()
            .as_u16(),
        422
    );
    assert_eq!(
        app.patch("/admin/api/posts/1/cell")
            .json(json!({ "column": "status", "value": "archived" })) // disabled choice
            .await
            .status()
            .as_u16(),
        422
    );
    assert_eq!(
        app.patch("/admin/api/posts/1/cell")
            .json(json!({ "column": "note", "value": "x" })) // not editable
            .await
            .status()
            .as_u16(),
        422
    );

    // Guards: column allow_edit (post 2 denied for featured), resource allow_update (post 3 denied),
    // and Panel::can ("posts.update" denied)
    assert_eq!(
        app.patch("/admin/api/posts/2/cell")
            .json(json!({ "column": "featured", "value": true }))
            .await
            .status()
            .as_u16(),
        403
    );
    assert_eq!(
        app.patch("/admin/api/posts/1/cell")
            .header("x-deny-featured", "1")
            .json(json!({ "column": "featured", "value": false }))
            .await
            .status()
            .as_u16(),
        403
    );
    assert_eq!(
        app.patch("/admin/api/posts/3/cell")
            .json(json!({ "column": "title", "value": "Nope" }))
            .await
            .status()
            .as_u16(),
        403
    );
    assert_eq!(
        app.patch("/admin/api/posts/1/cell")
            .header("x-deny-perm", "posts.update")
            .json(json!({ "column": "title", "value": "Nope" }))
            .await
            .status()
            .as_u16(),
        403
    );
    assert_eq!(
        app.patch("/admin/api/posts/9999/cell")
            .json(json!({ "column": "title", "value": "Missing" }))
            .await
            .status()
            .as_u16(),
        404
    );
}

#[laravel::test(app = create_power_app)]
async fn grouping_and_reordering(app: Application) {
    // Explicit group override + bad group validation
    let grouped: Value = app
        .get("/admin/api/posts?group=status&groupDir=desc")
        .await
        .json();
    assert_eq!(grouped["group"], json!({ "key": "status", "dir": "desc" }));
    assert_eq!(grouped["data"][0]["cells"]["status"], "published");

    assert_eq!(
        app.get("/admin/api/posts?group=nope")
            .header("accept", "application/json")
            .await
            .status()
            .as_u16(),
        422
    );
    assert_eq!(
        app.get("/admin/api/posts?group=status&groupDir=up")
            .header("accept", "application/json")
            .await
            .status()
            .as_u16(),
        422
    );

    // Reorder posts 4, 2, 1 (skipping 3 because post 3 denies update!)
    let res = app
        .post("/admin/api/posts/reorder")
        .json(json!({ "ids": ["4", "2", "1"] }))
        .await;
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.json()["reordered"], 3);

    // Verify persisted priority order via ?group=priority&groupDir=desc&sort=-priority
    let ordered: Value = app
        .get("/admin/api/posts?group=priority&groupDir=desc&sort=-priority")
        .await
        .json();
    assert_eq!(ordered["data"][0]["id"], "1");
    assert_eq!(ordered["data"][0]["cells"]["priority"], 3);
    assert_eq!(ordered["data"][1]["id"], "2");
    assert_eq!(ordered["data"][1]["cells"]["priority"], 2);
    assert_eq!(ordered["data"][2]["id"], "4");
    assert_eq!(ordered["data"][2]["cells"]["priority"], 1);

    // Validation & access checks on /reorder
    assert_eq!(
        app.post("/admin/api/posts/reorder")
            .json(json!({ "ids": [] }))
            .await
            .status()
            .as_u16(),
        422
    );
    assert_eq!(
        app.post("/admin/api/posts/reorder")
            .json(json!({ "ids": ["1", "1"] }))
            .await
            .status()
            .as_u16(),
        422
    );
    let too_many: Vec<String> = (1..=501).map(|i| i.to_string()).collect();
    assert_eq!(
        app.post("/admin/api/posts/reorder")
            .json(json!({ "ids": too_many }))
            .await
            .status()
            .as_u16(),
        422
    );
    assert_eq!(
        app.post("/admin/api/posts/reorder")
            .json(json!({ "ids": ["1", "9999"] }))
            .await
            .status()
            .as_u16(),
        404
    );
    // Post 3 has allow_update = false -> 403
    assert_eq!(
        app.post("/admin/api/posts/reorder")
            .json(json!({ "ids": ["1", "3"] }))
            .await
            .status()
            .as_u16(),
        403
    );
    assert_eq!(
        app.post("/admin/api/posts/reorder")
            .header("x-deny-perm", "posts.update")
            .json(json!({ "ids": ["1", "2"] }))
            .await
            .status()
            .as_u16(),
        403
    );
}

#[laravel::test(app = create_power_app)]
async fn csv_export_bom_formula_protection_and_filters(app: Application) {
    // Create a post with dangerous formula characters and CSV punctuation
    let created = app
        .patch("/admin/api/posts/1/cell")
        .json(json!({ "column": "title", "value": "=CMD(\"calc\"), \"test\"" }))
        .await;
    assert_eq!(created.status().as_u16(), 200);

    let res = app.get("/admin/api/posts/export?ids=1,2&sort=title").await;
    assert_eq!(res.status().as_u16(), 200);
    assert!(
        res.header("content-type")
            .unwrap_or("")
            .starts_with("text/csv"),
        "{:?}",
        res.header("content-type")
    );
    let text = res.text();
    assert!(text.starts_with('\u{FEFF}'), "missing UTF-8 BOM: {text:?}");
    let body = text.trim_start_matches('\u{FEFF}');
    assert!(body.contains("\r\n"), "expected CRLF line endings");
    // Formula injection escaped with leading single quote and RFC-4180 quotes
    assert!(
        body.contains("\"'=CMD(\"\"calc\"\"), \"\"test\"\"\""),
        "formula injection not escaped properly: {body}"
    );
    let lines: Vec<&str> = body.split("\r\n").filter(|l| !l.is_empty()).collect();
    // Header + 2 selected rows
    assert_eq!(lines.len(), 3, "{lines:?}");

    // Export honors ?tab=, ?search=, and ?columns=
    let pub_csv = app
        .get("/admin/api/posts/export?tab=published&search=Post%2002&columns=title,status")
        .await
        .text();
    let pub_lines: Vec<&str> = pub_csv
        .trim_start_matches('\u{FEFF}')
        .split("\r\n")
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(pub_lines.len(), 2, "{pub_lines:?}");
    assert_eq!(pub_lines[0], "Title,Status");
    assert_eq!(pub_lines[1], "Post 02,published");
}

#[laravel::test(app = create_power_app)]
async fn csv_import_multipart_and_row_errors(app: Application) {
    let csv = "\u{FEFF}Title,Status,Note\r\n\"Imported, One\",published,\"Line 1\nLine 2\"\r\nBad Row,invalid,oops\r\n,draft,missing title\r\nImported Two,draft,ok\r\n";
    let res = app
        .post("/admin/api/posts/import")
        .header("accept", "application/json")
        .attach("file", Attachment::from_data(csv, "posts.csv"))
        .await;
    assert_eq!(res.status().as_u16(), 200);
    let body = res.json();
    assert_eq!(body["imported"], 2);
    assert_eq!(body["failed"], 2);
    assert_eq!(body["errors"].as_array().unwrap().len(), 2);
    assert_eq!(body["errors"][0]["row"], 2);
    assert_eq!(body["errors"][1]["row"], 3);
    assert_eq!(body["errors"][1]["column"], "title");

    // Verify imported records exist in table
    let search: Value = app
        .get("/admin/api/posts?search=Imported%2C%20One")
        .await
        .json();
    assert_eq!(search["total"], 1);

    // Missing required CSV header -> 422
    let bad_header = app
        .post("/admin/api/posts/import")
        .header("accept", "application/json")
        .attach(
            "file",
            Attachment::from_data("Title,Note\nA,B\n", "bad.csv"),
        )
        .await;
    assert_eq!(bad_header.status().as_u16(), 422);

    // > 5000 rows -> 422
    let mut big_csv = String::from("title,status\n");
    for i in 0..5001 {
        big_csv.push_str(&format!("Row {i},draft\n"));
    }
    let too_big = app
        .post("/admin/api/posts/import")
        .header("accept", "application/json")
        .attach("file", Attachment::from_data(big_csv, "big.csv"))
        .await;
    assert_eq!(too_big.status().as_u16(), 422);

    // Permission check -> 403
    let denied = app
        .post("/admin/api/posts/import")
        .header("accept", "application/json")
        .header("x-deny-perm", "posts.create")
        .attach(
            "file",
            Attachment::from_data("title,status\nA,draft\n", "ok.csv"),
        )
        .await;
    assert_eq!(denied.status().as_u16(), 403);
}

#[laravel::test(app = create_power_app)]
async fn data_resource_in_memory_table(app: Application) {
    // Search (with Turkish case folding), tab, sort, pagination, summaries
    let res: Value = app.get("/admin/api/metrics?perPage=2&page=1").await.json();
    assert_eq!(res["total"], 4);
    assert_eq!(res["lastPage"], 2);
    assert_eq!(res["data"].as_array().unwrap().len(), 2);
    assert_eq!(res["tabCounts"], json!({ "all": 4, "active": 2, "eu": 2 }));
    assert_eq!(res["summaries"]["revenue"]["sum"], 800);
    assert_eq!(res["summaries"]["revenue"]["avg"], 200.0);
    assert_eq!(res["summaries"]["revenue"]["min"], 50);
    assert_eq!(res["summaries"]["revenue"]["max"], 400);
    assert_eq!(res["summaries"]["revenue"]["count"], 4);

    // Tab + sort descending
    let active: Value = app
        .get("/admin/api/metrics?tab=active&sort=-revenue")
        .await
        .json();
    assert_eq!(active["total"], 2);
    assert_eq!(active["data"][0]["id"], "m1");
    assert_eq!(active["data"][1]["id"], "m3");
    assert_eq!(active["summaries"]["revenue"]["sum"], 150);

    // Turkish case-insensitive in-memory search
    let turkish: Value = app
        .get("/admin/api/metrics?search=%C4%B1%C5%9F%C4%B1k")
        .await
        .json();
    assert_eq!(turkish["total"], 1);
    assert_eq!(turkish["data"][0]["id"], "m1");
    assert_eq!(turkish["tabCounts"]["active"], 1);
    assert_eq!(turkish["tabCounts"]["eu"], 1);

    // Group in memory
    let grouped: Value = app
        .get("/admin/api/metrics?group=region&groupDir=desc&sort=revenue")
        .await
        .json();
    assert_eq!(grouped["group"], json!({ "key": "region", "dir": "desc" }));
    assert_eq!(grouped["data"][0]["cells"]["region"], "us");
    assert_eq!(grouped["data"][0]["cells"]["revenue"], 250);
    assert_eq!(grouped["data"][1]["cells"]["revenue"], 400);

    // Global search includes DataResource
    let global: Value = app.get("/admin/api/search?q=Gamma").await.json();
    let groups = global["groups"].as_array().unwrap();
    assert!(groups.iter().any(|g| g["screen"] == "metrics"));

    // CSV export with formula injection protection & RFC-4180 quoting
    let csv = app
        .get("/admin/api/metrics/export?sort=-revenue")
        .await
        .text();
    assert!(csv.starts_with('\u{FEFF}'));
    let body = csv.trim_start_matches('\u{FEFF}');
    assert!(body.contains("'=SUM(A1:A2)"), "{body}");
    assert!(body.contains("\"Delta, Inc.\""), "{body}");
}
