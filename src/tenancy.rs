//! Multi-tenancy resolution and request-scoped tenant access.
use std::future::Future;
use std::sync::Arc;

use laravel::http::{IntoResponse, Json, Request, Response};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::action::BoxFuture;
use crate::permission::twice;

/// One tenant available to a visitor of the panel.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tenant {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

impl Tenant {
    /// Creates a tenant with an id and display name.
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            slug: None,
            avatar: None,
            color: None,
        }
    }

    /// Sets the URL-friendly slug for the tenant.
    pub fn slug(mut self, slug: impl Into<String>) -> Self {
        self.slug = Some(slug.into());
        self
    }

    /// Sets the avatar image URL for the tenant.
    pub fn avatar(mut self, avatar: impl Into<String>) -> Self {
        self.avatar = Some(avatar.into());
        self
    }

    /// Sets the badge or accent color for the tenant.
    pub fn color(mut self, color: impl Into<String>) -> Self {
        self.color = Some(color.into());
        self
    }
}

type ResolveTenants = Arc<dyn Fn(Request) -> BoxFuture<laravel::Result<Vec<Tenant>>> + Send + Sync>;

/// Multi-tenancy configuration for a [`Panel`](crate::Panel).
#[derive(Clone)]
pub struct Tenancy {
    resolver: ResolveTenants,
}

impl Tenancy {
    /// Creates a tenancy configuration using an async resolver returning the tenants
    /// accessible on the current request.
    pub fn new<F>(resolver: impl Fn(Request) -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = laravel::Result<Vec<Tenant>>> + Send + 'static,
    {
        Self {
            resolver: Arc::new(move |request| Box::pin(resolver(request))),
        }
    }

    /// Creates a tenancy configuration using a synchronous resolver.
    pub fn sync(resolver: impl Fn(&Request) -> Vec<Tenant> + Send + Sync + 'static) -> Self {
        Self {
            resolver: Arc::new(move |request| {
                let tenants = resolver(&request);
                Box::pin(async move { Ok(tenants) })
            }),
        }
    }

    /// Resolves the allowed tenants and the active one: on a JSON request (`api`) the one named by
    /// `X-Larakit-Tenant` (403 when the visitor may not see it), otherwise the one chosen with the tenant switcher
    /// and kept in the session, or the first allowed tenant.
    pub(crate) async fn resolve(
        &self,
        request: Request,
        api: bool,
    ) -> Result<(Request, Option<String>), laravel::Result<Response>> {
        let (request, copy) = twice(request);
        let requested = request
            .header("x-larakit-tenant")
            .filter(|v| api && !v.trim().is_empty())
            .map(|v| v.trim().to_owned());
        let allowed = match (self.resolver)(copy).await {
            Ok(list) => list,
            Err(err) => return Err(Err(err)),
        };
        let find = |id: &str| allowed.iter().find(|t| t.id == id).cloned();
        let active = match requested {
            Some(id) => match find(&id) {
                Some(found) => Some(found),
                None => {
                    return Err(Ok(Json(json!({
                        "message": DENIED
                    }))
                    .into_response()
                    .with_status(403)));
                }
            },
            // The switcher's choice, while the visitor may still see that tenant.
            None => request
                .extension::<laravel::session::Session>()
                .and_then(|s| s.get::<String>(SESSION_KEY))
                .and_then(|id| find(&id))
                .or_else(|| allowed.first().cloned()),
        };
        let active_id = active.as_ref().map(|t| t.id.clone());
        let mut http_req = request.into_http();
        http_req.extensions_mut().insert(TenancyEnabled);
        http_req.extensions_mut().insert(AllowedTenants(allowed));
        if let Some(t) = active {
            http_req.extensions_mut().insert(t);
        }
        Ok((Request::from_http(http_req), active_id))
    }
}

/// Where the session keeps the tenant chosen with the tenant switcher (POST {panel}/tenant), so pages, a reload,
/// a new tab and the JSON endpoints all show the same tenant.
pub(crate) const SESSION_KEY: &str = "larakit.tenant";

/// The answer to a tenant the visitor may not see.
pub(crate) const DENIED: &str = "You do not have access to this tenant.";

/// Keeps the tenant the visitor chose in the session, if they may see it. Roles belong to a tenant, so a role's
/// preview ends with it.
pub(crate) fn choose(request: &Request, id: &str) -> laravel::Result<Response> {
    let Some(allowed) = request.extension::<AllowedTenants>() else {
        return Err(laravel::abort(404));
    };
    if id.is_empty() || !allowed.0.iter().any(|t| t.id == id) {
        return Ok(Json(json!({ "message": DENIED }))
            .into_response()
            .with_status(403));
    }
    if let Some(session) = request.extension::<laravel::session::Session>() {
        session.put(SESSION_KEY, id);
        session.forget(crate::roles::PREVIEW_KEY);
    }
    Ok(Json(json!({ "tenant": id })).into_response())
}

/// Values accepted by [`Panel::tenancy`](crate::Panel::tenancy).
pub trait IntoTenancy {
    fn into_tenancy(self) -> Tenancy;
}

impl IntoTenancy for Tenancy {
    fn into_tenancy(self) -> Tenancy {
        self
    }
}

impl<F, Fut> IntoTenancy for F
where
    F: Fn(Request) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = laravel::Result<Vec<Tenant>>> + Send + 'static,
{
    fn into_tenancy(self) -> Tenancy {
        Tenancy::new(self)
    }
}

/// Marker inserted into request extensions when panel tenancy is enabled.
#[derive(Clone, Copy)]
pub(crate) struct TenancyEnabled;

/// Allowed tenants for the current request, stored in request extensions for `/api/panel`.
#[derive(Clone)]
pub(crate) struct AllowedTenants(pub(crate) Vec<Tenant>);

/// Serialized tenancy payload included in `/api/panel` only when tenancy is enabled.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PanelTenancy<'a> {
    pub enabled: bool,
    pub tenants: &'a [Tenant],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<&'a str>,
}

/// Returns the active [`Tenant`] for the current request, if tenancy is enabled and one is active.
pub fn tenant(request: &Request) -> Option<&Tenant> {
    request.extension::<Tenant>()
}

/// Returns the active tenant id for the current request, if tenancy is enabled and one is active.
pub fn tenant_id(request: &Request) -> Option<&str> {
    tenant(request).map(|t| t.id.as_str())
}
