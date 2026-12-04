//! Permissions by name, such as `posts.update`, and the one check that asks about them.
use std::sync::Arc;

use laravel::axum::{body::Body, http};
use laravel::http::Request;
use serde::Serialize;

/// One thing that a person may be allowed to do, such as `posts.update`.
/// [`Panel::can`](crate::Panel::can) is asked about it by name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Permission {
    pub name: String,
    pub label: String,
    /// Where the permission belongs, such as the label of its screen.
    pub group: String,
}

impl Permission {
    pub(crate) fn new(name: impl Into<String>, label: &str, group: &str) -> Self {
        Self {
            name: name.into(),
            label: label.into(),
            group: group.into(),
        }
    }
}

/// [`Panel::can`](crate::Panel::can). Without it, every permission is given.
pub(crate) type Gate = Option<Arc<dyn Fn(&Request, &str) -> bool + Send + Sync>>;

pub(crate) fn allows(gate: &Gate, request: &Request, permission: &str) -> bool {
    gate.as_ref().is_none_or(|can| can(request, permission))
}

/// The logged-in user, read once for the panel's request.
#[derive(Clone)]
pub(crate) struct LoggedIn(pub(crate) Option<String>);

/// The id of the user logged in on this request, as text, or `None` for a guest.
/// It works in [`Panel::new`](crate::Panel::new)'s `access`, such as
/// `|request| larakit::user_id(request).is_some()`.
pub fn user_id(request: &Request) -> Option<&str> {
    request.extension::<LoggedIn>()?.0.as_deref()
}

/// Reads the logged-in user once. Without authentication, nobody is.
pub(crate) async fn log_in(request: Request) -> Request {
    let id = laravel_http::auth::user_id(&request)
        .await
        .ok()
        .flatten()
        .map(|(id, _)| id.as_str().map_or_else(|| id.to_string(), str::to_owned));
    let mut request = request.into_http();
    request.extensions_mut().insert(LoggedIn(id));
    Request::from_http(request)
}

/// The request, and a copy without its body for a second question about the same visitor.
pub(crate) fn twice(request: Request) -> (Request, Request) {
    let (parts, body) = request.into_http().into_parts();
    let copy = http::Request::from_parts(parts.clone(), Body::empty());
    let request = http::Request::from_parts(parts, body);
    (Request::from_http(request), Request::from_http(copy))
}
