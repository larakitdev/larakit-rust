#[path = "../tests/testapp/app.rs"]
mod app;

use larakit::{
    Panel, Point, Series, Stat, Theme, Widget, bar_chart, bar_series, column_chart, dates,
    doughnut_chart, line_series, list, stats, text,
};
use laravel::testing::prelude::*;
use serde_json::Value;

/// The test database. Everything in it is deleted.
fn database() -> String {
    std::env::var("LARAKIT_TEST_DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".into())
}

fn create() -> Application {
    app::configure(|_| true)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

fn closed() -> Application {
    app::configure(|_| false)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

/// Puts saved values in place of the strings that name them, such as `"$added"`.
fn replace(v: &Value, saved: &std::collections::HashMap<String, Value>) -> Value {
    match v {
        Value::String(s) => s
            .strip_prefix('$')
            .and_then(|name| saved.get(name))
            .unwrap_or(v)
            .clone(),
        Value::Array(items) => items.iter().map(|i| replace(i, saved)).collect(),
        Value::Object(map) => map
            .iter()
            .map(|(k, i)| (k.clone(), replace(i, saved)))
            .collect(),
        other => other.clone(),
    }
}

/// Reads `data.0.cells.user.name`, trying the longest key first so dotted keys work.
fn dig<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    if path.is_empty() {
        return Some(v);
    }
    let parts: Vec<&str> = path.split('.').collect();
    (1..=parts.len()).rev().find_map(|n| {
        let (key, rest) = (parts[..n].join("."), parts[n..].join("."));
        let child = match v {
            Value::Object(o) => o.get(&key),
            Value::Array(a) => key.parse::<usize>().ok().and_then(|i| a.get(i)),
            _ => None,
        }?;
        dig(child, &rest)
    })
}

#[laravel::test(app = create)]
async fn conformance(app: Application) {
    run_cases(&app, "../protocol/conformance/cases.json").await;
}

/// The role screen. The visitor is the X-User header, and X-Super makes them a super admin.
fn with_role_screen() -> Application {
    let roles = larakit::Roles::new(|request: Request| async move {
        Ok(request.header("x-user").map(str::to_owned))
    })
    .super_admin(|request: Request| async move { Ok(request.header("x-super") == Some("1")) })
    .super_admins(["6"])
    .screen()
    // The users of the test app have no email.
    .people("users", "name", "name");
    app::configure_with(app::panel(|_| true).screen(app::users()).roles(roles))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

#[test]
fn the_roles_field_needs_the_roles_screen() {
    let roles = || larakit::Roles::new(|_: Request| async { Ok(None) });
    let panel = || Panel::new("x", "/admin", |_| true).screen(app::users());
    let problem = panel().check().unwrap_err();
    assert!(problem.contains("needs roles with a screen"), "{problem}");
    let problem = panel().roles(roles()).check().unwrap_err();
    assert!(problem.contains("needs roles with a screen"), "{problem}");
    panel().roles(roles().screen()).check().unwrap();
}

#[laravel::test(app = with_role_screen)]
async fn role_conformance(app: Application) {
    run_cases(&app, "../protocol/conformance/roles.json").await;
}

/// What someone might do to get more than they were given.
#[laravel::test(app = with_role_screen)]
async fn attacks(app: Application) {
    run_cases(&app, "../protocol/conformance/attacks.json").await;
}

async fn run_cases(app: &Application, file: &str) {
    let Some(cases) = protocol_file(file) else {
        return;
    };
    let cases: Value = serde_json::from_str(&cases).unwrap();
    let mut problems = Vec::new();
    // A saved value goes into paths and headers as text, and replaces a whole "$name" in a
    // body or an expectation, keeping its type.
    let mut saved = std::collections::HashMap::<String, Value>::new();
    let cases = cases.as_array().unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let fill = |text: &str| {
            saved.iter().fold(text.to_owned(), |text, (name, value)| {
                let value = value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned);
                text.replace(&format!("${name}"), &value)
            })
        };
        let value = |v: &Value| replace(v, &saved);
        let url = format!("/admin{}", fill(case["path"].as_str().unwrap()));
        let request = match case["method"].as_str().unwrap() {
            "GET" => app.get(&url),
            "POST" => app.post(&url).json(value(&case["body"])),
            "PUT" => app.put(&url).json(value(&case["body"])),
            "DELETE" => app.delete(&url),
            other => panic!("{other}"),
        };
        let mut request = request.header("accept", "application/json");
        for (key, value) in case["headers"].as_object().into_iter().flatten() {
            request = request.header(key, fill(value.as_str().unwrap()));
        }
        let response = request.await;
        let status = response.status().as_u16();
        if u64::from(status) != case["status"].as_u64().unwrap() {
            problems.push(format!("{name}: status {status}, want {}", case["status"]));
            continue;
        }
        let expect = case["expect"].as_object().unwrap();
        if expect.is_empty() && case["save"].is_null() {
            continue;
        }
        let body: Value = response.json();
        for (path, want) in expect {
            let want = &value(want);
            let got = dig(&body, path).unwrap_or(&Value::Null);
            // 2 and 2.0 are the same number in JSON.
            let same = got.is_number() && got.as_f64() == want.as_f64();
            if got != want && !same {
                problems.push(format!(
                    "{name}: {path} = {:?}, want {want}",
                    dig(&body, path)
                ));
            }
        }
        for (name, path) in case["save"].as_object().into_iter().flatten() {
            let value = dig(&body, path.as_str().unwrap()).cloned();
            saved.insert(name.clone(), value.unwrap_or_default());
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
}

#[laravel::test(app = closed)]
async fn access_is_enforced_on_every_route(app: Application) {
    for path in [
        "",
        "/api/panel",
        "/api/dashboard/overview",
        "/api/plugins/stars/about",
        "/api/plugins/stars/pages/ratings",
        "/api/posts",
        "/api/posts/1",
        "/api/posts/options/user_id",
        "/api/posts/filters/author",
    ] {
        assert_eq!(
            app.get(format!("/admin{path}")).await.status().as_u16(),
            403,
            "{path}"
        );
    }
    let body = serde_json::json!({});
    assert_eq!(
        app.post("/admin/api/posts")
            .json(body.clone())
            .await
            .status()
            .as_u16(),
        403
    );
    assert_eq!(
        app.post("/admin/api/posts/bulk/publish")
            .json(serde_json::json!({ "all": true }))
            .await
            .status()
            .as_u16(),
        403
    );
    assert_eq!(
        app.put("/admin/api/posts/1")
            .json(body.clone())
            .await
            .status()
            .as_u16(),
        403
    );
    assert_eq!(
        app.post("/admin/api/posts/2/actions/delete")
            .json(body)
            .await
            .status()
            .as_u16(),
        403
    );
}

#[test]
fn themes_are_checked() {
    let bad = |change: fn(&mut Theme)| {
        let mut theme = Theme::default();
        change(&mut theme);
        Panel::new("x", "/admin", |_| true)
            .theme(theme)
            .check()
            .is_err()
    };
    assert!(bad(|t| t.preset = "nope".into()));
    assert!(bad(|t| t.mode = "nope".into()));
    assert!(bad(|t| drop(t.tokens.insert("nope".into(), "red".into()))));
    assert!(bad(|t| drop(
        t.dark.insert("bg".into(), "red; } body {".into())
    )));
    assert!(bad(|t| drop(
        t.light
            .insert("bg".into(), "URL(https://example.com)".into())
    )));
    assert!(bad(|t| t.stylesheets.push("//example.com/a.css".into())));
    assert!(!bad(|t| drop(
        t.tokens.insert("primary".into(), "#7c3aed".into())
    )));
}

#[test]
fn theme_names_match_the_protocol() {
    let Some(names) = protocol_file("../protocol/theme.json") else {
        return;
    };
    let names: Value = serde_json::from_str(&names).unwrap();
    assert_eq!(names["presets"], serde_json::json!(larakit::PRESETS));
    assert_eq!(names["tokens"], serde_json::json!(larakit::TOKENS));
}

#[laravel::test(app = create)]
async fn files_have_versioned_addresses(app: Application) {
    let page = app.get("/admin").await;
    assert_eq!(page.header("cache-control"), Some("no-cache"));
    let html = page.text();
    let found: Vec<&str> = html
        .split('"')
        .filter(|s| s.starts_with("/vendor/larakit/") && s.contains("?id="))
        .collect();
    assert_eq!(found.len(), 2, "{html}");
    for url in found {
        for encoding in ["br", "identity"] {
            let file = app.get(url).header("accept-encoding", encoding).await;
            assert_eq!(file.status().as_u16(), 200, "{url}");
            let cache = file.header("cache-control").unwrap_or_default();
            assert!(cache.contains("immutable"), "{url}: {cache}");
        }
    }
}

#[laravel::test(app = create)]
async fn files_are_compressed(app: Application) {
    for name in ["app.js", "style.css"] {
        let url = format!("/vendor/larakit/{name}");
        for (accept, want, suffix) in [
            ("gzip, deflate, br, zstd", Some("br"), ".br"),
            ("gzip, deflate", Some("gzip"), ".gz"),
            ("br;q=0, GZIP", Some("gzip"), ".gz"),
            ("br;q=0.5, gzip;q=0.8", Some("gzip"), ".gz"),
            ("", None, ""),
            ("identity", None, ""),
            ("gzip;q=0, br; q=0", None, ""),
            ("deflate", None, ""),
        ] {
            let file = app.get(&url).header("accept-encoding", accept).await;
            assert_eq!(file.status().as_u16(), 200);
            assert_eq!(file.header("content-encoding"), want, "{name}: {accept}");
            assert_eq!(file.header("vary"), Some("accept-encoding"));
            let dir = if want.is_some() { "packed" } else { "assets" };
            let size = std::fs::metadata(format!("{dir}/{name}{suffix}"))
                .unwrap()
                .len();
            assert_eq!(
                file.header("content-length"),
                Some(size.to_string().as_str())
            );
        }
    }
    let url = "/vendor/larakit/app.js";
    let file = app.get(url).header("accept-encoding", "br").await;
    assert_eq!(file.header("cache-control"), Some("no-cache"));
    assert_eq!(file.header("content-type"), Some("text/javascript"));
    let tag = file.header("etag").unwrap();
    let same = app
        .get(url)
        .header("accept-encoding", "br")
        .header("if-none-match", tag)
        .await;
    assert_eq!(same.status().as_u16(), 304);
    let missing = app
        .get("/vendor/larakit/nothing.js")
        .header("accept-encoding", "br")
        .await;
    assert_eq!(missing.status().as_u16(), 404);
}

#[laravel::test(app = create)]
async fn plugin_files_are_compressed(app: Application) {
    let url = "/vendor/larakit-stars/plugin.js";
    let plain = app.get(url).await;
    assert_eq!(plain.header("content-encoding"), None);
    assert_eq!(plain.header("vary"), Some("accept-encoding"));
    let size: usize = plain.header("content-length").unwrap().parse().unwrap();
    for (accept, want) in [
        ("gzip, deflate, br, zstd", Some("gzip")),
        ("", None),
        ("br", None),
        ("gzip;q=0", None),
        ("identity", None),
    ] {
        // Twice, because the second answer comes from memory.
        for _ in 0..2 {
            let file = app.get(url).header("accept-encoding", accept).await;
            assert_eq!(file.status().as_u16(), 200);
            assert_eq!(file.header("content-encoding"), want, "{accept}");
            assert_eq!(file.header("vary"), Some("accept-encoding"));
            let got: usize = file.header("content-length").unwrap().parse().unwrap();
            assert_eq!(got < size, want.is_some(), "{accept}: {got} of {size}");
        }
    }
    let file = app.get(url).header("accept-encoding", "gzip").await;
    let tag = file.header("etag").unwrap();
    assert!(tag.starts_with("W/"));
    let same = app
        .get(url)
        .header("accept-encoding", "gzip")
        .header("if-none-match", tag)
        .await;
    assert_eq!(same.status().as_u16(), 304);
    let gone = app
        .get("/vendor/larakit-stars/gone.js")
        .header("accept-encoding", "gzip")
        .await;
    assert_eq!(gone.status().as_u16(), 404);
}

fn replaced() -> Application {
    let root = concat!(env!("CARGO_TARGET_TMPDIR"), "/replaced");
    let dir = format!("{root}/public/vendor/larakit");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(format!("{dir}/app.js"), "mine()").unwrap();
    std::fs::create_dir_all(format!("{dir}-stars")).unwrap();
    std::fs::write(format!("{dir}-stars/plugin.js"), "mine()").unwrap();
    app::configure(|_| true)
        .for_testing(root)
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

#[laravel::test(app = replaced)]
async fn replaced_files_are_kept(app: Application) {
    let file = app
        .get("/vendor/larakit/app.js")
        .header("accept-encoding", "br")
        .await;
    assert_eq!(file.text(), "mine()");
    assert_eq!(file.header("content-encoding"), None);
    let other = app
        .get("/vendor/larakit/style.css")
        .header("accept-encoding", "br")
        .await;
    assert_eq!(other.header("content-encoding"), Some("br"));
    let plugin = app
        .get("/vendor/larakit-stars/plugin.js")
        .header("accept-encoding", "gzip")
        .await;
    assert_eq!(plugin.text(), "mine()");
    assert_eq!(plugin.header("content-encoding"), None);
}

#[test]
fn widgets_are_checked() {
    let bad = |widgets: Vec<Widget>| {
        Panel::new("x", "/admin", |_| true)
            .dashboard(widgets)
            .check()
            .is_err()
    };
    let bar = |name| bar_chart(name, "", || async { Ok(vec![]) });
    let many = |limit| {
        list(
            "a",
            "",
            limit,
            app::Post::query,
            [text("title", "", |p: &app::Post| p.title.clone())],
        )
    };
    assert!(bad(vec![bar("Bad name")]));
    assert!(bad(vec![bar("a"), bar("a")]));
    assert!(bad(vec![bar("a").poll(1)]));
    assert!(bad(vec![many(0)]));
    assert!(bad(vec![many(101)]));
    assert!(!bad(vec![bar("a").poll(5), bar("b")]));
    assert!(!bad(vec![many(100)]));
    assert!(bad(vec![bar("a").screen("posts")]));
    assert!(!bad(vec![many(5).screen("posts")]));
}

fn kinds() -> Application {
    let mut widgets = app::dashboard();
    widgets.push(
        list(
            "recent",
            "Recent",
            3,
            app::Post::query,
            [text("title", "Title", |p: &app::Post| p.title.clone())],
        )
        .screen("posts")
        .link("View all", "posts?sort=-id")
        .link("Drafts", "posts?filter.status=draft"),
    );
    widgets.push(doughnut_chart("split", "Split", || async {
        Ok(vec![
            Point::new("a", 2).href("posts?filter.status=draft"),
            Point::new("b", 0),
        ])
    }));
    widgets.push(doughnut_chart("below", "", || async {
        Ok(vec![Point::new("a", -1)])
    }));
    widgets.push(column_chart("days", "Days", || async {
        Ok(vec![Point::new("Mon", -3)])
    }));
    widgets.push(stats("fancy", "", || async {
        Ok(vec![
            Stat::new("A", 1)
                .icon("star")
                .color("success")
                .chart([1, 2])
                .href("posts/1"),
        ])
    }));
    widgets.push(stats("pink", "", || async {
        Ok(vec![Stat::new("A", 1).color("pink")])
    }));
    widgets.push(stats("spark-nan", "", || async {
        Ok(vec![Stat::new("A", 1).chart([f64::NAN])])
    }));
    let panel = app::panel(|_| true).dashboard(widgets);
    app::configure_with(panel)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

#[laravel::test(app = kinds)]
async fn widget_links_and_kinds(app: Application) {
    let panel = app.get("/admin/api/panel").await.json();
    let widget = |name: &str| {
        panel["dashboard"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["name"] == name)
            .cloned()
            .unwrap()
    };
    assert_eq!(
        widget("recent"),
        serde_json::json!({"name": "recent", "label": "Recent", "type": "list", "wide": false, "poll": 0, "screen": "posts",
            "links": [{"label": "View all", "href": "posts?sort=-id"}, {"label": "Drafts", "href": "posts?filter.status=draft"}]})
    );
    assert_eq!(
        widget("split"),
        serde_json::json!({"name": "split", "label": "Split", "type": "doughnut", "wide": false, "poll": 0, "screen": "", "links": []})
    );
    for (name, want) in [
        (
            "split",
            serde_json::json!({"points": [{"label": "a", "value": 2, "href": "posts?filter.status=draft"}, {"label": "b", "value": 0, "href": ""}]}),
        ),
        (
            "days",
            serde_json::json!({"points": [{"label": "Mon", "value": -3, "href": ""}]}),
        ),
        (
            "fancy",
            serde_json::json!({"stats": [{"label": "A", "value": 1, "note": "", "screen": "", "href": "posts/1", "icon": "star", "color": "success", "chart": [1, 2]}]}),
        ),
    ] {
        let got = app.get(format!("/admin/api/dashboard/{name}")).await.json();
        assert_eq!(got, want, "{name}");
    }
    for name in ["below", "pink", "spark-nan"] {
        let url = format!("/admin/api/dashboard/{name}");
        assert_eq!(app.get(&url).await.status().as_u16(), 500, "{name}");
    }
}

fn broken() -> Application {
    let mut widgets = app::dashboard();
    widgets.push(bar_chart("broken", "", || async {
        Err(laravel::Error::msg("secret detail"))
    }));
    widgets.push(bar_chart("nan", "", || async {
        Ok(vec![Point::new("x", f64::NAN)])
    }));
    widgets.push(bar_chart("empty", "", || async { Ok(vec![]) }));
    let x = || vec!["x".to_string()];
    widgets.push(line_series("s-nan", "", move || async move {
        Ok((x(), vec![Series::new("a", [f64::NAN])]))
    }));
    widgets.push(line_series("s-short", "", move || async move {
        Ok((x(), vec![Series::new("a", [1, 2])]))
    }));
    widgets.push(bar_series("s-many", "", || async {
        let many = (0..5).map(|_| Series::new("a", [0; 0])).collect();
        Ok((vec![], many))
    }));
    widgets.push(bar_series("s-empty", "", || async { Ok((vec![], vec![])) }));
    widgets.push(bar_chart("days", "", || async {
        let before = dates().previous();
        assert_eq!(before.until(), dates().from());
        Ok(vec![Point::new(
            before.days()[0].to_string(),
            dates().days().len(),
        )])
    }));
    let panel = app::panel(|_| true).dashboard(widgets).dates(30);
    app::configure_with(panel)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

#[laravel::test(app = broken)]
async fn one_broken_widget_leaves_the_others(app: Application) {
    for (query, first, days) in [
        ("", None, 30),
        ("?from=2024-01-01&to=2024-01-31", Some("2023-12-01"), 31),
    ] {
        let answer = app
            .get(format!("/admin/api/dashboard/days{query}"))
            .await
            .json();
        assert_eq!(answer["points"][0]["value"], days);
        if let Some(first) = first {
            assert_eq!(answer["points"][0]["label"], first);
        }
    }
    let too_many = Panel::new("x", "/admin", |_| true).dates(367);
    assert!(too_many.check().is_err());
    for (name, status) in [
        ("broken", 500),
        ("nan", 500),
        ("s-nan", 500),
        ("s-short", 500),
        ("s-many", 500),
        ("s-empty", 200),
        ("overview", 200),
    ] {
        let url = format!("/admin/api/dashboard/{name}");
        assert_eq!(app.get(&url).await.status().as_u16(), status, "{name}");
    }
    assert_eq!(
        app.get("/admin/api/dashboard/empty").await.text(),
        r#"{"points":[]}"#
    );
}

#[test]
fn plugins_are_checked() {
    use larakit::{Plugin, Preset};
    let bad = |panel: Panel| panel.check().unwrap_err();
    let panel = || Panel::new("x", "/admin", |_| true);
    let with = |manifest: &'static str| panel().plugin(Plugin::new(manifest));
    for (problem, manifest) in [
        ("can't be read", "{"),
        ("plugin id", r#"{"id":"../x"}"#),
        ("a name and a version", r#"{"id":"x","version":"1"}"#),
        ("a name and a version", r#"{"id":"x","name":"x"}"#),
        (
            "protocol 2",
            r#"{"id":"x","name":"x","version":"1","protocol":2}"#,
        ),
        (
            "list rust",
            r#"{"id":"x","name":"x","version":"1","protocol":1,"languages":["go"]}"#,
        ),
        (
            "a file name",
            r#"{"id":"x","name":"x","version":"1","protocol":1,"languages":["rust"],"script":"../a.js"}"#,
        ),
        (
            "files is not set",
            r#"{"id":"x","name":"x","version":"1","protocol":1,"languages":["rust"],"script":"a.js"}"#,
        ),
        (
            "no script",
            r#"{"id":"x","name":"x","version":"1","protocol":1,"languages":["rust"],"fields":["a"]}"#,
        ),
    ] {
        let got = bad(with(manifest));
        assert!(
            got.starts_with("larakit: ") && got.contains(problem),
            "{problem}: {got}"
        );
    }
    let gone = Plugin::new(
        r#"{"id":"x","name":"x","version":"1","protocol":1,"languages":["rust"],"script":"gone.js","columns":["a/b"]}"#,
    );
    let files = laravel::embed!("tests/testapp/stars/assets");
    assert!(bad(panel().plugin(gone.files(files))).contains("gone.js is missing"));
    let name = Plugin::new(
        r#"{"id":"x","name":"x","version":"1","protocol":1,"languages":["rust"],"script":"plugin.js","columns":["a/b"]}"#,
    );
    let files = laravel::embed!("tests/testapp/stars/assets");
    assert!(bad(panel().plugin(name.files(files))).contains("a/b"));
    assert!(bad(panel().plugin(app::stars()).plugin(app::stars())).contains("twice"));
    assert!(bad(panel().plugin(app::stars().preset("A b", Preset::default()))).contains("preset"));
    let page = || larakit::Page::new("ratings", "x").load(|| async { Ok(Value::Null) });
    assert!(bad(panel().plugin(app::stars().page(page()))).contains("used twice"));
    let other = larakit::Page::new("other", "x").load(|| async { Ok(Value::Null) });
    assert!(bad(panel().plugin(app::stars().page(other))).contains("does not list the page"));
    let page = || larakit::Page::new("a", "A");
    let chart = || bar_chart("b", "", || async { Ok(vec![]) });
    let act = || larakit::action::Action::new("b", "B", |_: ()| async { Ok(String::new()) });
    let with_page = |page: larakit::Page| {
        Plugin::new(
            r#"{"id":"x","name":"x","version":"1","protocol":1,"languages":["rust"],"script":"plugin.js","pages":["a"]}"#,
        )
        .files(laravel::embed!("tests/testapp/stars/assets"))
        .page(page)
    };
    assert!(bad(panel().plugin(with_page(page()))).contains("no load"));
    let busy = page().load(|| async { Ok(Value::Null) }).widgets([chart()]);
    assert!(bad(panel().plugin(with_page(busy))).contains("for a page of the panel"));
    let loads = page().load(|| async { Ok(Value::Null) });
    assert!(bad(panel().page(loads)).contains("only a plugin's page"));
    assert!(bad(panel().page(larakit::Page::new("a", ""))).contains("no label"));
    assert!(bad(panel().page(larakit::Page::new("A b", "A"))).contains("page name"));
    assert!(bad(panel().page(larakit::Page::new("dashboard", "A"))).contains("page name"));
    assert!(bad(panel().page(page()).page(page())).contains("page name"));
    assert!(bad(panel().page(page().icon("nope"))).contains("nope"));
    assert!(bad(panel().page(page().widgets([chart(), chart()]))).contains("unique name"));
    assert!(bad(panel().page(page().actions([act(), act()]))).contains("two actions"));
    assert!(bad(panel().page(page().actions([act().color("pink")]))).contains("pink"));
    let form = |fields: Vec<larakit::Field<()>>| {
        page().form(
            fields,
            || async { Ok(Value::Null) },
            |_: app::SettingsInput| async { Ok(String::new()) },
        )
    };
    assert!(bad(panel().page(form(vec![]))).contains("no fields"));
    let file = larakit::file_upload("f", "F", |_: &()| Value::Null);
    assert!(bad(panel().page(form(vec![file]))).contains("upload files"));
    let text = || larakit::text_input("a", "A", |_: &()| Value::Null);
    assert!(bad(panel().page(form(vec![text(), text()]))).contains("two fields"));
    let loads = page().load(|| async { Ok(Value::Null) });
    let both = loads.form(
        [text()],
        || async { Ok(Value::Null) },
        |_: app::SettingsInput| async { Ok(String::new()) },
    );
    assert!(bad(panel().plugin(with_page(both))).contains("or a form"));
    let posts = || larakit::Resource::new("posts", "Posts", app::Post::query);
    let edit = posts().record_pages([larakit::Page::new("edit", "Edit")]);
    assert!(bad(panel().screen(edit)).contains("other than edit and new"));
    let formed = posts().record_pages([form(vec![text()])]);
    assert!(bad(panel().screen(formed)).contains("only a page of the panel"));
    assert!(bad(panel().screen(app::posts())).contains("no installed plugin has the column"));
    let widget = larakit::custom_widget("stars/stars", "a", "", || async { Ok(Value::Null) });
    assert!(bad(panel().plugin(app::stars()).dashboard([widget])).contains("widget type"));
    let column = larakit::custom("stars/stars", "a", "", |_: &app::Post| "");
    let widget = list("a", "", 5, app::Post::query, [column]);
    assert!(bad(panel().dashboard([widget])).contains("column type"));
    let same = bar_chart("stars-average", "", || async { Ok(vec![]) });
    assert!(bad(panel().plugin(app::stars()).dashboard([same])).contains("used twice"));
    let screens = panel()
        .plugin(app::stars().screen(app::posts()))
        .screen(app::posts());
    assert!(bad(screens).contains("used twice"));
    let replacing = |replaces: &str| {
        let manifest = format!(
            r#"{{"id":"x","name":"x","version":"1","protocol":1,"languages":["rust"],"script":"plugin.js","replaces":{replaces}}}"#
        );
        Plugin::new(manifest.leak()).files(laravel::embed!("tests/testapp/stars/assets"))
    };
    assert_eq!(replacing(r#"["nav", "form"]"#).check(), Ok(()));
    let unknown = panel().plugin(replacing(r#"["footer"]"#));
    assert!(bad(unknown).contains("not a part"));
    let twice = panel().plugin(replacing(r#"["nav", "nav"]"#));
    assert!(bad(twice).contains("nav twice"));
    let other = Plugin::new(
        r#"{"id":"y","name":"y","version":"1","protocol":1,"languages":["rust"],"script":"plugin.js","replaces":["nav"]}"#,
    )
    .files(laravel::embed!("tests/testapp/stars/assets"));
    let both = panel().plugin(replacing(r#"["nav"]"#)).plugin(other);
    assert!(bad(both).contains("both replace nav"));
    let no_code = r#"{"id":"x","name":"x","version":"1","protocol":1,"languages":["rust"],"replaces":["nav"]}"#;
    assert!(bad(with(no_code)).contains("no script"));
    for layout in [
        larakit::Layout {
            nav: "bottom".into(),
            ..Default::default()
        },
        larakit::Layout {
            width: "".into(),
            ..Default::default()
        },
        larakit::Layout {
            form: "modal".into(),
            ..Default::default()
        },
        larakit::Layout {
            groups: "folded".into(),
            ..Default::default()
        },
    ] {
        assert!(bad(panel().layout(layout)).contains("unknown layout"));
    }
    let reserved = larakit::Resource::new("plugins", "", app::Post::query);
    assert!(bad(panel().screen(reserved)).contains("reserved"));
    let theme = || Theme {
        preset: "stars/night".into(),
        ..Theme::default()
    };
    assert!(bad(panel().theme(theme())).contains("preset"));
    assert!(panel().theme(theme()).plugin(app::stars()).check().is_ok());
    assert_eq!(app::stars().check(), Ok(()));
    let mut colors = larakit::Tokens::new();
    colors.insert("bg".into(), "url(x)".into());
    let dark = Preset {
        dark: colors,
        ..Preset::default()
    };
    assert!(app::stars().preset("x", dark).check().is_err());
}

#[laravel::test(app = create)]
async fn security_headers(app: Application) {
    let page = app.get("/admin").await;
    let csp = page.headers()["content-security-policy"]
        .to_str()
        .unwrap()
        .to_string();
    assert!(
        csp.contains("frame-ancestors 'none'") && csp.contains("script-src 'self'"),
        "{csp}"
    );
    let api = app.get("/admin/api/posts").await;
    let headers = api.headers();
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(headers["x-frame-options"], "DENY");
    assert!(headers.get("content-security-policy").is_none());
}

fn signed_out() -> Application {
    app::configure_with(app::panel(|_| false).login("/login"))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

#[laravel::test(app = signed_out)]
async fn login_keeps_the_form_open(app: Application) {
    let page = app.get("/admin").await;
    assert_eq!(page.status().as_u16(), 302);
    assert_eq!(page.headers()["location"], "/login");
    let saved = app
        .put("/admin/api/posts/1")
        .json(serde_json::json!({}))
        .await;
    assert_eq!(saved.status().as_u16(), 401);
    let body: Value = saved.json();
    assert_eq!(body["login"], "/login");
    assert_eq!(app.get("/admin/api/panel").await.status().as_u16(), 401);
}

fn night() -> Application {
    let mut theme = Theme {
        preset: "stars/night".into(),
        ..Theme::default()
    };
    theme.tokens.insert("bg".into(), "#111".into());
    theme.dark.insert("surface".into(), "#222".into());
    app::configure_with(app::panel(|_| true).theme(theme))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

#[laravel::test(app = night)]
async fn plugin_presets_and_files(app: Application) {
    let body: Value = app.get("/admin/api/panel").await.json();
    for (path, want) in [
        ("theme.light.primary", "#7c3aed"),
        ("theme.light.bg", "#111"),
        ("theme.dark.primary", "#a78bfa"),
        ("theme.dark.bg", "#111"),
        ("theme.dark.surface", "#222"),
        ("theme.dark.radius", "1rem"),
    ] {
        assert_eq!(dig(&body, path), Some(&Value::from(want)), "{path}");
    }
    for key in ["script", "style"] {
        let url = body["plugins"][0][key].as_str().unwrap();
        assert!(url.starts_with("/vendor/larakit-stars/plugin.") && url.contains("?id="));
        assert_eq!(app.get(url).await.status().as_u16(), 200);
    }
}

fn hidden() -> Application {
    let plugin = larakit::Plugin::new(
        r#"{"id":"x","name":"x","version":"1","protocol":1,"languages":["rust"],"script":"plugin.js","pages":["open","shut"]}"#,
    )
    .files(laravel::embed!("tests/testapp/stars/assets"))
    .page(larakit::Page::new("open", "Open").load(|| async { Ok(serde_json::json!({})) }))
    .page(larakit::Page::new("shut", "Shut").load(|| async { Ok(serde_json::json!({})) }).allow(|_| false));
    let closed = larakit::Page::new("closed", "Closed")
        .allow(|_| false)
        .widgets([bar_chart("a", "", || async { Ok(vec![]) })])
        .actions([larakit::action::Action::new("b", "B", |_: ()| async {
            Ok(String::new())
        })]);
    app::configure_with(app::panel(|_| true).plugin(plugin).page(closed))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

#[laravel::test(app = hidden)]
async fn pages_are_guarded(app: Application) {
    for (name, status) in [("open", 200), ("shut", 403), ("gone", 404)] {
        let url = format!("/admin/api/plugins/x/pages/{name}");
        assert_eq!(app.get(url).await.status().as_u16(), status, "{name}");
    }
    assert_eq!(
        app.get("/admin/api/closed/widgets/a")
            .await
            .status()
            .as_u16(),
        403
    );
    let act = app
        .post("/admin/api/closed/actions/b")
        .json(serde_json::json!({}))
        .await;
    assert_eq!(act.status().as_u16(), 403);
    let body: Value = app.get("/admin/api/panel").await.json();
    assert_eq!(dig(&body, "pages.3.type"), Some(&Value::from("x/open")));
    assert_eq!(dig(&body, "pages.4"), None);
}

#[test]
fn choices_are_checked() {
    use larakit::{Choice, nothing, select, select_from, text_input};
    let s = || select("status", "", &[], |p: &app::Post| p.status.clone());
    let from = || {
        select_from(
            "user_id",
            "",
            app::User::query,
            app::User::name,
            |p: &app::Post| p.user_id,
        )
    };
    let name = || text_input("name", "", nothing::<()>);
    let none = |_: app::TopicInput| async { Ok(Choice::new(1, "a")) };
    for (name, field) in [
        (
            "not a select",
            text_input("title", "", |p: &app::Post| p.title.clone()).searchable(),
        ),
        ("native search", s().native().searchable()),
        ("native multiple", s().native().multiple()),
        ("max", s().max_items(2)),
        (
            "twice",
            s().choices([Choice::new("1", "a"), Choice::new(1, "b")]),
        ),
        ("no label", s().choices([Choice::new("a", "")])),
        ("no value", s().choices([Choice::new("", "a")])),
        ("kind", s().choices([Choice::new(1.5, "a")])),
        ("create without fields", from().creating([], none)),
        ("create from a list", s().creating([name()], none)),
        ("allow without create", from().allow_creating(|_| true)),
        ("same key", from().creating([name(), name()], none)),
        (
            "select in create",
            from().creating(
                [select_from(
                    "x",
                    "",
                    app::User::query,
                    app::User::name,
                    nothing::<()>,
                )],
                none,
            ),
        ),
        ("list", from().choices([Choice::new("a", "a")])),
    ] {
        let screen = larakit::Resource::new("posts", "", app::Post::query).form(
            [field],
            |_: app::PostInput| async { Err(laravel::abort(500)) },
            |p: app::Post, _: app::PostInput| async { Ok(p) },
        );
        let problem = Panel::new("x", "/admin", |_| true).screen(screen).check();
        assert!(
            problem.is_err_and(|p| p.starts_with("larakit: field ")),
            "{name}"
        );
    }
}

/// A form that is not JSON must not get around fields that nobody may change.
#[laravel::test(app = create)]
async fn guarded_fields_need_json(app: Application) {
    let response = app
        .post("/admin/api/posts")
        .header("accept", "application/json")
        .form([("title", "x"), ("status", "draft"), ("internal", "stolen")])
        .await;
    assert_eq!(response.status().as_u16(), 415);
}

#[test]
fn bar_is_checked() {
    use larakit::Link;
    let panel = || Panel::new("x", "/admin", |_| true);
    for bad in [
        panel().links([Link::new("", "/x")]),
        panel().user_menu([Link::new("x", "javascript:alert(1)")]),
        panel().links([Link::new("x", "//evil.example")]),
        panel().user_menu([Link::new("x", "https://x.example").post()]),
        panel().links([Link::new("x", "/x").icon("nope")]),
        panel().icon("x", "M0 0\"><script>"),
        panel().logo("//evil.example/x.png"),
        panel().screen(larakit::Resource::new("posts", "", app::Post::query).icon("nope")),
        panel().screen(larakit::Resource::new(
            "notifications",
            "",
            app::Post::query,
        )),
        panel().layout(larakit::Layout {
            topbar: "maybe".into(),
            ..Default::default()
        }),
    ] {
        assert!(bad.check().is_err());
    }
    let good = panel()
        .icon("rocket", "M4 4l8-8")
        .links([Link::new("x", "/").icon("rocket")])
        .logo("/logo.svg");
    assert_eq!(good.check(), Ok(()));
}

fn denied() -> Application {
    app::configure_with(app::panel(|_| true).can(|_, _| false))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

/// Fails when an address of the panel can be reached without a permission. A new address must
/// ask `Panel::can`, or this test names it.
#[laravel::test(app = denied)]
async fn every_address_asks_can(app: Application) {
    let fill = |uri: &str| {
        [
            ("{id}", "1"),
            ("{action}", "delete"),
            ("{field}", "user_id"),
            ("{filter}", "author"),
            ("{widget}", "overview"),
            ("{page}", "ratings"),
        ]
        .iter()
        .fold(uri.to_owned(), |path, (from, to)| path.replace(from, to))
    };
    let routes: Vec<_> = app
        .routes()
        .iter()
        .filter(|r| r.uri.starts_with("/admin/"))
        // The definition and the search ask each screen: see below and `search_asks_can`.
        .filter(|r| {
            !["/admin/api/panel", "/admin/api/search", "/admin/api/badges"]
                .contains(&r.uri.as_str())
        })
        // A plugin's own requests check for themselves.
        .filter(|r| !r.uri.starts_with("/admin/api/plugins/") || r.uri.contains("/pages/"))
        .map(|r| (r.methods.clone(), fill(&r.uri)))
        .collect();
    let mut checked = 0;
    let body = serde_json::json!({ "ids": ["1"], "all": true });
    for (methods, path) in routes {
        for method in methods {
            let response = match method.as_str() {
                "GET" => app.get(&path).await,
                "POST" => app.post(&path).json(body.clone()).await,
                "PUT" => app.put(&path).json(body.clone()).await,
                _ => continue,
            };
            checked += 1;
            let status = response.status().as_u16();
            assert_eq!(
                status, 403,
                "{method} {path} answered {status} without a permission"
            );
        }
    }
    assert!(checked >= 10, "only {checked} addresses were checked");
    let panel: Value = app.get("/admin/api/panel").await.json();
    for part in ["resources", "dashboard", "pages"] {
        assert_eq!(panel[part], serde_json::json!([]), "{part}");
    }
    assert_eq!(panel["notifications"], Value::Null);
}

fn search_denied() -> Application {
    let panel = Panel::new("x", "/admin", |_| true)
        .plugin(app::stars())
        .screen(app::posts().globally_searchable())
        .can(|_, _| false);
    app::configure_with(panel)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

/// The search finds nothing on a screen the visitor may not see.
#[laravel::test(app = search_denied)]
async fn search_asks_can(app: Application) {
    let body: Value = app.get("/admin/api/search?q=post").await.json();
    assert_eq!(body["groups"], serde_json::json!([]));
    // The menu has no number of a screen the visitor may not see.
    let body: Value = app.get("/admin/api/badges").await.json();
    assert_eq!(body["badges"], serde_json::json!({}));
}

fn one_permission() -> Application {
    let given = ["posts.view", "posts.action.delete"];
    app::configure_with(app::panel(|_| true).can(move |_, name| given.contains(&name)))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

fn may_open_settings() -> Application {
    app::configure_with(app::panel(|_| true).can(|_, name| name == "page.settings"))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

/// A visitor who may open the page but not save sees the form read only.
#[laravel::test(app = may_open_settings)]
async fn form_page_needs_save(app: Application) {
    let body: Value = app.get("/admin/api/panel").await.json();
    assert_eq!(dig(&body, "pages.0.name"), Some(&Value::from("settings")));
    assert_eq!(
        dig(&body, "pages.0.form.canSave"),
        Some(&Value::from(false))
    );
    assert_eq!(
        app.get("/admin/api/settings/form").await.status().as_u16(),
        200
    );
    let save = app
        .post("/admin/api/settings/form")
        .json(serde_json::json!({ "name": "x" }))
        .await;
    assert_eq!(save.status().as_u16(), 403);
}

/// Gives only what `can` names.
#[laravel::test(app = one_permission)]
async fn can_opens_one_permission(app: Application) {
    let panel: Value = app.get("/admin/api/panel").await.json();
    assert_eq!(panel["resources"][0]["name"], "posts");
    assert_eq!(panel["resources"][0]["canCreate"], false);
    let list: Value = app.get("/admin/api/posts").await.json();
    assert_eq!(list["data"][1]["can"]["update"], false);
    assert_eq!(
        list["data"][1]["can"]["actions"],
        serde_json::json!(["delete"])
    );
    assert_eq!(
        list["data"][1]["can"]["bulk"],
        serde_json::json!(["delete"])
    );
    let status = |r: laravel::testing::TestResponse| r.status().as_u16();
    let new = serde_json::json!({ "title": "x", "status": "draft" });
    assert_eq!(status(app.post("/admin/api/posts").json(new).await), 403);
    let ids = serde_json::json!({ "ids": ["2"] });
    assert_eq!(
        status(app.post("/admin/api/posts/bulk/publish").json(ids).await),
        403
    );
    let option = serde_json::json!({ "name": "x" });
    assert_eq!(
        status(
            app.post("/admin/api/posts/options/topics")
                .json(option)
                .await
        ),
        403
    );
    let empty = serde_json::json!({});
    assert_eq!(
        status(
            app.post("/admin/api/posts/2/actions/delete")
                .json(empty)
                .await
        ),
        200
    );
}

/// What the demo panel lets people do. The Go test has the same list.
#[test]
fn permissions_come_from_the_panel() {
    let names: Vec<String> = app::panel(|_| true)
        .permissions()
        .into_iter()
        .inspect(|p| assert!(!p.label.is_empty() && !p.group.is_empty(), "{}", p.name))
        .map(|p| p.name)
        .collect();
    let want = [
        "posts.view",
        "posts.create",
        "posts.update",
        "posts.action.note",
        "posts.action.delete",
        "posts.action.hello",
        "posts.bulk.publish",
        "posts.page.history",
        "posts.page.history.action.look",
        "topics.view",
        "page.reports",
        "page.reports.action.export",
        "page.reports.action.hidden",
        "page.settings",
        "page.settings.save",
        "page.stars/ratings",
        "widget.overview",
        "widget.by-status",
        "widget.per-day",
        "widget.trend",
        "widget.by-author",
        "widget.latest",
        "widget.secret",
        "widget.stars-average",
        "notifications",
    ];
    assert_eq!(names, want);
}

/// Roles turned on. The visitor is the X-User header, and X-Super makes them a super admin.
fn with_roles() -> Application {
    let roles = larakit::Roles::new(|request: Request| async move {
        Ok(request.header("x-user").map(str::to_owned))
    })
    .super_admin(|request: Request| async move { Ok(request.header("x-super") == Some("1")) });
    app::configure_with(app::panel(|_| true).roles(roles))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

fn role(name: &str, label: &str, permissions: &[&str]) -> larakit::Role {
    larakit::Role {
        name: name.into(),
        label: label.into(),
        permissions: permissions.iter().map(|p| (*p).into()).collect(),
    }
}

#[laravel::test(app = with_roles)]
async fn roles_give_what_they_say(app: Application) {
    let editor = role(
        "editor",
        "Editor",
        &["posts.view", "posts.update", "gone.view"],
    );
    larakit::save_role(&editor).await.unwrap();
    larakit::give_role("7", "editor").await.unwrap();
    let status = |r: laravel::testing::TestResponse| r.status().as_u16();

    // Nobody, and someone without a role, see an empty panel.
    for user in ["", "8"] {
        let panel: Value = app
            .get("/admin/api/panel")
            .header("x-user", user)
            .await
            .json();
        assert_eq!(panel["resources"], serde_json::json!([]), "{user:?}");
        assert_eq!(panel["dashboard"], serde_json::json!([]), "{user:?}");
        assert_eq!(
            status(app.get("/admin/api/posts").header("x-user", user).await),
            403
        );
    }

    let panel: Value = app
        .get("/admin/api/panel")
        .header("x-user", "7")
        .await
        .json();
    assert_eq!(panel["resources"].as_array().map(Vec::len), Some(1));
    assert_eq!(panel["resources"][0]["name"], "posts");
    assert_eq!(panel["resources"][0]["canCreate"], false);
    let list: Value = app
        .get("/admin/api/posts")
        .header("x-user", "7")
        .await
        .json();
    assert_eq!(list["data"][1]["can"]["update"], true);
    assert_eq!(list["data"][1]["can"]["actions"], serde_json::json!([]));
    let new = serde_json::json!({ "title": "x", "status": "draft" });
    assert_eq!(
        status(
            app.post("/admin/api/posts")
                .header("x-user", "7")
                .json(new)
                .await
        ),
        403
    );
    let delete = app
        .post("/admin/api/posts/2/actions/delete")
        .header("x-user", "7");
    assert_eq!(status(delete.json(serde_json::json!({})).await), 403);

    // A role that is taken counts from the next request.
    larakit::take_role("7", "editor").await.unwrap();
    assert_eq!(
        status(app.get("/admin/api/posts").header("x-user", "7").await),
        403
    );

    // Saving replaces the permissions, and deleting takes them from everyone.
    larakit::give_role("7", "editor").await.unwrap();
    larakit::save_role(&role(
        "editor",
        "Editors",
        &["posts.view", "posts.action.delete"],
    ))
    .await
    .unwrap();
    let list: Value = app
        .get("/admin/api/posts")
        .header("x-user", "7")
        .await
        .json();
    assert_eq!(list["data"][1]["can"]["update"], false);
    assert_eq!(
        list["data"][1]["can"]["actions"],
        serde_json::json!(["delete"])
    );
    assert_eq!(larakit::roles_of("7").await.unwrap(), ["editor"]);
    assert!(larakit::give_role("7", "nobody").await.is_err());
    larakit::delete_role("editor").await.unwrap();
    assert_eq!(
        status(app.get("/admin/api/posts").header("x-user", "7").await),
        403
    );
    assert!(larakit::roles_of("7").await.unwrap().is_empty());
}

#[laravel::test(app = with_roles)]
async fn super_admin_still_follows_the_code(app: Application) {
    let panel: Value = app
        .get("/admin/api/panel")
        .header("x-super", "1")
        .await
        .json();
    assert_eq!(panel["resources"][0]["canCreate"], true);
    assert_eq!(panel["notifications"]["poll"], 30);
    let status = |r: laravel::testing::TestResponse| r.status().as_u16();
    // The demo's code never lets post 1 be deleted, and hides the topics screen.
    let ids = serde_json::json!({ "ids": ["1"] });
    let bulk = app
        .post("/admin/api/posts/bulk/delete")
        .header("x-super", "1");
    assert_eq!(status(bulk.json(ids).await), 403);
    assert_eq!(
        status(app.get("/admin/api/topics").header("x-super", "1").await),
        403
    );
}

fn super_admins_by_id() -> Application {
    let roles = larakit::Roles::new(|request: Request| async move {
        Ok(request.header("x-user").map(str::to_owned))
    })
    .super_admins(["9"]);
    app::configure_with(app::panel(|_| true).roles(roles))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

#[laravel::test(app = super_admins_by_id)]
async fn super_admins_are_listed_by_id(app: Application) {
    let panel: Value = app
        .get("/admin/api/panel")
        .header("x-user", "9")
        .await
        .json();
    assert_eq!(panel["resources"][0]["canCreate"], true);
    let panel: Value = app
        .get("/admin/api/panel")
        .header("x-user", "8")
        .await
        .json();
    assert_eq!(panel["resources"], serde_json::json!([]));
}

fn guests_out() -> Application {
    app::configure_with(app::panel(|request| larakit::user_id(request).is_some()))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

/// Without a login, `user_id` is nobody, so the panel stays shut.
#[laravel::test(app = guests_out)]
async fn user_id_keeps_guests_out(app: Application) {
    assert_eq!(app.get("/admin").await.status().as_u16(), 403);
    assert_eq!(app.get("/admin/api/panel").await.status().as_u16(), 403);
}

#[test]
fn roles_take_the_place_of_can() {
    let roles = larakit::Roles::new(|_: Request| async { Ok(None) });
    let both = Panel::new("Admin", "/admin", |_| true)
        .roles(roles)
        .can(|_, _| true);
    assert!(
        both.check().is_err(),
        "a panel with both roles and can was accepted"
    );
}

/// Keeps the door shut when the permissions can't be read.
#[laravel::test(app = with_roles)]
async fn unreadable_roles_give_nothing(app: Application) {
    larakit::save_role(&role("editor", "Editor", &["posts.view"]))
        .await
        .unwrap();
    larakit::give_role("7", "editor").await.unwrap();
    let status = |r: laravel::testing::TestResponse| r.status().as_u16();
    assert_eq!(
        status(app.get("/admin/api/posts").header("x-user", "7").await),
        200
    );
    laravel::db::query!("DROP TABLE larakit_role_users")
        .statement()
        .await
        .unwrap();
    assert_eq!(
        status(app.get("/admin/api/posts").header("x-user", "7").await),
        403
    );
}

#[laravel::test(app = create)]
async fn uploads(app: Application) {
    use laravel::http::client::Attachment;
    let disk = laravel::storage::fake("local").unwrap();
    let url = "/admin/api/posts/uploads/cover";
    let send = |file: Attachment| {
        app.post(url)
            .header("accept", "application/json")
            .attach("file", file)
    };
    // Only the kinds of file the field accepts.
    let text = send(Attachment::from_data("just text", "a.png")).await;
    assert_eq!(text.status().as_u16(), 422);
    let other = app
        .post("/admin/api/posts/uploads/title")
        .attach("file", Attachment::fake_image("a.png", 2, 2))
        .await;
    assert_eq!(other.status().as_u16(), 404);

    let done = send(Attachment::fake_image("a.png", 2, 2)).await;
    assert_eq!(done.status().as_u16(), 201);
    let mine = done.session("larakit.uploads").cloned().unwrap();
    let body: Value = done.json();
    let path = body["value"].as_str().unwrap().to_owned();
    assert_eq!(body["name"], "a.png");
    disk.assert_exists(&path).await;
    let file = app
        .get(format!("/admin/api/posts/files/cover?path={path}"))
        .with_session(serde_json::json!({ "larakit.uploads": mine.clone() }))
        .await;
    assert_eq!(file.status().as_u16(), 200);
    assert!(
        file.header("content-security-policy")
            .unwrap()
            .starts_with("sandbox")
    );
    let outside = app.get("/admin/api/posts/files/cover?path=../.env").await;
    assert_eq!(outside.status().as_u16(), 404);

    // A path this visitor did not upload is refused; their own is kept.
    let post = |cover: Value| {
        app.post("/admin/api/posts")
            .with_session(serde_json::json!({ "larakit.uploads": mine.clone() }))
            .json(serde_json::json!({ "title": "Cover", "status": "draft", "cover": cover }))
    };
    let foreign = post("posts/someone-elses.png".into()).await;
    assert_eq!(foreign.status().as_u16(), 422);
    let two = post(serde_json::json!([path, path])).await;
    assert_eq!(two.status().as_u16(), 422);
    let made = post(path.clone().into()).await;
    assert_eq!(made.status().as_u16(), 201);

    // A file the record lets go of is deleted once the change is saved, and the rest when the
    // record goes.
    let id = made.json()["id"].as_str().unwrap().to_owned();
    let next = send(Attachment::fake_image("b.png", 2, 2)).await;
    let mine = next.session("larakit.uploads").cloned().unwrap();
    let next = next.json()["value"].as_str().unwrap().to_owned();
    let record: Value = app.get(format!("/admin/api/posts/{id}")).await.json();
    let changed = app
        .put(format!("/admin/api/posts/{id}"))
        .header("x-larakit-version", record["version"].as_str().unwrap())
        .with_session(serde_json::json!({ "larakit.uploads": mine }))
        .json(serde_json::json!({ "title": "Cover", "status": "draft", "cover": next }))
        .await;
    assert_eq!(changed.status().as_u16(), 200);
    disk.assert_missing(&path).await;
    disk.assert_exists(&next).await;
    // Someone else gets a file only through a record they may see that has it.
    for (record, want) in [("", 404), (id.as_str(), 200), ("1", 404)] {
        let url = format!("/admin/api/posts/files/cover?path={next}&record={record}");
        assert_eq!(
            app.get(url).await.status().as_u16(),
            want,
            "record {record:?}"
        );
    }
    let gone = app
        .post(format!("/admin/api/posts/{id}/actions/delete"))
        .json(serde_json::json!({}))
        .await;
    assert_eq!(gone.status().as_u16(), 200);
    disk.assert_missing(&next).await;
}

#[test]
fn buttons_are_checked() {
    use larakit::{Button, action::Action};
    let note = || Action::new("note", "Note", |_: app::Post| async { Ok(String::new()) });
    let posts = app::posts;
    for (problem, posts) in [
        (
            r#"has no color "pink""#,
            posts().actions(vec![note().color("pink")]),
        ),
        ("so it needs one", posts().actions(vec![note().icon_only()])),
        (
            "view button has no",
            posts().view_button(Button {
                color: "pink",
                ..Default::default()
            }),
        ),
        (
            "both an icon only and",
            posts().edit_button(Button {
                icon_only: true,
                no_icon: true,
                ..Default::default()
            }),
        ),
    ] {
        let err = Panel::new("x", "/admin", |_| true)
            .screen(posts)
            .check()
            .unwrap_err();
        assert!(err.contains(problem), "{problem}: {err}");
    }
}

fn buttons() -> Application {
    use larakit::{Button, action::Action};
    let posts = app::posts()
        .actions(vec![
            Action::new("ship", "Ship", |_: app::Post| async { Ok(String::new()) })
                .icon("check")
                .color("success")
                .icon_only()
                .in_menu(),
        ])
        .edit_button(Button {
            color: "gray",
            no_icon: true,
            in_menu: true,
            ..Default::default()
        });
    app::configure_with(
        Panel::new("x", "/admin", |_| true)
            .plugin(app::stars())
            .screen(posts),
    )
    .for_testing(env!("CARGO_MANIFEST_DIR"))
    .with_env("DATABASE_URL", database())
    .refresh_database()
    .create()
}

#[laravel::test(app = buttons)]
async fn buttons_are_described(app: Application) {
    let body: Value = app.get("/admin/api/panel").await.json();
    let posts = &body["resources"][0];
    assert_eq!(posts["actions"][0]["color"], "success");
    assert_eq!(posts["actions"][0]["iconOnly"], true);
    assert_eq!(posts["actions"][0]["place"], "menu");
    assert_eq!(posts["table"]["editButton"]["color"], "gray");
    assert_eq!(posts["table"]["editButton"]["noIcon"], true);
    assert_eq!(posts["table"]["editButton"]["inMenu"], true);
}

fn searched(hide: &'static str) -> Application {
    let posts = app::posts()
        .globally_searchable()
        .allow_view_record(move |_, post: &app::Post| post.title != hide);
    app::configure_with(
        Panel::new("x", "/admin", |_| true)
            .plugin(app::stars())
            .screen(posts),
    )
    .for_testing(env!("CARGO_MANIFEST_DIR"))
    .with_env("DATABASE_URL", database())
    .refresh_database()
    .create()
}

fn search_shows_all() -> Application {
    searched("")
}

fn search_hides_one() -> Application {
    searched("Post 07")
}

#[laravel::test(app = search_shows_all)]
async fn global_search_finds_records(app: Application) {
    let panel: Value = app.get("/admin/api/panel").await.json();
    assert_eq!(panel["resources"][0]["globalSearch"], true);
    let body: Value = app.get("/admin/api/search?q=post%2007").await.json();
    assert_eq!(body["groups"][0]["screen"], "posts");
    assert_eq!(body["groups"][0]["label"], "Posts");
    assert_eq!(body["groups"][0]["results"][0]["title"], "Post 07");
    let one: Value = app.get("/admin/api/search?q=p").await.json();
    assert_eq!(one["groups"], serde_json::json!([]));
    let long = format!("/admin/api/search?q={}", "a".repeat(101));
    let too_long = app.get(&long).header("accept", "application/json").await;
    assert_eq!(too_long.status().as_u16(), 422);
}

#[laravel::test(app = search_hides_one)]
async fn global_search_keeps_hidden_records(app: Application) {
    let body: Value = app.get("/admin/api/search?q=post%2007").await.json();
    assert_eq!(body["groups"], serde_json::json!([]));
}

#[test]
fn global_search_needs_a_searchable_column() {
    let posts = larakit::Resource::new("posts", "Posts", app::Post::query)
        .columns(vec![text("title", "Title", |p: &app::Post| {
            p.title.clone()
        })])
        .globally_searchable();
    let err = Panel::new("x", "/admin", |_| true)
        .screen(posts)
        .check()
        .unwrap_err();
    assert!(err.contains("needs a searchable column"), "{err}");
}

/// Reads a file of the shared protocol, which only the Larakit repository has: the read-only
/// larakit-rust copy skips the tests that need it.
fn protocol_file(path: &str) -> Option<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("skipped: the protocol files are in the Larakit repository");
            None
        }
        Err(e) => panic!("{path}: {e}"),
    }
}

#[test]
fn cents_are_for_money() {
    let panel = |column: larakit::Column<app::Post>| {
        Panel::new("x", "/admin", |_| true)
            .screen(larakit::Resource::new("posts", "Posts", app::Post::query).columns([column]))
            .check()
    };
    let title = || text("title", "Title", |p: &app::Post| p.title.clone());
    assert_eq!(panel(title().money("EUR").cents()), Ok(()));
    let got = panel(title().number(2).cents()).unwrap_err();
    assert!(got.contains("only money"), "{got}");
}

#[test]
fn locales_match_the_protocol() {
    let Some(raw) = protocol_file("../protocol/locales.json") else {
        return;
    };
    let proto: Value = serde_json::from_str(&raw).unwrap();
    let expected: Vec<&str> = proto["locales"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(larakit::LOCALES, expected.as_slice());
}

#[laravel::input]
#[validate(anyone)]
struct ComposeIn {
    body: String,
    color: String,
}

fn localized_panel() -> Application {
    let tmp = std::env::temp_dir().join(format!("larakit-rust-lang-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(
        tmp.join("tr.json"),
        r#"{"nav.dashboard": "Kontrol Paneli"}"#,
    )
    .unwrap();
    std::fs::write(
        tmp.join("eo.json"),
        r#"{"_dir": "rtl", "nav.dashboard": "Panelo"}"#,
    )
    .unwrap();

    let page = larakit::Page::new("compose", "Compose")
        .form(
            [larakit::section(
                "Content",
                [
                    larakit::rich_editor("body", "Body", larakit::nothing)
                        .toolbar(["bold", "italic", "link"]),
                    larakit::text_input("color", "Accent", larakit::nothing).color(),
                ],
            )
            .columns(2)],
            || async {
                Ok(serde_json::json!({
                    "body": "<p>Hi</p>",
                    "color": "#0e7a4d",
                }))
            },
            |_: ComposeIn| async { Ok("Saved.".into()) },
        )
        .form_columns(2);

    let panel = Panel::new("Larakit", "/admin", |_| true)
        .lang_dir(tmp.to_string_lossy().into_owned())
        .locale("eo")
        .locale_by(|r| {
            r.uri()
                .query()
                .and_then(|q| {
                    q.split('&')
                        .find_map(|p| p.strip_prefix("lang="))
                        .map(str::to_string)
                })
                .unwrap_or_default()
        })
        .translations("tr", [("form.save", "Kaydet Özel")])
        .translations_by(|r, _| {
            if r.uri().query().is_some_and(|q| q.contains("req=1")) {
                std::collections::HashMap::from([("form.save".into(), "İstek Özel".into())])
            } else {
                std::collections::HashMap::new()
            }
        })
        .layout(larakit::Layout {
            loading_delay: 0,
            ..larakit::Layout::default()
        })
        .page(page);

    app::configure_with(panel)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .create()
}

#[laravel::test(app = localized_panel)]
async fn locales_are_checked_and_served(app: Application) {
    assert!(
        Panel::new("x", "/admin", |_| true)
            .no_lang_dir()
            .locale("xx_NOPE")
            .check()
            .is_err()
    );

    let html = app.get("/admin?lang=ar").await.text();
    assert!(
        html.contains(r#"<html lang="ar" dir="rtl""#),
        "missing RTL html attrs: {html}"
    );
    assert!(
        html.contains(r#"data-loading-delay="0""#),
        "missing data-loading-delay: {html}"
    );

    let eo: Value = app.get("/admin/api/panel").await.json();
    assert_eq!(eo["locale"], "eo");
    assert_eq!(eo["dir"], "rtl");
    assert_eq!(eo["messages"]["nav.dashboard"], "Panelo");
    assert_eq!(eo["messages"]["_dir"], Value::Null);
    assert_eq!(eo["messages"]["form.cancel"], "Cancel");
    assert_eq!(eo["layout"]["loadingDelay"], 0);
    assert_eq!(eo["pages"][0]["form"]["columns"], 2);
    assert_eq!(eo["pages"][0]["form"]["items"][0]["type"], "section");
    assert_eq!(eo["pages"][0]["form"]["fields"][0]["type"], "rich");
    assert_eq!(
        eo["pages"][0]["form"]["fields"][1]["look"]["input"],
        "color"
    );

    let tr: Value = app.get("/admin/api/panel?lang=tr-TR").await.json();
    assert_eq!(tr["locale"], "tr");
    assert_eq!(tr["dir"], "ltr");
    assert_eq!(tr["messages"]["nav.dashboard"], "Kontrol Paneli");
    assert_eq!(tr["messages"]["form.save"], "Kaydet Özel");

    let tr_req: Value = app.get("/admin/api/panel?lang=tr&req=1").await.json();
    assert_eq!(tr_req["messages"]["form.save"], "İstek Özel");

    // The server's own messages are in the visitor's language too.
    let long = format!("/admin/api/search?lang=tr&q={}", "a".repeat(101));
    let too_long = app.get(&long).header("accept", "application/json").await;
    assert_eq!(too_long.status().as_u16(), 422);
    let body: Value = too_long.json();
    assert_eq!(body["errors"]["q"][0], "En fazla 100 harfle arayın.");
}

#[test]
fn every_locale_has_every_text() {
    let read = |code: &str| -> std::collections::HashMap<String, String> {
        let path = format!("{}/locales/{code}.json", env!("CARGO_MANIFEST_DIR"));
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    };
    let en = read("en");
    for code in larakit::LOCALES {
        let m = read(code);
        let missing: Vec<_> = en.keys().filter(|k| !m.contains_key(*k)).collect();
        assert!(missing.is_empty(), "{code} has no {missing:?}");
    }
}

/// Every address of the role screen needs the `roles` permission.
#[laravel::test(app = with_role_screen)]
async fn every_role_address_asks_permission(app: Application) {
    larakit::save_role(&role("editor", "Editor", &["posts.view"]))
        .await
        .unwrap();
    larakit::give_role("7", "editor").await.unwrap();
    let routes: Vec<_> = app
        .routes()
        .iter()
        .filter(|r| r.uri.starts_with("/admin/api/roles"))
        .map(|r| {
            let path = r.uri.replace("{role}", "editor").replace("{user}", "3");
            (r.methods.clone(), path)
        })
        .collect();
    let body = serde_json::json!({ "name": "x", "label": "X", "user": "3" });
    let mut checked = 0;
    for (methods, path) in routes {
        for method in methods {
            let request = match method.as_str() {
                "GET" => app.get(&path),
                "POST" => app.post(&path).json(body.clone()),
                "PUT" => app.put(&path).json(body.clone()),
                "DELETE" => app.delete(&path),
                _ => continue,
            };
            let response = request
                .header("accept", "application/json")
                .header("x-user", "7")
                .await;
            checked += 1;
            let status = response.status().as_u16();
            assert_eq!(
                status, 403,
                "{method} {path} answered {status} without the roles permission"
            );
        }
    }
    assert!(checked >= 8, "only {checked} addresses were checked");
    let panel: Value = app
        .get("/admin/api/panel")
        .header("x-user", "7")
        .await
        .json();
    assert!(panel["roles"].is_null());
}

static SHOP: std::sync::Mutex<Option<(String, bool, String)>> = std::sync::Mutex::new(None);

/// A page form whose fields have rules for who sees and changes them.
fn with_shop_form() -> Application {
    let nothing = |_: &()| Value::Null;
    let page = larakit::Page::new("shop", "Shop").form(
        [
            larakit::text_input("name", "Name", nothing),
            larakit::toggle("open", "Open", |_: &()| false).allow_see(|_| false),
            larakit::text_input("about", "About", nothing).allow_change(|_| false),
        ],
        || async { Ok(serde_json::json!({ "name": "shop", "open": true, "about": "kept" })) },
        |input: app::SettingsInput| async move {
            *SHOP.lock().unwrap() = Some((input.name, input.open, input.about));
            Ok("Saved.".to_string())
        },
    );
    app::configure_with(app::panel(|_| true).page(page))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

/// What a visitor may not see isn't sent to them, and what they may not change, or what is no
/// field, never reaches save.
#[laravel::test(app = with_shop_form)]
async fn page_form_keeps_field_rules(app: Application) {
    let values: Value = app.get("/admin/api/shop/form").await.json();
    assert_eq!(values["values"].get("open"), None);
    assert_eq!(values["values"]["about"], "kept");
    let save = app
        .post("/admin/api/shop/form")
        .json(serde_json::json!({ "name": "x", "open": false, "about": "evil", "extra": 1 }))
        .await;
    assert_eq!(save.status().as_u16(), 200);
    let saved = SHOP.lock().unwrap().clone();
    assert_eq!(saved, Some(("x".into(), true, "kept".into())));
}
