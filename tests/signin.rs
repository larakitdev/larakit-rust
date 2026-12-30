//! Who signs people in to the panel: conformance/signin.json, the same as go/signin_test.go.
#[path = "../tests/testapp/app.rs"]
#[allow(dead_code)]
mod app;
#[path = "support/sso.rs"]
mod sso;

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use larakit::{HookItem, Panel, Plugin};
use laravel::auth::Auth;
use laravel::axum::extract::FromRequestParts;
use laravel::hash::Password;
use laravel::http::{IntoResponse, Method, Redirect, Request, Response};
use laravel::inertia::{self, RootPage};
use laravel::routing::Router;
use laravel::testing::prelude::*;
use laravel::view::Html;
use serde_json::{Value, json};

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

use members::Member;

laravel::db::migrations!(fn member_migrations = "tests/auth_migrations");

struct Pages;

impl inertia::Middleware for Pages {
    fn root_view(&self, page: &RootPage<'_>) -> laravel::Result<Html> {
        Ok(Html::raw(format!(
            "<!DOCTYPE html><html><head>{}</head><body>{}</body></html>",
            page.head(),
            page.body()
        )))
    }
}

fn database() -> String {
    std::env::var("LARAKIT_TEST_DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".into())
}

/// The application's own sign-in, as the framework's: back to the intended page, or to the panel.
async fn sign_in(request: Request) -> laravel::Result<Response> {
    let body: Value = request.json::<Value>().unwrap_or_default();
    let session = request.session()?.clone();
    let (mut parts, _) = request.into_http().into_parts();
    let auth = Auth::<Member>::from_request_parts(&mut parts, &()).await?;
    let (email, password) = (
        body["email"].as_str().unwrap_or_default(),
        body["password"].as_str().unwrap_or_default(),
    );
    let Some(user) = auth
        .validate(email, &Password::from(password.to_owned()))
        .await?
    else {
        return Err(laravel::abort(422));
    };
    auth.login(&user).await?;
    let to = session
        .pull::<String>("url.intended")
        .unwrap_or_else(|| "/admin".into());
    Ok(Redirect::to(&to).into_response())
}

async fn sign_out(request: Request) -> laravel::Result<Response> {
    let (mut parts, _) = request.into_http().into_parts();
    Auth::<Member>::from_request_parts(&mut parts, &())
        .await?
        .logout()
        .await?;
    Ok(Redirect::to("/login").into_response())
}

/// The application's sign-in turns someone away, with the framework's own flash.
async fn refuse(_: Request) -> laravel::Result<Response> {
    inertia::flash(
        "larakit",
        json!({ "type": "danger", "message": "Only people of Example may sign in." }),
    )?;
    Ok(Redirect::to("/admin/login").into_response())
}

fn pages_app() -> Application {
    sign_in_app("pages")
}

fn app_app() -> Application {
    sign_in_app("app")
}

fn none_app() -> Application {
    sign_in_app("none")
}

fn hooks_app() -> Application {
    sign_in_app("hooks")
}

fn nopassword_app() -> Application {
    sign_in_app("nopassword")
}

/// A test app of conformance/signin.json.
fn sign_in_app(name: &str) -> Application {
    let panel = members_panel();
    app_with(match name {
        "pages" => panel.auth(larakit::auth::<Member>()),
        "app" => panel.auth(larakit::app_auth("/login").logout("/logout")),
        "none" => panel,
        "hooks" => with_hooks(panel, sso::sso("example")),
        "nopassword" => with_hooks(panel, sso::sso("example").no_password()),
        other => panic!("signin.json names the app {other:?}"),
    })
}

/// The panel with its own sign-in page, and items around the form from itself, `sso` and another plugin.
fn with_hooks(panel: Panel, sso: Plugin) -> Panel {
    panel
        .auth(larakit::auth::<Member>())
        .icon("example", "M4 4h16v16H4z")
        .render_hook("auth.login.before", HookItem::text("Staff only"))
        .plugin(sso)
        .plugin(Plugin::new(
            r#"{"id":"badge","name":"Badge","version":"2.0.0","protocol":1,"languages":["go","rust"],"ui":"ui","hooks":["auth.login.after","topbar.end"]}"#,
        ))
}

