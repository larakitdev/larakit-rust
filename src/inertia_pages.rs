//! The panel's screens are also Inertia pages at their own addresses, drawn by `@larakit/react` in the
//! application's own frontend: `/admin/orders` lists, `/admin/orders/create` and `/admin/orders/7/edit` open the
//! form as a modal over the list. They answer with what the JSON endpoints answer, so every rule of those holds
//! here too. The pages need the application's Inertia middleware in the `web` group.

use std::sync::Arc;

use laravel::http::{IntoResponse, Redirect, Request, Response};
use laravel::inertia::{self, IntoProp};
use laravel::model::Model;
use laravel::routing::{Params, Router};
use serde_json::{Map, Value, json};

use crate::action::{BoxFuture, run_action};
use crate::resource::{Resource, Screen};

/// What the panel tells the browser about itself: its menu, theme, user and screens.
pub(crate) type Definition =
    Arc<dyn Fn(Request) -> BoxFuture<laravel::Result<Value>> + Send + Sync>;

/// The Inertia page component of a screen's list.
pub const INDEX_PAGE: &str = "larakit/Resource/Index";

impl<M: Model> Resource<M> {
    pub(crate) fn page_routes(
        self: Arc<Self>,
        route: &mut Router,
        prefix: &str,
        panel: Definition,
    ) {
        let base = format!("{prefix}/{}", self.name);
        let list = base.clone();
        let path: Arc<str> = prefix.into();

        let (s, p, at) = (self.clone(), panel.clone(), path.clone());
        route.get(&base, move |request: Request| {
            let (s, p, at) = (s.clone(), p.clone(), at.clone());
            async move {
                s.seen(&request)?;
                list_page(s, p, &at, request, Value::Null).await
            }
        });

        let (s, p, at) = (self.clone(), panel.clone(), path.clone());
        route.get(&format!("{base}/create"), move |request: Request| {
            let (s, p, at) = (s.clone(), p.clone(), at.clone());
            async move {
                s.seen(&request)?;
                if !s.can_create(&request) {
                    return Err(laravel::abort(403));
                }
                list_page(s, p, &at, request, json!({ "mode": "create" })).await
            }
        });

        let (s, p, at) = (self.clone(), panel, path);
        route.get(
            &format!("{base}/{{id}}/edit"),
            move |Params(id): Params<String>, request: Request| {
                let (s, p, at) = (s.clone(), p.clone(), at.clone());
                async move {
                    s.seen(&request)?;
                    let record = s.show(&request, &id).await?;
                    list_page(
                        s,
                        p,
                        &at,
                        request,
                        json!({ "mode": "edit", "record": record }),
                    )
                    .await
                }
            },
        );

        let (s, at) = (self.clone(), list.clone());
        route.post(&base, move |request: Request| {
            let (s, at) = (s.clone(), at.clone());
            async move {
                s.seen(&request)?;
                let (back, message) = (
                    list_url(&at, &request),
                    crate::words::say(&request, "table.created"),
                );
                let res = s.store(request).await?;
                saved(&res, back, message)
            }
        });

        let (s, at) = (self.clone(), list.clone());
        route.put(
            &format!("{base}/{{id}}"),
            move |Params(id): Params<String>, request: Request| {
                let (s, at) = (s.clone(), at.clone());
                async move {
                    s.seen(&request)?;
                    let (back, message) = (
                        list_url(&at, &request),
                        crate::words::say(&request, "form.saved"),
                    );
                    let changed = crate::words::say(&request, "server.changed");
                    let res = s.edit(&id, request).await?;
                    if res.status().as_u16() == 409 {
                        // Someone else saved the record since the form was opened.
                        flash("danger", changed)?;
                        return Ok(Redirect::back().status(303).into_response());
                    }
                    saved(&res, back, message)
                }
            },
        );

        let (s, at) = (self, list);
        route.post(
            &format!("{base}/{{id}}/actions/{{action}}"),
            move |Params((id, action)): Params<(String, String)>, request: Request| {
                let (s, at) = (s.clone(), at.clone());
                async move {
                    s.seen(&request)?;
                    let model = s.found(&request, &id).await?;
                    let Some(found) = s.all_actions().find(|a| a.name == action) else {
                        return Err(laravel::abort(404));
                    };
                    if !s.allows(&request, &format!("action.{action}")) {
                        return Err(laravel::abort(403));
                    }
                    let (words, back) = (crate::words::of(&request), list_url(&at, &request));
                    let message = run_action(found, request, model).await?;
                    let message = match words.word(&message) {
                        said if said.is_empty() => words.say("form.done", &[]),
                        said => said,
                    };
                    flash("success", message)?;
                    Ok(Redirect::to(back).status(303).into_response())
                }
            },
        );
    }
}

/// The list of a screen, with the form open over it when `modal` is given.
async fn list_page<M: Model>(
    s: Arc<Resource<M>>,
    panel: Definition,
    path: &str,
    request: Request,
    modal: Value,
) -> laravel::Result<Response> {
    let table = s.index(&request).await?;
    // The panel and the screen change only with a deploy, a permission or the language, so a partial reload of
    // the table leaves them out, and a visit to another page sends them only to a browser that doesn't hold them.
    let wanted = asked(&request);
    // A roles field lists the roles, which are read from the database first, as for the panel's definition.
    let request = match wanted("screen")
        && s.roles_field()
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
    let screen = wanted("screen").then(|| s.define(&request));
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
    Ok(inertia::render(INDEX_PAGE, props).into_response())
}

/// The version of the props of Larakit's Inertia pages, as `larakit.protocol` on every page. The JSON endpoints,
/// such as `{p}/api/panel`, keep protocol 1.
const PROTOCOL: u32 = 2;

/// What the `larakit` prop keeps of the panel's definition: what draws the layout around a page.
const PANEL_KEYS: [&str; 20] = [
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
];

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
    out.insert("menu".into(), Value::Array(menu));
    Value::Object(out)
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
fn asked(request: &Request) -> impl Fn(&str) -> bool + use<> {
    let only: Option<Vec<String>> = (request.header("x-inertia-partial-component")
        == Some(INDEX_PAGE))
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

fn flash(kind: &str, message: String) -> laravel::Result<()> {
    inertia::flash("larakit", json!({ "type": kind, "message": message }))
}
