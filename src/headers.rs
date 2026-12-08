//! The headers that every answer of the panel carries.

use std::sync::Arc;

use laravel::http::{Middleware, Next, Request, Response};

/// What every answer of the panel carries, whatever answers it: a page, the JSON API, the sign-in pages, a redirect,
/// an error page drawn by Larakit, by the application or by the framework (such as the 403 of the CSRF middleware). It
/// is global middleware, so it runs before routing and sees the final answer. The panel's answers are those under its
/// path and its own sign-in page, which may live elsewhere. A header the answer already has stays as it is, so an
/// upload's own policy, or one the application sets, wins.
///
/// `content-security-policy` is sent only when the panel has one (`Panel::csp`): the pages are drawn by the
/// application's root view and Vite bundle, so only the application knows what they load.
/// `conformance/headers.json` is the same for Go and Rust.
#[derive(Clone)]
pub(crate) struct SecurityHeaders {
    /// The panel's path, such as `/admin`.
    pub(crate) path: Arc<str>,
    /// The panel's own sign-in page, when it has one.
    pub(crate) login: Option<Arc<str>>,
    pub(crate) csp: Arc<str>,
}

impl SecurityHeaders {
    fn owns(&self, path: &str) -> bool {
        path == &*self.path
            || path
                .strip_prefix(&*self.path)
                .is_some_and(|rest| rest.starts_with('/'))
            || self.login.as_deref() == Some(path)
    }
}

impl Middleware for SecurityHeaders {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let path = request.path().to_owned();
        let mut response = next.run(request).await;
        if !self.owns(&path) {
            return Ok(response);
        }
        let headers = response.headers_mut();
        let mut set = |name: &'static str, value: &str| {
            if let Ok(value) = value.parse() {
                headers.entry(name).or_insert(value);
            }
        };
        set("x-content-type-options", "nosniff");
        set("x-frame-options", "DENY");
        set("referrer-policy", "same-origin");
        // An admin panel is nobody's search result.
        set("x-robots-tag", "noindex");
        if !self.csp.is_empty() {
            set("content-security-policy", &self.csp);
        }
        if path.starts_with(&format!("{}/api/", self.path)) {
            // What an admin saw is not kept on a shared computer.
            set("cache-control", "no-store");
        }
        Ok(response)
    }
}
