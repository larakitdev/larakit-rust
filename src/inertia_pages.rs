//! The panel's screens are also Inertia pages at their own addresses, drawn by `@larakit/react` in the
//! application's own frontend: `/admin/orders` lists, `/admin/orders/create` and `/admin/orders/7/edit` open the
//! form as a modal over the list. They answer with what the JSON endpoints answer, so every rule of those holds
//! here too. The pages need the application's Inertia middleware in the `web` group.

use std::collections::HashMap;
use std::sync::Arc;

use laravel::http::{IntoResponse, Method, Redirect, Request, Response};
use laravel::inertia::{self, IntoProp};
use laravel::model::Model;
use laravel::routing::{Params, Router};
use serde_json::{Map, Value, json};

use crate::action::{BoxFuture, run_action};
use crate::resource::{Resource, Screen};

/// What the panel tells the browser about itself: its menu, theme, user and screens.
pub(crate) type Definition =
    Arc<dyn Fn(Request) -> BoxFuture<laravel::Result<Value>> + Send + Sync>;

/// The Inertia page component of a screen's list, with a record's form or view as a modal over it.
pub const INDEX_PAGE: &str = "larakit/Resource/Index";

/// A future of a screen's handler that borrows the screen and the request.
pub(crate) type Fut<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// A screen that has a list, which the Inertia pages draw. A screen with a form also opens a record's form and
/// view over its list; one with actions runs them from a row.
pub(crate) trait ListScreen: Send + Sync + 'static {
    fn key(&self) -> &'static str;
    fn seen(&self, request: &Request) -> laravel::Result<()>;
    fn describe(&self, request: &Request) -> Value;
    fn list<'a>(&'a self, request: &'a Request) -> Fut<'a, laravel::Result<Value>>;
    /// Whether a field of the form lists the roles, which are read from the database first.
    fn lists_roles(&self) -> bool {
        false
    }
    /// Whether a row's actions run here.
    fn acts(&self) -> bool {
        false
    }
    /// Runs a row's action, with the message to show.
    fn act(
        &self,
        request: Request,
        id: String,
        action: String,
    ) -> Fut<'_, laravel::Result<String>> {
        let _ = (request, id, action);
        Box::pin(async { Err(laravel::abort(404)) })
    }
    /// Whether the screen has a form.
    fn forms(&self) -> bool {
        false
    }
    fn may_create(&self, request: &Request) -> bool {
        let _ = request;
        false
    }
    /// Whether the screen creates records at all; one that doesn't has no create page.
    fn creatable(&self) -> bool {
        true
    }
    fn record<'a>(&'a self, request: &'a Request, id: &'a str) -> Fut<'a, laravel::Result<Value>> {
        let _ = (request, id);
        Box::pin(async { Err(laravel::abort(404)) })
    }
    fn create(&self, request: Request) -> Fut<'_, laravel::Result<Response>> {
        let _ = request;
        Box::pin(async { Err(laravel::abort(404)) })
    }
    fn update(&self, id: String, request: Request) -> Fut<'_, laravel::Result<Response>> {
        let _ = (id, request);
        Box::pin(async { Err(laravel::abort(404)) })
    }
    /// The pages each record has, such as `/admin/posts/7/history`.
    fn record_pages(&self) -> Arc<Vec<crate::page::Page>> {
        Arc::new(Vec::new())
    }
    /// Whether the screen's own page, `list`, `create`, `edit` or `view`, has a load, whose answer is its `data`.
    fn loads(&self, page: &str) -> bool {
        let _ = page;
        false
    }
    /// The answer of the load of the list or create page.
    fn page_data<'a>(
        &'a self,
        request: &'a Request,
        page: &'a str,
    ) -> Fut<'a, laravel::Result<Value>> {
        let _ = (request, page);
        Box::pin(async { Ok(json!({})) })
    }
    /// A record as its form or view shows it, with the answer of the page's load when `data` is asked.
    fn opened<'a>(
        &'a self,
        request: &'a Request,
        id: &'a str,
        page: &'a str,
        data: bool,
    ) -> Fut<'a, laravel::Result<(Value, Option<Value>)>> {
        let _ = (page, data);
        Box::pin(async move { Ok((self.record(request, id).await?, None)) })
    }
}

