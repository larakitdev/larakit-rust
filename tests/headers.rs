//! The headers of the panel's answers: conformance/headers.json, the same as go/headers_test.go.
#[path = "../tests/testapp/app.rs"]
#[allow(dead_code)]
mod app;

use laravel::http::Request;
use laravel::inertia::{self, RootPage};
use laravel::testing::prelude::*;
use laravel::view::Html;
use serde_json::Value;

mod members {
    use laravel::auth::{Authenticatable, RememberToken};
    use laravel::hash::PasswordHash;
    use laravel::model::model;
    use laravel::time::Timestamp;

    /// Someone who signs in to the test panel with an email and a password.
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
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }
}

laravel::db::migrations!(fn member_migrations = "tests/auth_migrations");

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

/// A test app of conformance/headers.json.
fn headers_app(name: &str, csp: &str) -> Application {
    let panel = match name {
        "plain" | "csp" | "errorPage" => app::panel(|_| true),
        "closed" => app::panel(|_| false).auth(larakit::app_auth("/login")),
        "guest" => app::panel_of(|r| larakit::user_id(r).is_some(), false)
            .auth(larakit::auth::<members::Member>().path("/sign-in")),
        other => panic!("headers.json names the app {other:?}"),
    };
    let panel = match name {
        "plain" => panel,
        _ => panel.csp(csp),
    };
    let error_page = (name == "errorPage").then_some("Error");
    let mut builder = app::configure_with(panel)
        .with_middleware(move |middleware, _| {
            middleware.web(|web| {
                web.append(inertia::middleware(Pages(error_page)));
            });
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/outside/missing", |_: Request| async {
                    Err::<laravel::http::Response, laravel::Error>(laravel::abort(404))
                });
            });
        });
    if name == "guest" {
        builder = builder
            .with_migrations(member_migrations())
            .with_auth(|auth, _| {
                auth.session::<laravel::model::Users<members::Member>>();
            });
    }
    builder
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

/// Every case of conformance/headers.json gets its headers: Go and Rust send the same headers on the same answers.
#[laravel::test]
async fn headers_conformance() {
    let Ok(file) = std::fs::read_to_string("../protocol/conformance/headers.json") else {
        eprintln!("skipped: the protocol files are in the Larakit repository");
        return;
    };
    let file: Value = serde_json::from_str(&file).unwrap();
    let csp = file["csp"].as_str().unwrap();
    let mut apps: Vec<(String, Application)> = Vec::new();
    let mut problems = Vec::new();
    for case in file["cases"].as_array().unwrap() {
        assert_eq!(case["method"], "GET", "only GET cases are run");
        for name in case["apps"].as_array().unwrap() {
            let name = name.as_str().unwrap();
            if !apps.iter().any(|(k, _)| k == name) {
                apps.push((name.to_owned(), headers_app(name, csp)));
            }
            let app = &apps.iter().find(|(k, _)| k == name).unwrap().1;
            let path = case["path"].as_str().unwrap();
            let request = match case["request"].as_str().unwrap() {
                "inertia" => app
                    .get(path)
                    .header("x-inertia", "true")
                    .header("accept", "text/html, application/xhtml+xml"),
                "page" => app
                    .get(path)
                    .header("accept", "text/html, application/xhtml+xml"),
                _ => app.get(path).header("accept", "application/json"),
            };
            let res = request.await;
            let at = format!("{} ({name})", case["name"].as_str().unwrap());
            let status = res.status().as_u16() as u64;
            if Some(status) != case["status"].as_u64() {
                problems.push(format!("{at}: status {status}, want {}", case["status"]));
            }
            let header = |key: &str| res.header(key).unwrap_or_default().to_owned();
            if case["panel"] == true {
                for (key, want) in file["panel"].as_object().unwrap() {
                    if header(key) != want.as_str().unwrap() {
                        problems.push(format!("{at}: {key} is {:?}, want {want}", header(key)));
                    }
                }
            }
            for (key, want) in case["headers"].as_object().into_iter().flatten() {
                if header(key) != want.as_str().unwrap() {
                    problems.push(format!("{at}: {key} is {:?}, want {want}", header(key)));
                }
            }
            for key in case["absent"].as_array().into_iter().flatten() {
                let key = key.as_str().unwrap();
                if !header(key).is_empty() {
                    problems.push(format!("{at}: {key} is {:?}, want none", header(key)));
                }
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
