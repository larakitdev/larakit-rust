use std::future::Future;
use std::sync::Arc;

use laravel::http::{Json, Request};
use laravel::routing::{Params, Router};
use serde_json::{Value, json};

use crate::action::{Action, BoxFuture, execute};
use crate::dashboard::Widget;
use crate::permission::{Gate, Permission, allows};
use crate::plugin::{Installed, segment};
use crate::resource::{define_action, looks};

type Load = Arc<dyn Fn() -> BoxFuture<laravel::Result<Value>> + Send + Sync>;

/// A page of its own in the menu.
///
/// A page added with [`Panel::page`](crate::Panel::page) shows a heading, a description, buttons
/// and widgets, and needs no browser code. A plugin's page loads data with [`Page::load`] and the
/// plugin's component draws it.
#[derive(Clone)]
pub struct Page {
    pub(crate) name: &'static str,
    pub(crate) label: &'static str,
    pub(crate) icon: &'static str,
    pub(crate) group: &'static str,
    description: &'static str,
    pub(crate) widgets: Vec<Widget>,
    pub(crate) actions: Arc<Vec<Action<()>>>,
    allow: Arc<dyn Fn(&Request) -> bool + Send + Sync>,
    pub(crate) load: Option<Load>,
    pub(crate) gate: Gate,
    pub(crate) permission: String,
}

impl Page {
    /// The page's address is `#/{name}`, or `#/{plugin}/{name}` for a plugin's page, whose name
    /// is in `pages` of the plugin's `larakit.json`.
    pub fn new(name: &'static str, label: &'static str) -> Self {
        Self {
            name,
            label,
            icon: "",
            group: "",
            description: "",
            widgets: Vec::new(),
            actions: Arc::new(Vec::new()),
            allow: Arc::new(|_| true),
            load: None,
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

    /// A line of text under the page's heading.
    pub fn description(mut self, text: &'static str) -> Self {
        self.description = text;
        self
    }

    /// Puts widgets on the page, as on the dashboard. Each name is used once on the page.
    pub fn widgets(mut self, widgets: impl IntoIterator<Item = Widget>) -> Self {
        self.widgets = widgets.into_iter().collect();
        self
    }

    /// Puts buttons next to the heading: `Action::new` or `Action::ask` on `()`. Their
    /// permissions are `page.{page}.action.{name}`.
    pub fn actions(mut self, actions: impl IntoIterator<Item = Action<()>>) -> Self {
        self.actions = Arc::new(actions.into_iter().collect());
        self
    }

    /// Decides who may open the page. The default is everyone in the panel.
    /// It does not cover a plugin's own routes: those check for themselves.
    pub fn allow(mut self, check: impl Fn(&Request) -> bool + Send + Sync + 'static) -> Self {
        self.allow = Arc::new(check);
        self
    }

    /// Runs each time a plugin's page is opened, and the plugin's component shows its answer, a
    /// JSON object. Only a plugin's page loads data: a page of the panel shows its widgets.
    pub fn load<F>(mut self, load: impl Fn() -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = laravel::Result<Value>> + Send + 'static,
    {
        self.load = Some(Arc::new(move || Box::pin(load())));
        self
    }

    pub(crate) fn allowed(&self, request: &Request) -> bool {
        allows(&self.gate, request, &self.permission) && (self.allow)(request)
    }

    pub(crate) async fn data(&self, request: &Request) -> laravel::Result<Value> {
        if !self.allowed(request) {
            return Err(laravel::abort(403));
        }
        match &self.load {
            Some(load) => load().await,
            None => Err(laravel::abort(404)),
        }
    }

    /// Checks a page of the panel.
    pub(crate) fn check(&self, installed: &Installed) -> Result<(), String> {
        if self.label.is_empty() {
            return Err(format!("larakit: the page {} has no label", self.name));
        }
        if self.load.is_some() {
            return Err(format!(
                "larakit: the page {} loads data, which only a plugin's page can show; use widgets",
                self.name
            ));
        }
        for (i, w) in self.widgets.iter().enumerate() {
            if !segment(w.name) || self.widgets[..i].iter().any(|v| v.name == w.name) {
                return Err(format!(
                    "larakit: a widget of the page {} needs a unique name of lowercase letters, digits and dashes",
                    self.name
                ));
            }
            w.check(installed)?;
        }
        for (i, a) in self.actions.iter().enumerate() {
            if a.name.is_empty() || self.actions[..i].iter().any(|b| b.name == a.name) {
                return Err(format!(
                    "larakit: the page {} has two actions named {:?}",
                    self.name, a.name
                ));
            }
            looks("action", a.name, a.color, a.icon_only, a.icon)?;
            for kind in a.form.iter().flat_map(|f| f.1.iter()) {
                installed.check("field", kind)?;
            }
        }
        Ok(())
    }

    pub(crate) fn icons(&self) -> impl Iterator<Item = &'static str> + '_ {
        std::iter::once(self.icon).chain(self.actions.iter().map(|a| a.icon))
    }

    pub(crate) fn bind(&mut self, gate: Gate) {
        self.gate = gate;
        self.permission = format!("page.{}", self.name);
    }

    pub(crate) fn permissions(&self) -> Vec<Permission> {
        let name = format!("page.{}", self.name);
        let actions = self
            .actions
            .iter()
            .map(|a| Permission::new(format!("{name}.action.{}", a.name), a.label, self.label));
        std::iter::once(Permission::new(name.clone(), "View", self.label))
            .chain(actions)
            .collect()
    }

    pub(crate) fn define(&self, request: &Request) -> Value {
        let actions: Vec<_> = self
            .actions
            .iter()
            .filter(|a| {
                allows(
                    &self.gate,
                    request,
                    &format!("{}.action.{}", self.permission, a.name),
                ) && a.allowed(request, &())
            })
            .map(|a| define_action(a, request))
            .collect();
        let widgets: Vec<_> = self
            .widgets
            .iter()
            .filter(|w| w.allowed(request))
            .map(Widget::define)
            .collect();
        json!({ "name": self.name, "label": self.label, "icon": self.icon, "group": self.group,
            "description": self.description, "actions": actions, "widgets": widgets })
    }

    pub(crate) fn routes(&self, route: &mut Router, prefix: &str) {
        let base = format!("{prefix}/api/{}", self.name);
        let page = self.clone();
        route.get(
            &format!("{base}/widgets/{{widget}}"),
            move |Params(name): Params<String>, request: Request| {
                let page = page.clone();
                async move {
                    if !page.allowed(&request) {
                        return Err(laravel::abort(403));
                    }
                    match page.widgets.iter().find(|w| w.name == name) {
                        Some(widget) => widget.data(0, &request).await.map(Json),
                        None => Err(laravel::abort(404)),
                    }
                }
            },
        );
        let page = self.clone();
        route.post(
            &format!("{base}/actions/{{action}}"),
            move |Params(name): Params<String>, request: Request| {
                let page = page.clone();
                async move {
                    if !page.allowed(&request) {
                        return Err(laravel::abort(403));
                    }
                    let exists = page.actions.iter().any(|a| a.name == name);
                    let permission = format!("{}.action.{name}", page.permission);
                    if exists && !allows(&page.gate, &request, &permission) {
                        return Err(laravel::abort(403));
                    }
                    execute(&page.actions, &name, request, ())
                        .await
                        .map(|message| Json(json!({ "message": message })))
                }
            },
        );
    }
}