impl<M: Model> ListScreen for Resource<M> {
    fn key(&self) -> &'static str {
        self.name
    }
    fn seen(&self, request: &Request) -> laravel::Result<()> {
        Resource::seen(self, request)
    }
    fn describe(&self, request: &Request) -> Value {
        Screen::define(self, request)
    }
    fn list<'a>(&'a self, request: &'a Request) -> Fut<'a, laravel::Result<Value>> {
        Box::pin(self.index(request))
    }
    fn lists_roles(&self) -> bool {
        Screen::roles_field(self)
    }
    fn acts(&self) -> bool {
        true
    }
    fn act(
        &self,
        request: Request,
        id: String,
        action: String,
    ) -> Fut<'_, laravel::Result<String>> {
        Box::pin(async move {
            let model = self.found(&request, &id).await?;
            let Some(found) = self.all_actions().find(|a| a.name == action) else {
                return Err(laravel::abort(404));
            };
            if !self.allows(&request, &format!("action.{action}")) {
                return Err(laravel::abort(403));
            }
            let words = crate::words::of(&request);
            // The Inertia address of an action has no `uploads/{field}`: its message is all it answers.
            let crate::action::Answer::Said(message) = run_action(found, request, model).await?
            else {
                return Err(laravel::abort(404));
            };
            Ok(match words.word(&message) {
                said if said.is_empty() => words.say("form.done", &[]),
                said => said,
            })
        })
    }
    fn forms(&self) -> bool {
        true
    }
    fn may_create(&self, request: &Request) -> bool {
        self.can_create(request)
    }
    fn creatable(&self) -> bool {
        self.is_creatable()
    }
    fn record<'a>(&'a self, request: &'a Request, id: &'a str) -> Fut<'a, laravel::Result<Value>> {
        Box::pin(self.show(request, id))
    }
    fn create(&self, request: Request) -> Fut<'_, laravel::Result<Response>> {
        Box::pin(self.store(request))
    }
    fn update(&self, id: String, request: Request) -> Fut<'_, laravel::Result<Response>> {
        Box::pin(async move { self.edit(&id, request).await })
    }
    fn record_pages(&self) -> Arc<Vec<crate::page::Page>> {
        self.bound_record_pages()
    }
    fn loads(&self, page: &str) -> bool {
        self.loading_page(page).is_some()
    }
    fn page_data<'a>(
        &'a self,
        request: &'a Request,
        page: &'a str,
    ) -> Fut<'a, laravel::Result<Value>> {
        Box::pin(Resource::page_data(self, request, page))
    }
    fn opened<'a>(
        &'a self,
        request: &'a Request,
        id: &'a str,
        page: &'a str,
        data: bool,
    ) -> Fut<'a, laravel::Result<(Value, Option<Value>)>> {
        Box::pin(Resource::opened(self, request, id, page, data))
    }
}

