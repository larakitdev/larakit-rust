//! Which page an error of the panel is drawn as: conformance/errors.json, the same as go/errors_test.go.
#[path = "../tests/testapp/app.rs"]
mod app;

use laravel::http::Request;
use laravel::inertia::{self, RootPage};
use laravel::testing::prelude::*;
use laravel::view::Html;
use serde_json::Value;

/// The application's Inertia middleware, with an error page of its own or without.
struct Pages(Option<&'static str>);

impl inertia::Middleware for Pages {
    fn root_view(&self, page: &RootPage<'_>) -> laravel::Result<Html> {
        Ok(Html::raw(format!(
            "<!DOCTYPE html><html><head>{}</head><body>{}</body></html>",
            page.head(),
            page.body()
        )))
    }

    fn error_page(&self) -> Option<&str> {
        self.0
    }
}

fn database() -> String {
    std::env::var("LARAKIT_TEST_DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".into())
}

/// The test app with the application's own error page or without, in debug mode or not, and with two routes
/// outside the panel.
fn errors_app(error_page: bool, debug: bool) -> Application {
    app::configure(|_| true)
        .with_middleware(move |middleware, _| {
            middleware.web(|web| {
                web.append(inertia::middleware(Pages(error_page.then_some("Error"))));
            });
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/outside/missing", |_: Request| async {
                    Err::<laravel::http::Response, laravel::Error>(laravel::abort(404))
                });
                route.get("/outside/failing", |_: Request| async {
                    Err::<laravel::http::Response, laravel::Error>(
                        std::io::Error::other("the page failed").into(),
                    )
                });
            });
        })
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .with_env("APP_DEBUG", if debug { "true" } else { "false" })
        .refresh_database()
        .create()
}

/// The Inertia page of an answer, or None when it is none.
fn inertia_page(visit: bool, body: &str) -> Option<Value> {
    let json = match visit {
        true => body.to_owned(),
        false => {
            let start = body.find("<script data-page=")?;
            let open = start + body[start..].find('>')? + 1;
            let close = open + body[open..].find("</script>")?;
            body[open..close]
                .replace("&quot;", "\"")
                .replace("&#34;", "\"")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&#39;", "'")
                .replace("&amp;", "&")
        }
    };
    let page: Value = serde_json::from_str(&json).ok()?;
    page.get("component").is_some().then_some(page)
}

/// The value at a dot path, such as error.status.
fn dig<'a>(value: &'a Value, path: &str) -> &'a Value {
    path.split('.').fold(value, |v, key| &v[key])
}

/// Every case of conformance/errors.json gets the page it names: Go and Rust draw an error as the same page.
#[laravel::test]
async fn errors_conformance() {
    let Ok(file) = std::fs::read_to_string("../protocol/conformance/errors.json") else {
        eprintln!("skipped: the protocol files are in the Larakit repository");
        return;
    };
    let file: Value = serde_json::from_str(&file).unwrap();
    let mut apps: Vec<(String, Application)> = Vec::new();
    let mut problems = Vec::new();
    for case in file["cases"].as_array().unwrap() {
        let debug = case["debug"].as_bool().unwrap_or(false);
        for name in case["apps"].as_array().unwrap() {
            let name = name.as_str().unwrap();
            let key = format!("{name}{}", if debug { " debug" } else { "" });
            if !apps.iter().any(|(k, _)| *k == key) {
                apps.push((key.clone(), errors_app(name == "errorPage", debug)));
            }
            let app = &apps.iter().find(|(k, _)| *k == key).unwrap().1;
            let path = case["path"].as_str().unwrap();
            let mut request = match case["method"].as_str().unwrap() {
                "POST" => app.post(path),
                "PUT" => app.put(path),
                _ => app.get(path),
            };
            // The body first: it sets an Accept of its own, which the case's replaces.
            if !case["body"].is_null() {
                request = request.json(&case["body"]);
            }
            request = match case["request"].as_str().unwrap() {
                "inertia" => request
                    .header("x-inertia", "true")
                    .header("accept", "text/html, application/xhtml+xml"),
                "page" => request.header("accept", "text/html, application/xhtml+xml"),
                _ => request.header("accept", "application/json"),
            };
            if let Some(headers) = case["headers"].as_object() {
                for (k, v) in headers {
                    request = request.header(k, v.as_str().unwrap());
                }
            }
            let res = request.await;
            let at = format!("{} ({name})", case["name"].as_str().unwrap());
            let status = res.status().as_u16() as u64;
            if Some(status) != case["status"].as_u64() {
                problems.push(format!("{at}: status {status}, want {}", case["status"]));
            }
            let body = res.text();
            let page = inertia_page(res.header("x-inertia").is_some(), &body);
            let short: String = body.chars().take(300).collect();
            match (case["component"].as_str(), page) {
                (None, Some(page)) => problems.push(format!(
                    "{at}: the answer is the Inertia page {}, want the framework's own",
                    page["component"]
                )),
                (None, None) if case["request"] == "json" => {
                    let got: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    if got["message"].is_null() {
                        problems.push(format!("{at}: the answer is not JSON with a message: {short}"));
                    }
                }
                (None, None) => {}
                (Some(_), None) => problems.push(format!("{at}: the answer is not an Inertia page: {short}")),
                (Some(want), Some(page)) if page["component"] != want => {
                    problems.push(format!("{at}: the page is {}, want {want}", page["component"]))
                }
                (Some(_), Some(page)) => {
                    for (path, want) in case["props"].as_object().into_iter().flatten() {
                        let got = dig(&page["props"], path);
                        if got != want {
                            problems.push(format!("{at}: props.{path} is {got}, want {want}"));
                        }
                    }
                }
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