/// The test panel, for everyone signed in but Bob.
fn members_panel() -> Panel {
    app::panel_of(
        |r| {
            larakit::user_id(r).is_some_and(|id| {
                !BOB.lock()
                    .unwrap()
                    .as_ref()
                    .is_some_and(|bob| bob.contains(id))
            })
        },
        false,
    )
    .user_menu([])
}

/// An application with the panel, members, and routes of its own to sign in and out.
fn app_with(panel: Panel) -> Application {
    app_with_routes(panel, |_| {})
}

/// The same, with more routes of the application.
fn app_with_routes(panel: Panel, more: impl Fn(&mut Router) + 'static) -> Application {
    app::configure_with(panel)
        .with_middleware(|middleware, _| {
            middleware.web(|web| {
                web.append(inertia::middleware(Pages));
            });
        })
        .with_routing(move |routing, _| {
            routing.web(move |route| {
                more(route);
                route.get("/login", |_: Request| async {
                    "The application's sign-in page"
                });
                route.post("/login", sign_in);
                route.get("/auth/example/refuse", refuse);
                route.post("/logout", sign_out);
            });
        })
        .with_migrations(member_migrations())
        .with_auth(|auth, _| {
            auth.session::<laravel::model::Users<Member>>();
        })
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

/// The keys Bob was given. PostgreSQL and MySQL don't take back a rolled back key, so his isn't always 2.
static BOB: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Ada and Bob, who both sign in with "password".
async fn seed_members() {
    let password = laravel::hash::make("password").await.unwrap();
    for (name, email) in [("Ada", "ada@example.com"), ("Bob", "bob@example.com")] {
        laravel::db::table("members")
            .insert(
                laravel::db::Values::new()
                    .set("name", name)
                    .set("email", email)
                    .set("password", password.as_ref().to_owned())
                    .set("created_at", laravel::time::Timestamp::now())
                    .set("updated_at", laravel::time::Timestamp::now()),
            )
            .await
            .unwrap();
    }
    let rows = laravel::db::query!("SELECT id FROM members WHERE email = 'bob@example.com'")
        .select()
        .await
        .unwrap();
    let bob = rows[0].try_get::<i64>("id").unwrap();
    BOB.lock()
        .unwrap()
        .get_or_insert_default()
        .insert(bob.to_string());
}

/// A URL without its scheme and host, which differ between the test clients.
fn path_of(v: &str) -> String {
    match v.split_once("://") {
        Some((_, rest)) => rest
            .find('/')
            .map_or_else(|| "/".into(), |i| rest[i..].to_owned()),
        None => v.to_owned(),
    }
}

/// Reads "userMenu.0.href" from a JSON answer. A path that starts with / is a JSON Pointer (RFC 6901), whose keys
/// may have dots.
fn dig<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    if path.starts_with('/') {
        return v.pointer(path);
    }
    path.split('.')
        .try_fold(v, |v, key| match key.parse::<usize>() {
            Ok(i) => v.get(i),
            Err(_) => v.get(key),
        })
}