/// Registers a screen's Inertia pages: its list, and a record's form, view and pages over it.
pub(crate) fn page_routes(
    s: Arc<dyn ListScreen>,
    route: &mut Router,
    prefix: &str,
    panel: Definition,
) {
    let base = format!("{prefix}/{}", s.key());
    let list = base.clone();
    let path: Arc<str> = prefix.into();

    let (sc, p, at) = (s.clone(), panel.clone(), path.clone());
    route.get(&base, move |request: Request| {
        let (s, p, at) = (sc.clone(), p.clone(), at.clone());
        async move {
            s.seen(&request)?;
            let data = plain_data(&s, &request, "list").await?;
            list_page(s, p, &at, request, Value::Null, data).await
        }
    });

    if s.acts() {
        let (sc, at) = (s.clone(), list.clone());
        route.post(
            &format!("{base}/{{id}}/actions/{{action}}"),
            move |Params((id, action)): Params<(String, String)>, request: Request| {
                let (s, at) = (sc.clone(), at.clone());
                async move {
                    s.seen(&request)?;
                    let back = list_url(&at, &request);
                    let message = s.act(request, id, action).await?;
                    flash("success", message)?;
                    Ok::<_, laravel::Error>(Redirect::to(back).status(303).into_response())
                }
            },
        );
    }

    if !s.forms() {
        return;
    }

    // A form on a record's pages, sent before the scripts run, goes back to its page (see early_form).
    let sc = s.clone();
    let early = move |request: Request| {
        let s = sc.clone();
        async move {
            s.seen(&request)?;
            early_form(request).await
        }
    };
    route.post(&format!("{base}/create"), early.clone());
    let (sc, p, at) = (s.clone(), panel.clone(), path.clone());
    route.get(&format!("{base}/create"), move |request: Request| {
        let (s, p, at) = (sc.clone(), p.clone(), at.clone());
        async move {
            s.seen(&request)?;
            if !s.creatable() {
                // A resource that never creates has no create page.
                return Err(laravel::abort(404));
            }
            if !s.may_create(&request) {
                return Err(laravel::abort(403));
            }
            let data = plain_data(&s, &request, "create").await?;
            list_page(s, p, &at, request, json!({ "mode": "create" }), data).await
        }
    });

    route.post(&format!("{base}/{{id}}"), early.clone());
    let (sc, p, at, own) = (s.clone(), panel.clone(), path.clone(), list.clone());
    route.get(
        &format!("{base}/{{id}}"),
        move |Params(id): Params<String>, request: Request| {
            let (s, p, at, own) = (sc.clone(), p.clone(), at.clone(), own.clone());
            async move {
                s.seen(&request)?;
                if s.describe(&request)["view"] != json!(true) {
                    // Without a view, a record's address is its form.
                    let mut to = format!("{own}/{}/edit", segment_escape(&id));
                    if let Some(query) = request.uri().query().filter(|q| !q.is_empty()) {
                        to = format!("{to}?{query}");
                    }
                    return Ok(Redirect::to(to).into_response());
                }
                let wanted = s.loads("view") && asked(&request, INDEX_PAGE)("data");
                let (record, data) = s.opened(&request, &id, "view", wanted).await?;
                list_page(
                    s,
                    p,
                    &at,
                    request,
                    json!({ "mode": "view", "record": record }),
                    data,
                )
                .await
            }
        },
    );

    route.post(&format!("{base}/{{id}}/edit"), early.clone());
    let (sc, p, at) = (s.clone(), panel.clone(), path.clone());
    route.get(
        &format!("{base}/{{id}}/edit"),
        move |Params(id): Params<String>, request: Request| {
            let (s, p, at) = (sc.clone(), p.clone(), at.clone());
            async move {
                s.seen(&request)?;
                let wanted = s.loads("edit") && asked(&request, INDEX_PAGE)("data");
                let (record, data) = s.opened(&request, &id, "edit", wanted).await?;
                list_page(
                    s,
                    p,
                    &at,
                    request,
                    json!({ "mode": "edit", "record": record }),
                    data,
                )
                .await
            }
        },
    );

    for page in s.record_pages().iter() {
        let name = page.name;
        route.post(&format!("{base}/{{id}}/{name}"), early.clone());
        let (sc, p, at, own) = (s.clone(), panel.clone(), path.clone(), list.clone());
        route.get(
            &format!("{base}/{{id}}/{name}"),
            move |Params(id): Params<String>, request: Request| {
                let (s, p, at, own) = (sc.clone(), p.clone(), at.clone(), own.clone());
                async move {
                    s.seen(&request)?;
                    let pages = s.record_pages();
                    let Some(page) = pages.iter().find(|pg| pg.name == name) else {
                        return Err(laravel::abort(404));
                    };
                    if !page.allowed(&request) {
                        return Err(laravel::abort(403));
                    }
                    s.record(&request, &id).await?;
                    let label = s.describe(&request)["label"].clone();
                    let mut props = inertia::Props::new();
                    props.insert("page", page.define(&request));
                    props.insert(
                        "at",
                        format!("{}/{}/pages/{name}", s.key(), segment_escape(&id)),
                    );
                    props.insert("back", json!({ "href": own, "label": label }));
                    props.insert("record", id);
                    render(&p, &at, PANEL_PAGE, props, request, None).await
                }
            },
        );
    }

    let (sc, at) = (s.clone(), list.clone());
    route.post(&base, move |request: Request| {
        let (s, at) = (sc.clone(), at.clone());
        async move {
            s.seen(&request)?;
            let (back, message) = (
                list_url(&at, &request),
                crate::words::say(&request, "table.created"),
            );
            let res = s.create(request).await?;
            saved(&res, back, message)
        }
    });

    let (sc, at) = (s, list);
    route.put(
        &format!("{base}/{{id}}"),
        move |Params(id): Params<String>, request: Request| {
            let (s, at) = (sc.clone(), at.clone());
            async move {
                s.seen(&request)?;
                let (back, message) = (
                    list_url(&at, &request),
                    crate::words::say(&request, "form.saved"),
                );
                let changed = crate::words::say(&request, "server.changed");
                let res = s.update(id, request).await?;
                if res.status().as_u16() == 409 {
                    // Someone else saved the record since the form was opened.
                    flash("danger", changed)?;
                    return Ok(Redirect::back().status(303).into_response());
                }
                saved(&res, back, message)
            }
        },
    );
}

