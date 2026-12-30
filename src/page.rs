use std::future::Future;
use std::sync::Arc;

use laravel::http::{Json, Request};
use laravel::routing::{Params, Router};
use laravel::validation::ValidatesRequest;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::action::{Action, BoxFuture};
use crate::dashboard::Widget;
use crate::form::{self, EDIT, Item, Place};
use crate::permission::{Gate, Permission, allows};
use crate::plugin::{Installed, segment};
use crate::resource::Field;
use crate::rich::{clean_rich_input, rich_keys};

type Load = Arc<dyn Fn(&Request) -> BoxFuture<laravel::Result<Value>> + Send + Sync>;
type Save = Arc<dyn Fn(Request) -> BoxFuture<laravel::Result<String>> + Send + Sync>;

/// A form on a page of the panel: its fields, layout groups, the values it starts with, and what saves it.
#[derive(Clone)]
pub(crate) struct PageForm {
    fields: Arc<Vec<Field<()>>>,
    places: Arc<Vec<Place>>,
    columns: u8,
    /// The input's name and field names, to check the fields against.
    input: Option<(&'static str, &'static [&'static str])>,
    load: Load,
    save: Save,
}

/// A page of its own in the menu.
///
/// A page added with [`Panel::page`](crate::Panel::page) shows a heading, a description, buttons
/// and widgets, and needs no browser code. A page with [`Page::component`] is drawn by the
/// application's own React component instead, with the data that [`Page::load`] gives, and runs
/// the page's actions and [`Page::calls`] from the browser. A plugin's page loads data with
/// [`Page::load`] and the plugin's component draws it.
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
    pub(crate) form: Option<PageForm>,
    pub(crate) component: &'static str,
    pub(crate) calls: Arc<Vec<Action<()>>>,
    pub(crate) gate: Gate,
    pub(crate) permission: String,
}

impl Page {
    /// The page's address is `{panel}/{name}`, or `{panel}/{plugin}/{name}` for a plugin's page, whose name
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
            form: None,
            component: "",
            calls: Arc::new(Vec::new()),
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

    /// Draws the page's body with the application's own React component:
    /// `.component("pages/Report")` is `resources/js/larakit/components/pages/Report.tsx`. Larakit
    /// draws the menu, the heading, the description and the buttons of [`Page::actions`]; the
    /// component gets the answer of [`Page::load`] as `data`, and `run`, which runs an action or a
    /// call of the page. A page with a component has no widgets or form.
    pub fn component(mut self, name: &'static str) -> Self {
        self.component = name;
        self
    }

    /// What the page's component runs on the server with `run(name, payload)`, which are not
    /// buttons: [`Action::call`] makes one, and any `Action<()>` will do. Their permissions are
    /// `page.{page}.action.{name}`, as the buttons'.
    pub fn calls(mut self, calls: impl IntoIterator<Item = Action<()>>) -> Self {
        self.calls = Arc::new(calls.into_iter().collect());
        self
    }

    /// The page's buttons and calls, which run at the page's `actions/{name}`.
    fn runnable(&self) -> impl Iterator<Item = &Action<()>> {
        self.actions.iter().chain(self.calls.iter())
    }

