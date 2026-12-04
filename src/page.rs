use std::future::Future;
use std::sync::Arc;

use laravel::http::Request;
use serde_json::Value;

use crate::action::BoxFuture;
use crate::permission::{Gate, allows};

type Load = Arc<dyn Fn() -> BoxFuture<laravel::Result<Value>> + Send + Sync>;

/// A page that a plugin adds to the menu.
#[derive(Clone)]
pub struct Page {
    pub(crate) name: &'static str,
    pub(crate) label: &'static str,
    pub(crate) icon: &'static str,
    pub(crate) group: &'static str,
    allow: Arc<dyn Fn(&Request) -> bool + Send + Sync>,
    load: Load,
    pub(crate) gate: Gate,
    pub(crate) permission: String,
}

impl Page {
    /// `name` is in `pages` of the plugin's `larakit.json`. `load` runs each time the page is
    /// opened, and the plugin's component shows its answer, a JSON object.
    pub fn new<F>(
        name: &'static str,
        label: &'static str,
        load: impl Fn() -> F + Send + Sync + 'static,
    ) -> Self
    where
        F: Future<Output = laravel::Result<Value>> + Send + 'static,
    {
        Self {
            name,
            label,
            icon: "",
            group: "",
            allow: Arc::new(|_| true),
            load: Arc::new(move || Box::pin(load())),
            gate: None,
            permission: String::new(),
        }
    }

    /// The page's picture in the menu.
    pub fn icon(mut self, name: &'static str) -> Self {
        self.icon = name;
        self
    }

    /// Puts the page below a heading in the menu.
    pub fn group(mut self, heading: &'static str) -> Self {
        self.group = heading;
        self
    }

    /// Decides who may open the page. The default is everyone in the panel.
    /// It does not cover the plugin's own routes: those check for themselves.
    pub fn allow(mut self, check: impl Fn(&Request) -> bool + Send + Sync + 'static) -> Self {
        self.allow = Arc::new(check);
        self
    }

    pub(crate) fn allowed(&self, request: &Request) -> bool {
        allows(&self.gate, request, &self.permission) && (self.allow)(request)
    }

    pub(crate) async fn data(&self, request: &Request) -> laravel::Result<Value> {
        if !self.allowed(request) {
            return Err(laravel::abort(403));
        }
        (self.load)().await
    }
}