/// Runs one app's cases of conformance/signin.json, keeping its cookies.
async fn run(app: &Application, name: &str) {
    let Ok(file) = std::fs::read_to_string("../protocol/conformance/signin.json") else {
        eprintln!("skipped: the protocol files are in the Larakit repository");
        return;
    };
    let file: Value = serde_json::from_str(&file).unwrap();
    seed_members().await;
    let mut jar = HashMap::<String, String>::new();
    let mut problems = Vec::new();
    for case in file["apps"][name]
        .as_array()
        .expect("signin.json has the app")
    {
        let at = format!("{} ({name})", case["name"].as_str().unwrap());
        let path = case["path"].as_str().unwrap();
        let kind = case["request"].as_str().unwrap();
        let request = match (case["method"].as_str().unwrap(), kind) {
            ("GET", _) => app.get(path),
            ("POST", "json") => app.post(path).json(case["body"].clone()),
            ("PUT", "json") => app.put(path).json(case["body"].clone()),
            ("POST", _) => app.post(path),
            (method, _) => panic!("{at}: no client for a {kind} {method}"),
        };
        let mut request = match kind {
            "inertia" => request
                .header("x-inertia", "true")
                .header("accept", "text/html, application/xhtml+xml"),
            "page" => request.header("accept", "text/html, application/xhtml+xml"),
            _ => request.header("accept", "application/json"),
        };
        for (name, value) in &jar {
            request = request.cookie(name, value);
        }
        let res = request.await;
        for set in res.headers().get_all("set-cookie") {
            let name = set
                .to_str()
                .unwrap_or_default()
                .split('=')
                .next()
                .unwrap_or_default()
                .to_owned();
            match res.cookie(&name) {
                Some(value) if !value.is_empty() => jar.insert(name, value),
                _ => jar.remove(&name),
            };
        }
        let status = u64::from(res.status().as_u16());
        if Some(status) != case["status"].as_u64() {
            problems.push(format!("{at}: status {status}, want {}", case["status"]));
            continue;
        }
        for (key, header) in [
            ("location", "location"),
            ("inertiaLocation", "x-inertia-location"),
        ] {
            let got = path_of(res.header(header).unwrap_or_default());
            let want = case[key].as_str().unwrap_or_default();
            if got != want {
                problems.push(format!("{at}: {header} {got:?}, want {want:?}"));
            }
        }
        let Some(expect) = case["expect"].as_object() else {
            continue;
        };
        let body: Value = serde_json::from_str(&res.text()).unwrap_or_default();
        for (key, want) in expect {
            let got = match dig(&body, key) {
                Some(Value::String(s)) => Value::String(path_of(s)),
                Some(v) => v.clone(),
                None => Value::Null,
            };
            if &got != want {
                problems.push(format!("{at}: {key} = {got}, want {want}"));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[laravel::test(app = pages_app)]
async fn larakits_own_sign_in(app: Application) {
    run(&app, "pages").await;
}

#[laravel::test(app = app_app)]
async fn the_applications_sign_in(app: Application) {
    run(&app, "app").await;
}

#[laravel::test(app = none_app)]
async fn no_sign_in(app: Application) {
    run(&app, "none").await;
}

#[laravel::test(app = hooks_app)]
async fn render_hooks_around_the_sign_in_form(app: Application) {
    run(&app, "hooks").await;
}

#[laravel::test(app = nopassword_app)]
async fn a_plugin_turns_passwords_off(app: Application) {
    run(&app, "nopassword").await;
}

/// The panel's endpoints that take a password or send a link to change one.
const PASSWORD_ENDPOINTS: [&str; 4] = [
    "/admin/api/auth/login",
    "/admin/api/auth/forgot",
    "/admin/api/auth/reset",
    "/admin/api/profile/password",
];

const EVERY_METHOD: [Method; 7] = [
    Method::GET,
    Method::HEAD,
    Method::POST,
    Method::PUT,
    Method::PATCH,
    Method::DELETE,
    Method::OPTIONS,
];

/// With passwords off, a guest finds none of the endpoints that take a password, whatever the method, and a right
/// password makes no session.
#[laravel::test(app = nopassword_app)]
async fn without_passwords_a_guest_finds_no_password_endpoint(app: Application) {
    seed_members().await;
    let body = json!({ "email": "ada@example.com", "password": "password", "current_password": "password" });
    for path in PASSWORD_ENDPOINTS {
        for method in EVERY_METHOD {
            let answer = app.request(method.clone(), path).json(body.clone()).await;
            assert_eq!(answer.status().as_u16(), 404, "{method} {path}");
        }
    }
    let tried = app.post("/admin/api/auth/login").json(body.clone()).await;
    tried.assert_status(404);
    app.get("/admin/api/panel")
        .with_cookies_from(&tried)
        .await
        .assert_status(401);
    // The cookies do carry a session: the application's own sign-in makes one that the panel takes.
    let signed = app.post("/login").json(body).await;
    app.get("/admin/api/panel")
        .with_cookies_from(&signed)
        .await
        .assert_status(200);
}

#[laravel::test(app = nopassword_app)]
async fn without_passwords_someone_signed_in_finds_no_password_endpoint(app: Application) {
    seed_members().await;
    let body = json!({ "email": "ada@example.com", "password": "password", "current_password": "password" });
    let signed = app.post("/login").json(body.clone()).await;
    app.get("/admin/api/panel")
        .with_cookies_from(&signed)
        .await
        .assert_status(200);
    for path in PASSWORD_ENDPOINTS {
        for method in EVERY_METHOD {
            let answer = app
                .request(method.clone(), path)
                .with_cookies_from(&signed)
                .json(body.clone())
                .await;
            assert_eq!(answer.status().as_u16(), 404, "{method} {path}");
        }
    }
}

fn own_reset_pages_app() -> Application {
    let panel = members_panel()
        .auth(larakit::auth::<Member>().no_password_reset())
        .plugin(sso::sso("").no_password());
    app_with_routes(panel, |route| {
        for path in ["/admin/forgot-password", "/admin/reset-password/{token}"] {
            route.get(path, |_: Request| async { "The application's own page" });
        }
    })
}

/// With `no_password_reset` the addresses of the forgotten password pages are the application's, also with passwords
/// off.
#[laravel::test(app = own_reset_pages_app)]
async fn no_password_leaves_the_application_its_own_reset_pages(app: Application) {
    seed_members().await;
    for path in ["/admin/forgot-password", "/admin/reset-password/abc"] {
        let page = app.get(path).await;
        page.assert_status(200);
        assert_eq!(page.text(), "The application's own page", "{path}");
    }
    for path in [
        "/admin/api/auth/login",
        "/admin/api/auth/forgot",
        "/admin/api/auth/reset",
    ] {
        app.post(path)
            .json(json!({ "email": "ada@example.com", "password": "password" }))
            .await
            .assert_status(404);
    }
}

fn icons_app() -> Application {
    app_with(
        members_panel()
            .auth(larakit::auth::<Member>())
            .icon("secret", "M1 1h2")
            .icon("unused", "M2 2h2")
            .render_hook(
                "auth.login.after",
                HookItem::text("Secret")
                    .icon("secret")
                    .allow(|r: &Request| r.header("x-visible") == Some("1")),
            )
            .render_hook("topbar.end", HookItem::text("Inside").icon("unused")),
    )
}

/// A guest gets only the icons of the items they see, and nothing of what the panel has elsewhere.
#[laravel::test(app = icons_app)]
async fn the_sign_in_page_has_only_the_icons_of_visible_items(app: Application) {
    let page = || app.get("/admin/login").header("x-inertia", "true");
    let hidden = page().await;
    hidden.assert_status(200);
    let hidden: Value = hidden.json();
    let auth = hidden["props"]["auth"].as_object().unwrap();
    for key in ["hooks", "icons", "plugins"] {
        assert!(!auth.contains_key(key), "with nothing visible: {key}");
    }
    let shown: Value = page().header("x-visible", "1").await.json();
    let auth = &shown["props"]["auth"];
    assert_eq!(auth["icons"], json!({ "secret": "M1 1h2" }));
    assert_eq!(
        auth["hooks"],
        json!({ "auth.login.after": [{ "type": "text", "text": "Secret", "icon": "secret" }] })
    );
}

/// The default the installer writes, Larakit's own pages, needs the user model and nothing else: the pages, the
/// profile and Log out come with it.
#[laravel::test(app = pages_app)]
async fn the_default_sign_in_needs_only_the_user_model(app: Application) {
    let reset = app
        .get("/admin/reset-password/abc?email=ada@example.com")
        .header("x-inertia", "true")
        .await;
    reset.assert_status(200);
    assert_eq!(reset.json()["component"], "larakit/Auth/ResetPassword");
    assert_eq!(reset.json()["props"]["token"], "abc");
    app.get("/admin/login")
        .header("accept", "text/html")
        .await
        .assert_status(200);
}

/// Someone with an IPv6 /64 network has more addresses than anyone could count: they are one for the limits.
#[laravel::test(app = pages_app)]
async fn the_sign_in_limit_counts_an_ipv6_network_once(app: Application) {
    seed_members().await;
    let sign_in = |ip: &str, password: &str| {
        app.post("/admin/api/auth/login")
            .with_ip(ip.parse::<std::net::IpAddr>().unwrap())
            .json(serde_json::json!({"email": "ada@example.com", "password": password}))
    };
    for i in 1..=5 {
        sign_in(&format!("2001:db8:1:2::{i}"), "guess")
            .await
            .assert_status(422);
    }
    sign_in("2001:db8:1:2:8000::9", "password")
        .await
        .assert_status(429);
    sign_in("2001:db8:1:3::1", "password")
        .await
        .assert_status(200);
}