/// A path segment, escaped for an address.
fn segment_escape(segment: &str) -> String {
    form_urlencoded::byte_serialize(segment.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}

/// One of the panel's Inertia pages, with the panel as the `larakit` prop. `def` is the panel's definition when
/// the handler has it already.
pub(crate) async fn render(
    panel: &Definition,
    path: &str,
    component: &str,
    mut props: inertia::Props,
    request: Request,
    def: Option<Value>,
) -> laravel::Result<Response> {
    if asked(&request, component)("larakit") {
        let def = match def {
            Some(def) => def,
            None => panel(request).await?,
        };
        props.insert("larakit", once("larakit", panel_prop(path, def)));
    }
    props.insert("path", path);
    Ok(inertia::render(component, props).into_response())
}

/// The list of a screen, with the form open over it when `modal` is given.
async fn list_page(
    s: Arc<dyn ListScreen>,
    panel: Definition,
    path: &str,
    request: Request,
    modal: Value,
    data: Option<Value>,
) -> laravel::Result<Response> {
    let table = s.list(&request).await?;
    // The panel and the screen change only with a deploy, a permission or the language, so a partial reload of
    // the table leaves them out, and a visit to another page sends them only to a browser that doesn't hold them.
    let wanted = asked(&request, INDEX_PAGE);
    // A roles field lists the roles, which are read from the database first, as for the panel's definition.
    let request = match wanted("screen")
        && s.lists_roles()
        && request
            .extension::<crate::RolesScreen>()
            .is_some_and(|r| r.can_update(&request))
    {
        true => {
            let choices = crate::rolesfield::choices(&request).await;
            let mut request = request.into_http();
            request.extensions_mut().insert(choices);
            Request::from_http(request)
        }
        false => request,
    };
    let screen = wanted("screen").then(|| s.describe(&request));
    let query = list_query(&request);
    let larakit = match wanted("larakit") {
        true => Some(panel_prop(path, panel(request).await?)),
        false => None,
    };
    let mut props = inertia::Props::new();
    if let Some(larakit) = larakit {
        props.insert("larakit", once("larakit", larakit));
    }
    if let Some(screen) = screen {
        props.insert("screen", once("screen", screen));
    }
    props.insert("path", path);
    props.insert("table", table);
    props.insert("query", query);
    props.insert("modal", modal);
    if let Some(data) = data {
        props.insert("data", data);
    }
    Ok(inertia::render(INDEX_PAGE, props).into_response())
}

/// The answer of the load of the list or create page, when the page has one and the visit asks for its `data`, as
/// a panel page's: a partial reload of `data` runs it again.
async fn plain_data(
    s: &Arc<dyn ListScreen>,
    request: &Request,
    page: &str,
) -> laravel::Result<Option<Value>> {
    match s.loads(page) && asked(request, INDEX_PAGE)("data") {
        true => Ok(Some(s.page_data(request, page).await?)),
        false => Ok(None),
    }
}

/// The version of the props of Larakit's Inertia pages, as `larakit.protocol` on every page. The JSON endpoints,
/// such as `{p}/api/panel`, keep protocol 1.
const PROTOCOL: u32 = 2;

/// What the `larakit` prop keeps of the panel's definition: what draws the layout around a page.
const PANEL_KEYS: [&str; 21] = [
    "name",
    "logo",
    "logoDark",
    "icons",
    "locale",
    "dir",
    "messages",
    "dates",
    "theme",
    "layout",
    "parts",
    "user",
    "userMenu",
    "links",
    "notifications",
    "profile",
    "topbarActions",
    "preview",
    "hooks",
    "tenancy",
    "mode",
];

/// Puts the entries of the menu in the order of their groups: those without a group, then the
/// groups of `order`, then the other groups in the order of their first entry. Within a group the
/// entries keep their order.
fn order_menu(mut menu: Vec<Value>, order: &Value) -> Vec<Value> {
    let Some(order) = order.as_array() else {
        return menu;
    };
    let mut rank: HashMap<String, usize> = HashMap::from([(String::new(), 0)]);
    for (i, heading) in order.iter().filter_map(Value::as_str).enumerate() {
        rank.insert(heading.to_owned(), 1 + i);
    }
    for entry in &menu {
        let heading = entry["group"].as_str().unwrap_or("").to_owned();
        let next = rank.len();
        rank.entry(heading).or_insert(next);
    }
    menu.sort_by_key(|entry| rank[entry["group"].as_str().unwrap_or("")]);
    menu
}

/// The panel as every Inertia page carries it: the layout, who is signed in, the texts and the menu. The
/// definition of a screen goes only with its own page, as `screen`, so the first visit doesn't carry every
/// screen's columns, fields and filters.
fn panel_prop(path: &str, mut def: Value) -> Value {
    let mut out = Map::new();
    out.insert("protocol".into(), json!(PROTOCOL));
    for key in PANEL_KEYS {
        if let Some(v) = def.get_mut(key) {
            out.insert(key.into(), v.take());
        }
    }
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).unwrap_or("").to_owned();
    let item = |name: &str, label: String, icon: String, group: String| json!({ "name": name, "label": label, "icon": icon, "group": group, "href": format!("{path}/{name}") });
    let mut menu = Vec::new();
    if def["dashboard"].as_array().is_some_and(|w| !w.is_empty()) {
        let label = match out.get("messages").map(|m| text(m, "nav.dashboard")) {
            Some(label) if !label.is_empty() => label,
            _ => "Dashboard".into(),
        };
        let mut home = item("dashboard", label, "home".into(), String::new());
        home["href"] = json!(path);
        menu.push(home);
    }
    for s in def["resources"].as_array().into_iter().flatten() {
        let mut it = item(
            &text(s, "name"),
            text(s, "label"),
            text(s, "icon"),
            text(s, "group"),
        );
        for flag in ["badge", "globalSearch"] {
            if s[flag] == json!(true) {
                it[flag] = json!(true);
            }
        }
        menu.push(it);
    }
    for page in def["pages"].as_array().into_iter().flatten() {
        let name = match text(page, "type") {
            name if name.is_empty() => text(page, "name"),
            name => name,
        };
        menu.push(item(
            &name,
            text(page, "label"),
            text(page, "icon"),
            text(page, "group"),
        ));
    }
    out.insert(
        "menu".into(),
        Value::Array(order_menu(menu, &def["menuGroups"])),
    );
    out.insert("plugins".into(), plugins_prop(&def));
    Value::Object(out)
}

