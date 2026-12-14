//! The visitor's choice of light or dark, kept in a cookie so the server can draw a page in it before the scripts
//! run.

use laravel::cookie::Cookie;
use laravel::http::{IntoResponse, Request, Response};
use laravel::time::ToSpan;

/// One cookie for the whole application, as light or dark is the visitor's preference rather than a panel's. The
/// `web` group encrypts it, which is why the server sets it and the browser's scripts don't.
const COOKIE: &str = "larakit_mode";

/// The visitor's choice of light or dark, or `None` when they follow their system.
pub(crate) fn visitor_mode(request: &Request) -> Option<&'static str> {
    match request.cookie(COOKIE).as_deref() {
        Some("light") => Some("light"),
        Some("dark") => Some("dark"),
        _ => None,
    }
}

/// Keeps the visitor's choice of light, dark or their system's (POST {panel}/mode). It asks for no permission: it
/// is the visitor's own preference, not a change to the panel.
pub(crate) async fn choose(request: Request) -> laravel::Result<Response> {
    #[derive(serde::Deserialize, laravel::validation::Validate)]
    struct Body {
        mode: String,
    }
    let Ok(body) = request.json::<Body>() else {
        return Err(laravel::abort(422));
    };
    let done = ().into_response().with_status(204);
    match body.mode.as_str() {
        "light" | "dark" => Ok(done.with_cookie(Cookie::new(COOKIE, body.mode).max_age(365.days()))),
        "system" => Ok(done.without_cookie(COOKIE)),
        _ => Err(laravel::abort(422)),
    }
}
