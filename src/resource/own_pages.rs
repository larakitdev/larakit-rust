//! A resource's own pages, `list`, `create`, `edit` and `view`, drawn by the application's own React component, with
//! data from the server.

use std::future::Future;
use std::sync::Arc;

use laravel::http::Request;
use serde_json::Value;

use crate::action::BoxFuture;

type Loaded = BoxFuture<laravel::Result<Value>>;
type PlainLoad = Arc<dyn Fn(&Request) -> Loaded + Send + Sync>;
type RecordLoad<M> = Arc<dyn Fn(&Request, M) -> Loaded + Send + Sync>;

/// What a page's load runs: with nothing, or with the record the page shows.
#[doc(hidden)]
pub enum Load<M> {
    Plain(PlainLoad),
    Record(RecordLoad<M>),
}

impl<M> Clone for Load<M> {
    fn clone(&self) -> Self {
        match self {
            Load::Plain(f) => Load::Plain(f.clone()),
            Load::Record(f) => Load::Record(f.clone()),
        }
    }
}

/// What [`ResourcePage::load`] takes: `|| async { ... }` on the list and create pages, and
/// `|post: Post| async move { ... }`, with the record the page shows, on the edit and view pages. `Marker` tells
/// the two apart, and is `()` or `(M,)`.
pub trait PageLoader<M, Marker>: Send + Sync + 'static {
    #[doc(hidden)]
    fn into_load(self) -> Load<M>;
}

impl<M, F, Fut> PageLoader<M, ()> for F
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = laravel::Result<Value>> + Send + 'static,
{
    fn into_load(self) -> Load<M> {
        Load::Plain(Arc::new(move |_| Box::pin(self())))
    }
}

impl<M, F, Fut> PageLoader<M, (M,)> for F
where
    F: Fn(M) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = laravel::Result<Value>> + Send + 'static,
{
    fn into_load(self) -> Load<M> {
        Load::Record(Arc::new(move |_, m| Box::pin(self(m))))
    }
}

/// What [`ResourcePage::load_with_request`] takes: `|request: &Request| ...` on the list and create pages, and
/// `|request: &Request, post: Post| ...` on the edit and view pages. `Marker` is `()` or `(M,)`.
pub trait PageRequestLoader<M, Marker>: Send + Sync + 'static {
    #[doc(hidden)]
    fn into_load(self) -> Load<M>;
}

impl<M, F, Fut> PageRequestLoader<M, ()> for F
where
    F: Fn(&Request) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = laravel::Result<Value>> + Send + 'static,
{
    fn into_load(self) -> Load<M> {
        Load::Plain(Arc::new(move |request| Box::pin(self(request))))
    }
}

impl<M, F, Fut> PageRequestLoader<M, (M,)> for F
where
    F: Fn(&Request, M) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = laravel::Result<Value>> + Send + 'static,
{
    fn into_load(self) -> Load<M> {
        Load::Record(Arc::new(move |request, m| Box::pin(self(request, m))))
    }
}

/// One of a resource's own pages drawn by the application's own React component, for
/// [`Resource::pages`](crate::Resource::pages): `ResourcePage::edit("orders/Edit")` is
/// `resources/js/larakit/components/orders/Edit.tsx`. The component gets everything Larakit's page gets, and
/// `Default`, Larakit's own page, to wrap. Saving, validation, permissions and tenancy stay with the resource's
/// routes. A custom create, edit or view page is always a page of its own, also when the panel's forms open as a
/// dialog or a drawer over the list.
pub struct ResourcePage<M> {
    pub(crate) page: &'static str,
    pub(crate) component: &'static str,
    pub(crate) load: Option<Load<M>>,
}

impl<M> Clone for ResourcePage<M> {
    fn clone(&self) -> Self {
        Self {
            page: self.page,
            component: self.component,
            load: self.load.clone(),
        }
    }
}

impl<M> ResourcePage<M> {
    fn new(page: &'static str, component: &'static str) -> Self {
        Self {
            page,
            component,
            load: None,
        }
    }

    /// The list of the resource's records.
    pub fn list(component: &'static str) -> Self {
        Self::new("list", component)
    }

    /// The form that creates a record.
    pub fn create(component: &'static str) -> Self {
        Self::new("create", component)
    }

    /// The form that changes a record.
    pub fn edit(component: &'static str) -> Self {
        Self::new("edit", component)
    }

    /// A record, read only. The resource needs [`Resource::viewable`](crate::Resource::viewable).
    pub fn view(component: &'static str) -> Self {
        Self::new("view", component)
    }

    /// Runs each time the page is opened, and the page's component gets its answer, a JSON object, as `data`. On
    /// the edit and view pages it takes the record the page shows, `|post: Post| async move { ... }`; on the list
    /// and create pages it takes nothing, `|| async { ... }`. A partial reload of `data` runs it again.
    pub fn load<Marker>(mut self, load: impl PageLoader<M, Marker>) -> Self {
        self.load = Some(load.into_load());
        self
    }

    /// Request-aware variant of [`ResourcePage::load`], passing `&Request` first so callbacks can read user or
    /// tenant context: `|request: &Request, post: Post| ...` or `|request: &Request| ...`.
    pub fn load_with_request<Marker>(mut self, load: impl PageRequestLoader<M, Marker>) -> Self {
        self.load = Some(load.into_load());
        self
    }

    /// Says what is wrong with the page's load, which takes the record exactly where there is one.
    pub(crate) fn check_load(&self, screen: &str) -> Result<(), String> {
        let has_record = matches!(self.page, "edit" | "view");
        match (&self.load, has_record) {
            (Some(Load::Record(_)), false) => Err(format!(
                "larakit: {screen}: page {}: the page has no record, so its load takes none: || async {{ ... }}",
                self.page
            )),
            (Some(Load::Plain(_)), true) => Err(format!(
                "larakit: {screen}: page {}: its load takes the record the page shows: |record| async move {{ ... }}",
                self.page
            )),
            _ => Ok(()),
        }
    }
}

/// The answer of a load, for the component: an empty object for none.
pub(crate) fn object(data: Value) -> Value {
    match data {
        Value::Null => serde_json::json!({}),
        data => data,
    }
}

impl<M: laravel::model::Model> super::Resource<M> {
    /// The answer of the load of the list or create page, for its component's `data`.
    pub(crate) async fn page_data(&self, request: &Request, page: &str) -> laravel::Result<Value> {
        match self.loading_page(page).and_then(|p| p.load.as_ref()) {
            Some(Load::Plain(load)) => Ok(object(load(request).await?)),
            _ => Ok(serde_json::json!({})),
        }
    }

    /// A record as its form or view shows it, with the answer of the page's load when `data` is asked. The load
    /// gets the record the page shows.
    pub(crate) async fn opened(
        &self,
        request: &Request,
        key: &str,
        page: &str,
        data: bool,
    ) -> laravel::Result<(Value, Option<Value>)> {
        let m = self.found(request, key).await?;
        let record = self.shown(request, &m).await?;
        let load = self.loading_page(page).and_then(|p| p.load.as_ref());
        let data = match (data, load) {
            (true, Some(Load::Record(load))) => Some(object(load(request, m).await?)),
            _ => None,
        };
        Ok((record, data))
    }
}