/// What the browser needs of the panel's plugins: whether each has a ui that draws it, and the parts, bars and hooks
/// it draws.
fn plugins_prop(def: &Value) -> Value {
    let plugins = def["plugins"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|plugin| {
            json!({
                "id": plugin["id"], "name": plugin["name"], "version": plugin["version"],
                "ui": plugin["ui"].as_bool().unwrap_or(false),
                "replaces": plugin["replaces"], "bars": plugin["bars"],
                "hooks": plugin.get("hooks").cloned().unwrap_or_else(|| json!([])),
            })
        });
    Value::Array(plugins.collect())
}

/// A prop the browser keeps across visits. Its key is a fingerprint of what it says, so a browser that holds
/// another visitor's menu, another language or an older deploy is sent it again, while one that holds this very
/// value gets only the key.
fn once(name: &str, value: Value) -> inertia::Prop {
    let raw = serde_json::to_vec(&value).unwrap_or_default();
    let key = format!("{name}:{}", &crate::hash::sha256_hex(&raw)[..16]);
    value.into_prop().once_as(key)
}

/// Whether a prop is asked for: a partial reload names the props it wants.
fn asked(request: &Request, component: &str) -> impl Fn(&str) -> bool + use<> {
    let only: Option<Vec<String>> = (request.header("x-inertia-partial-component")
        == Some(component))
    .then(|| request.header("x-inertia-partial-data"))
    .flatten()
    .map(|list| list.split(',').map(|k| k.trim().to_owned()).collect());
    move |key| {
        only.as_ref()
            .is_none_or(|only| only.iter().any(|k| k == key))
    }
}