    /// Runs each time the page is opened, and the page's component gets its answer, a JSON
    /// object, as `data`: the application's component that [`Page::component`] names, or a
    /// plugin's. A page without a component shows its widgets instead, and can't load data. A
    /// partial reload of `data` runs it again.
    pub fn load<F>(self, load: impl Fn() -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = laravel::Result<Value>> + Send + 'static,
    {
        self.load_with_request(move |_| load())
    }

    /// Request-aware variant of [`Page::load`], passing `&Request` so callbacks can read user or
    /// tenant context.
    pub fn load_with_request<F>(
        mut self,
        load: impl Fn(&Request) -> F + Send + Sync + 'static,
    ) -> Self
    where
        F: Future<Output = laravel::Result<Value>> + Send + 'static,
    {
        self.load = Some(Arc::new(move |request| Box::pin(load(request))));
        self
    }

    /// Puts a form on the page, with a Save button. `items` accepts fields and layout groups
    /// such as [`section`](crate::section), [`tabs`](crate::tabs), [`fieldset`](crate::fieldset)
    /// and [`grid`](crate::grid).
    pub fn form<In, V, L, LF, S, SF, I>(
        self,
        items: impl IntoIterator<Item = I>,
        load: L,
        save: S,
    ) -> Self
    where
        I: Into<Item<()>>,
        In: DeserializeOwned + ValidatesRequest + Send + 'static,
        V: Serialize,
        L: Fn() -> LF + Send + Sync + 'static,
        LF: Future<Output = laravel::Result<V>> + Send + 'static,
        S: Fn(In) -> SF + Send + Sync + 'static,
        SF: Future<Output = laravel::Result<String>> + Send + 'static,
    {
        self.form_with_request(items, move |_| load(), move |_, input| save(input))
    }

    /// Request-aware variant of [`Page::form`], passing `&Request` to both `load` and `save`.
    pub fn form_with_request<In, V, L, LF, S, SF, I>(
        mut self,
        items: impl IntoIterator<Item = I>,
        load: L,
        save: S,
    ) -> Self
    where
        I: Into<Item<()>>,
        In: DeserializeOwned + ValidatesRequest + Send + 'static,
        V: Serialize,
        L: Fn(&Request) -> LF + Send + Sync + 'static,
        LF: Future<Output = laravel::Result<V>> + Send + 'static,
        S: Fn(&Request, In) -> SF + Send + Sync + 'static,
        SF: Future<Output = laravel::Result<String>> + Send + 'static,
    {
        let save = Arc::new(save);
        let load: Load = Arc::new(move |request: &Request| {
            let values = load(request);
            Box::pin(async move { Ok(serde_json::to_value(values.await?)?) })
        });
        let again = load.clone();
        let items: Vec<Item<()>> = items.into_iter().map(Into::into).collect();
        let mut fields = Vec::new();
        let places = form::layout(items, &mut fields);
        let rich = rich_keys(&fields);
        let named = crate::labels::labels(&fields);
        self.form = Some(PageForm {
            fields: Arc::new(fields),
            places: Arc::new(places),
            columns: 1,
            input: crate::input::of::<In>(),
            load,
            save: Arc::new(move |mut request: Request| {
                let (save, named, load) = (save.clone(), named.clone(), again.clone());
                clean_rich_input(&mut request, &rich);
                Box::pin(async move {
                    let (request, copy) = crate::permission::twice(request);
                    let input = crate::labels::validated_with::<In>(
                        &request,
                        &named,
                        Some(async { load(&copy).await }),
                    )
                    .await?;
                    save(&copy, input).await
                })
            }),
        });
        self
    }

    /// How many fields sit side by side on top level of the page form.
    pub fn form_columns(mut self, n: u8) -> Self {
        if let Some(form) = &mut self.form {
            form.columns = n;
        }
        self
    }

    fn can_save(&self, request: &Request) -> bool {
        allows(&self.gate, request, &format!("{}.save", self.permission))
    }

    /// The values the form starts with. A secret field, such as a password, starts empty.
    async fn values(&self, request: &Request) -> laravel::Result<Value> {
        let Some(form) = &self.form else {
            return Err(laravel::abort(404));
        };
        if !self.allowed(request) {
            return Err(laravel::abort(403));
        }
        let all = (form.load)(request).await?;
        let Value::Object(all) = all else {
            return Err(laravel::Error::msg(format!(
                "larakit: the form of the page {} loads a value that is not an object",
                self.name
            )));
        };
        let values: Map<String, Value> = form
            .fields
            .iter()
            .filter(|f| !f.form.secret() && f.form.seen(EDIT, request))
            .map(|f| (f.key.into(), all.get(f.key).cloned().unwrap_or(Value::Null)))
            .collect();
        Ok(json!({ "values": values }))
    }

    async fn save(&self, request: Request) -> laravel::Result<Value> {
        let Some(form) = &self.form else {
            return Err(laravel::abort(404));
        };
        if !self.allowed(&request) || !self.can_save(&request) {
            return Err(laravel::abort(403));
        }
        // What the visitor may not change stays as it was, and what is no field is dropped.
        let closed: Vec<&Field<()>> = form
            .fields
            .iter()
            .filter(|f| !f.form.open(EDIT, &request))
            .collect();
        let mut kept = Map::new();
        if !closed.is_empty()
            && let Value::Object(all) = (form.load)(&request).await?
        {
            for f in closed.iter().filter(|f| !f.form.secret()) {
                if let Some(v) = all.get(f.key) {
                    kept.insert(f.key.into(), v.clone());
                }
            }
        }
        let mut request = request;
        let keys: Vec<_> = closed.iter().map(|f| f.key).collect();
        let all = form.fields.iter().map(|f| f.key).collect();
        crate::chosen::Known {
            own: keys.iter().map(|key| (*key).to_owned()).collect(),
            ..Default::default()
        }
        .put(&mut request);
        form::guard(&mut request, keys, kept, all)?;
        let message = (form.save)(request).await?;
        Ok(json!({ "message": message }))
    }

    pub(crate) fn allowed(&self, request: &Request) -> bool {
        allows(&self.gate, request, &self.permission) && (self.allow)(request)
    }

    /// What the page's load answers, for its component: an empty object without one.
    pub(crate) async fn data(&self, request: &Request) -> laravel::Result<Value> {
        if !self.allowed(request) {
            return Err(laravel::abort(403));
        }
        match &self.load {
            Some(load) => match load(request).await? {
                Value::Null => Ok(json!({})),
                data => Ok(data),
            },
            None => Ok(json!({})),
        }
    }

    /// Whether a component draws the page, which then comes with its data.
    pub(crate) fn drawn(&self) -> bool {
        !self.component.is_empty() || self.load.is_some()
    }

    /// Checks a page of the panel.
    pub(crate) fn check(&self, installed: &Installed) -> Result<(), String> {
        if self.label.is_empty() {
            return Err(format!("larakit: the page {} has no label", self.name));
        }
        if !self.component.is_empty() {
            crate::custom::check(&format!("page {}", self.name), self.component, None, "")?;
            if !self.widgets.is_empty() || self.form.is_some() {
                return Err(format!(
                    "larakit: the page {} has a component, which draws all of it, so it can't have widgets or a form",
                    self.name
                ));
            }
        } else if self.load.is_some() {
            return Err(format!(
                "larakit: the page {} loads data, which only a page with a component can show; name it with component, or use widgets",
                self.name
            ));
        } else if !self.calls.is_empty() {
            return Err(format!(
                "larakit: the page {} has calls, which only a page with a component runs; name it with component",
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
        self.check_actions(installed)?;
        if let Some(form) = &self.form {
            if form.fields.is_empty() {
                return Err(format!(
                    "larakit: the form of the page {} has no fields",
                    self.name
                ));
            }
            if !(1..=12).contains(&form.columns) {
                return Err(format!(
                    "larakit: page {}: a form has from 1 to 12 columns",
                    self.name
                ));
            }
            form::check(self.name, &form.fields, &form.places)?;
            for (i, f) in form.fields.iter().enumerate() {
                if form.fields[..i].iter().any(|g| g.key == f.key) {
                    return Err(format!(
                        "larakit: the form of the page {} has two fields named {}",
                        self.name, f.key
                    ));
                }
                let odd = f.choosing.remote.is_some() || f.choosing.creating.is_some();
                if odd || f.file.is_some() || f.kind == "hidden" {
                    return Err(format!(
                        "larakit: page {}: a field of a page's form can't be remote, create options, be hidden or upload files",
                        self.name
                    ));
                }
                f.check_row_secrets()?;
                f.choosing.check(f.key, f.kind)?;
                installed.check("field", f.kind)?;
                if let Some(children) = &f.repeater {
                    for child in children.iter() {
                        let odd =
                            child.choosing.remote.is_some() || child.choosing.creating.is_some();
                        if odd || child.kind == "hidden" {
                            return Err(format!(
                                "larakit: page {}: field {}.{} of a page's form can't be remote, create options, be hidden or upload files",
                                self.name, f.key, child.key
                            ));
                        }
                        installed.check("field", child.kind)?;
                    }
                }
            }
            crate::input::check(&format!("page {}", self.name), form.input, &form.fields)?;
        }
        Ok(())
    }

    /// Checks the page's buttons and calls, whose names are one list.
    pub(crate) fn check_actions(&self, installed: &Installed) -> Result<(), String> {
        let all: Vec<&Action<()>> = self.runnable().collect();
        for (i, a) in all.iter().enumerate() {
            if a.name.is_empty() || all[..i].iter().any(|b| b.name == a.name) {
                return Err(format!(
                    "larakit: the page {} has two actions named {}",
                    self.name, a.name
                ));
            }
            a.meta.check("action")?;
            if let Some(form) = &a.form {
                (form.check)()?;
                for kind in &form.kinds {
                    installed.check("field", kind)?;
                }
            }
        }
        Ok(())
    }

    /// The component types the page uses, which the panel checks.
    pub(crate) fn types(&self) -> Vec<(&'static str, &'static str)> {
        let widgets = self.widgets.iter().flat_map(Widget::types);
        let actions = self
            .runnable()
            .flat_map(|a| a.form.iter().flat_map(|f| f.kinds.iter()));
        widgets.chain(actions.map(|k| ("field", *k))).collect()
    }

    pub(crate) fn icons(&self) -> impl Iterator<Item = &'static str> + '_ {
        let action_icons = self
            .runnable()
            .flat_map(|a| a.form.iter().flat_map(|f| f.icons.iter().copied()));
        let form_icons = self.form.iter().flat_map(|form| {
            form.fields
                .iter()
                .flat_map(crate::resource::Field::icons)
                .chain(Place::icons(&form.places))
        });
        let widget_icons = self.widgets.iter().flat_map(Widget::icons);
        std::iter::once(self.icon)
            .chain(self.runnable().map(|a| a.icon))
            .chain(action_icons)
            .chain(form_icons)
            .chain(widget_icons)
    }

    pub(crate) fn bind(&mut self, gate: Gate) {
        self.bind_as(gate, format!("page.{}", self.name));
    }

    /// Gives the page its permission, which its buttons' start with.
    pub(crate) fn bind_as(&mut self, gate: Gate, permission: String) {
        self.gate = gate;
        self.permission = permission;
    }

    pub(crate) fn permissions(&self) -> Vec<Permission> {
        self.permissions_as(format!("page.{}", self.name), self.label, "View")
    }

    /// The permissions of the page, named `name` and its buttons below it, in `group`.
    pub(crate) fn permissions_as(
        &self,
        name: String,
        group: &'static str,
        label: &'static str,
    ) -> Vec<Permission> {
        let actions = self
            .runnable()
            .map(|a| Permission::new(format!("{name}.action.{}", a.name), a.label, group));
        let save = self
            .form
            .as_ref()
            .map(|_| Permission::new(format!("{name}.save"), "Save", group));
        std::iter::once(Permission::new(name.clone(), label, group))
            .chain(save)
            .chain(actions)
            .collect()
    }

    /// The page's buttons that the visitor may run.
    pub(crate) fn buttons(&self, request: &Request) -> Vec<Value> {
        self.actions
            .iter()
            .filter(|a| {
                allows(
                    &self.gate,
                    request,
                    &format!("{}.action.{}", self.permission, a.name),
                ) && a.allowed(request, &())
            })
            .map(|a| a.define(request))
            .collect()
    }

    pub(crate) fn define(&self, request: &Request) -> Value {
        let actions = self.buttons(request);
        let widgets: Vec<_> = self
            .widgets
            .iter()
            .filter(|w| w.allowed(request))
            .map(|w| w.define(request))
            .collect();
        let mut v = json!({ "name": self.name, "label": self.label, "icon": self.icon, "group": self.group,
            "description": self.description, "actions": actions, "widgets": widgets });
        if !self.component.is_empty() {
            v["component"] = self.component.into();
        }
        if let Some(form) = &self.form {
            let fields: Vec<_> = form
                .fields
                .iter()
                .filter(|f| f.form.seen(EDIT, request))
                .map(|f| f.define(request))
                .collect();
            v["form"] = json!({
                "fields": fields,
                "items": Place::define(&form.places),
                "columns": form.columns,
                "canSave": self.can_save(request),
            });
        }
        v
    }

    pub(crate) fn routes(&self, route: &mut Router, prefix: &str) {
        let base = format!("{prefix}/api/{}", self.name);
        let page = self.clone();
        route.get(
            &format!("{base}/widgets/{{widget}}"),
            move |Params(name): Params<String>, request: Request| {
                let page = page.clone();
                async move { page.widget(&name, &request).await.map(Json) }
            },
        );
        if self.form.is_some() {
            let page = self.clone();
            route.get(&format!("{base}/form"), move |request: Request| {
                let page = page.clone();
                async move { page.values(&request).await.map(Json) }
            });
            let page = self.clone();
            route.post(&format!("{base}/form"), move |request: Request| {
                let page = page.clone();
                async move { page.save(request).await.map(Json) }
            });
        }
        self.action_routes(route, &base);
    }

    /// Where the page's buttons and calls run: `{base}/actions/{name}`. A plugin's page has them
    /// at `{p}/api/{plugin}/{page}`.
    pub(crate) fn action_routes(&self, route: &mut Router, base: &str) {
        let page = self.clone();
        crate::action::action_routes(
            route,
            &format!("{base}/actions/{{action}}"),
            move |Params((name, _)): Params<(String, Option<String>)>, request: Request| {
                let page = page.clone();
                async move { page.act(&name, request).await }
            },
        );
    }

    /// What a widget of the page shows.
    pub(crate) async fn widget(&self, name: &str, request: &Request) -> laravel::Result<Value> {
        if !self.allowed(request) {
            return Err(laravel::abort(403));
        }
        match self.widgets.iter().find(|w| w.name == name) {
            Some(widget) => widget.data(0, request).await,
            None => Err(laravel::abort(404)),
        }
    }

    /// Runs a button of the page.
    pub(crate) async fn act(
        &self,
        name: &str,
        request: Request,
    ) -> laravel::Result<laravel::http::Response> {
        if !self.allowed(&request) {
            return Err(laravel::abort(403));
        }
        let Some(action) = self.runnable().find(|a| a.name == name) else {
            return Err(laravel::abort(404));
        };
        let permission = format!("{}.action.{name}", self.permission);
        if !allows(&self.gate, &request, &permission) {
            return Err(laravel::abort(403));
        }
        let answer = crate::action::run_action(action, request, ()).await?;
        Ok(answer.or_said(|message| json!({ "message": message })))
    }
}