/// Back to the list with a message when it worked. Field errors never get here: they go back to the form
/// through the session, as Inertia expects.
fn saved(res: &Response, back: String, message: String) -> laravel::Result<Response> {
    if !res.status().is_success() {
        return Err(laravel::abort(res.status().as_u16()));
    }
    flash("success", message)?;
    Ok(Redirect::to(back).status(303).into_response())
}

/// Sends a form the browser sent itself back to its page, and answers anything else as not found.
pub(crate) async fn early_form(request: Request) -> laravel::Result<Response> {
    if !sent_early(&request) {
        return Err(laravel::abort(404));
    }
    // A 303 makes it a GET, so the fields go nowhere and reloading doesn't post them again.
    let uri = request.uri();
    let back = uri
        .path_and_query()
        .map_or_else(|| uri.path(), |at| at.as_str());
    Ok(Redirect::to(back).status(303).into_response())
}

/// Whether the request is a form the browser sent itself, before the panel's scripts took it
/// over: a POST in a form's own encoding, which is no Inertia visit. The scripts send every form as
/// JSON to an endpoint of its own, so such a POST lands on the address of the page the form is on.
fn sent_early(request: &Request) -> bool {
    if *request.method() != Method::POST || request.header("x-inertia").is_some() {
        return false;
    }
    let kind = request.header("content-type").unwrap_or_default();
    let kind = kind
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    matches!(
        kind.as_str(),
        "application/x-www-form-urlencoded" | "multipart/form-data" | "text/plain"
    )
}

/// The list the visitor came from, with its search, sort, filters and page.
fn list_url(at: &str, request: &Request) -> String {
    match request.uri().query() {
        Some(query) if !query.is_empty() => format!("{at}?{query}"),
        _ => at.to_owned(),
    }
}

/// What the list was asked for, so the page can show it in its search box, sort and filters.
fn list_query(request: &Request) -> Value {
    let query = request.uri().query().unwrap_or("");
    let mut out = Map::new();
    let mut filters = Map::new();
    for (key, value) in form_urlencoded::parse(query.as_bytes()).into_owned() {
        if let Some(name) = key.strip_prefix("filter.") {
            match filters.get_mut(name) {
                Some(Value::Array(list)) => list.push(json!(value)),
                Some(one) => *one = json!([one.take(), value]),
                None => {
                    filters.insert(name.to_owned(), json!(value));
                }
            }
        } else {
            out.entry(key).or_insert(json!(value));
        }
    }
    out.insert("filters".into(), Value::Object(filters));
    Value::Object(out)
}

pub(crate) fn flash(kind: &str, message: String) -> laravel::Result<()> {
    inertia::flash("larakit", json!({ "type": kind, "message": message }))
}

/// The Inertia page components of the panel besides a screen's list, which the application's thin files under
/// `resources/js/pages/larakit/` draw with `@larakit/react`.
pub const DASHBOARD_PAGE: &str = "larakit/Dashboard";
/// A page of the panel, a plugin's page or a page of a record.
pub const PANEL_PAGE: &str = "larakit/Page";
/// The profile of who is signed in.
pub const PROFILE_PAGE: &str = "larakit/Profile";
/// A 403, 404 or 500 inside the panel, drawn with the panel's menu.
pub const ERROR_PAGE: &str = "larakit/Error";
/// Larakit's own pages for guests.
pub const LOGIN_PAGE: &str = "larakit/Auth/Login";
pub const FORGOT_PASSWORD_PAGE: &str = "larakit/Auth/ForgotPassword";
pub const RESET_PASSWORD_PAGE: &str = "larakit/Auth/ResetPassword";

/// A page of a guest: the sign-in form, or the forms of a forgotten password.
pub(crate) fn auth_page(kind: &str, info: Value, request: &Request) -> Response {
    let mut props = inertia::Props::new();
    props.insert("auth", info);
    let component = match kind {
        "forgot" => FORGOT_PASSWORD_PAGE,
        "reset" => {
            let token = request.uri().path().rsplit('/').next().unwrap_or("");
            let token = percent_decode(token);
            let email = form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes())
                .find(|(k, _)| k == "email")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            props.insert("token", token);
            props.insert("email", email);
            RESET_PASSWORD_PAGE
        }
        _ => LOGIN_PAGE,
    };
    inertia::render(component, props).into_response()
}

/// A path segment as it was before the browser escaped it.
fn percent_decode(segment: &str) -> String {
    form_urlencoded::parse(format!("x={}", segment.replace('+', "%2B")).as_bytes())
        .next()
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}

/// Draws a 403, 404 or 500 of a page in the panel as the panel's own page, with its menu, for an Inertia visit of any
/// method, so Inertia's client never shows an error in its modal. A request for a whole page (the address typed in, a
/// reload) is the application's when its Inertia middleware has an `error_page`: Larakit's is drawn only when nothing
/// else drew one. The JSON endpoints answer as before, and a failure in debug mode keeps Laravel's page.
#[derive(Clone)]
pub(crate) struct ErrorPages {
    pub(crate) path: Arc<str>,
    pub(crate) panel: Option<Definition>,
}

impl laravel::http::Middleware for ErrorPages {
    async fn handle(
        &self,
        request: Request,
        next: laravel::http::Next,
    ) -> laravel::Result<Response> {
        let skip =
            request.expects_json() || request.path().starts_with(&format!("{}/api/", self.path));
        // The page is drawn with the request as the handler had it: who is signed in, the roles, the language.
        let (request, again) = match skip {
            true => (request, None),
            false => {
                let (request, copy) = split(request);
                (request, Some(copy))
            }
        };
        let response = next.run(request).await;
        let status = response.status().as_u16();
        let (Some(request), Some(panel)) = (again, &self.panel) else {
            return Ok(response);
        };
        if response
            .extensions()
            .get::<laravel_http::errors::Handled>()
            .is_none()
            || !(status == 403 || status == 404 || status >= 500)
            || (status >= 500 && laravel::config().app.debug)
        {
            return Ok(response);
        }
        // Only the application's error page turns an error into a page to render.
        if request.header("x-inertia").is_none() && inertia_core::axum::is_render(&response) {
            return Ok(response);
        }
        let status = status.min(500);
        let mut props = inertia::Props::new();
        props.insert("status", status);
        let page = render(panel, &self.path, ERROR_PAGE, props, request, None).await?;
        Ok(page.with_status(status))
    }
}

/// The request, and a copy of it without its body, which a page drawn after the handler needs.
fn split(request: Request) -> (Request, Request) {
    let (parts, body) = request.into_http().into_parts();
    let mut copy = http::Request::new(Default::default());
    *copy.method_mut() = parts.method.clone();
    *copy.uri_mut() = parts.uri.clone();
    *copy.headers_mut() = parts.headers.clone();
    *copy.extensions_mut() = parts.extensions.clone();
    (
        Request::from_http(http::Request::from_parts(parts, body)),
        Request::from_http(copy),
    )
}

/// The panel's own Inertia pages: its start, its pages, the plugins' pages, the profile, and the switch of the
/// role whose eyes the panel is seen through.
pub(crate) fn panel_routes(
    route: &mut Router,
    path: &str,
    panel: Definition,
    own: &Arc<Vec<crate::page::Page>>,
    plugins: &[(String, crate::page::Page)],
    profile: bool,
    roles: Option<crate::RolesScreen>,
) {
    let at: Arc<str> = path.into();

    // The panel's own pages send a form posted before the scripts run back to them (see early_form).
    route.post(path, early_form);
    let (p, home) = (panel.clone(), at.clone());
    route.get(path, move |request: Request| {
        let (p, home) = (p.clone(), home.clone());
        async move {
            let (request, copy) = split(request);
            let def = p(copy).await?;
            let widgets = def["dashboard"].as_array().cloned().unwrap_or_default();
            if widgets.is_empty() {
                let menu = panel_prop(&home, def.clone());
                if let Some(first) = menu["menu"].as_array().and_then(|m| m.first()) {
                    return Ok(
                        Redirect::to(first["href"].as_str().unwrap_or(&home)).into_response()
                    );
                }
            }
            let mut props = inertia::Props::new();
            props.insert("dashboard", Value::Array(widgets));
            render(&p, &home, DASHBOARD_PAGE, props, request, Some(def)).await
        }
    });

    if profile {
        route.post(&format!("{path}/profile"), early_form);
        let (p, home) = (panel.clone(), at.clone());
        route.get(&format!("{path}/profile"), move |request: Request| {
            let (p, home) = (p.clone(), home.clone());
            async move {
                render(
                    &p,
                    &home,
                    PROFILE_PAGE,
                    inertia::Props::new(),
                    request,
                    None,
                )
                .await
            }
        });
    }

    let screen = roles.clone();
    route.post(&format!("{path}/preview"), move |request: Request| {
        let screen = screen.clone();
        async move {
            #[derive(serde::Deserialize, laravel::validation::Validate)]
            struct Body {
                role: String,
            }
            let Some(screen) = screen else {
                return Err(laravel::abort(404));
            };
            let Ok(body) = request.json::<Body>() else {
                return Err(laravel::abort(422));
            };
            if let Err(answer) = screen.preview(&request, &body.role).await {
                return answer;
            }
            if let Some(session) = request.extension::<laravel::session::Session>() {
                session.put(crate::roles::PREVIEW_KEY, &body.role);
            }
            Ok(laravel::http::Json(json!({ "role": body.role })).into_response())
        }
    });
    route.delete(&format!("{path}/preview"), |request: Request| async move {
        if let Some(session) = request.extension::<laravel::session::Session>() {
            session.forget(crate::roles::PREVIEW_KEY);
        }
        Ok::<_, laravel::Error>(().into_response().with_status(204))
    });
    route.post(&format!("{path}/tenant"), |request: Request| async move {
        #[derive(serde::Deserialize, laravel::validation::Validate)]
        struct Body {
            tenant: String,
        }
        let Ok(body) = request.json::<Body>() else {
            return Err(laravel::abort(422));
        };
        crate::tenancy::choose(&request, &body.tenant)
    });
    route.post(&format!("{path}/mode"), crate::mode::choose);

    for page in own.iter() {
        let name = page.name;
        let pages = own.clone();
        route.post(&format!("{path}/{name}"), move |request: Request| {
            let pages = pages.clone();
            async move {
                if !pages
                    .iter()
                    .any(|pg| pg.name == name && pg.allowed(&request))
                {
                    return Err(laravel::abort(403));
                }
                early_form(request).await
            }
        });
        let (p, home, pages) = (panel.clone(), at.clone(), own.clone());
        route.get(&format!("{path}/{name}"), move |request: Request| {
            let (p, home, pages) = (p.clone(), home.clone(), pages.clone());
            async move {
                let Some(page) = pages.iter().find(|pg| pg.name == name) else {
                    return Err(laravel::abort(404));
                };
                if !page.allowed(&request) {
                    return Err(laravel::abort(403));
                }
                let mut props = inertia::Props::new();
                props.insert("page", page.define(&request));
                props.insert("at", name);
                // A page that a component draws comes with its data, so the server draws it too.
                if page.drawn() && asked(&request, PANEL_PAGE)("data") {
                    props.insert("data", page.data(&request).await?);
                }
                render(&p, &home, PANEL_PAGE, props, request, None).await
            }
        });
    }

    for (id, page) in plugins {
        let name = format!("{id}/{}", page.name);
        for address in [format!("{path}/{name}"), format!("{path}/{name}/{{*rest}}")] {
            let gate = page.clone();
            route.post(&address, move |request: Request| {
                let page = gate.clone();
                async move {
                    if !page.allowed(&request) {
                        return Err(laravel::abort(403));
                    }
                    early_form(request).await
                }
            });
            let (p, home, page, name) = (panel.clone(), at.clone(), page.clone(), name.clone());
            route.get(&address, move |request: Request| {
                let (p, home, page, name) = (p.clone(), home.clone(), page.clone(), name.clone());
                async move {
                    if !page.allowed(&request) {
                        return Err(laravel::abort(403));
                    }
                    // What follows the page in the address, as it is there.
                    let rest = request
                        .uri()
                        .path()
                        .strip_prefix(&format!("{home}/{name}"))
                        .unwrap_or("")
                        .trim_start_matches('/')
                        .to_owned();
                    let mut props = inertia::Props::new();
                    let shown = json!({ "type": name, "label": page.label, "icon": page.icon,
                        "group": page.group, "actions": page.buttons(&request) });
                    props.insert("page", shown);
                    props.insert("at", format!("plugins/{name}"));
                    props.insert("rest", rest);
                    // The page's data comes with it, so the server draws the plugin's page too.
                    if asked(&request, PANEL_PAGE)("data") {
                        props.insert("data", page.data(&request).await?);
                    }
                    render(&p, &home, PANEL_PAGE, props, request, None).await
                }
            });
        }
    }
}
